import { toast } from "@hatoba/ui";
import { t } from "@/i18n";
import { api, toAppError } from "@/ipc/api";
import type {
  AiConversationView,
  AiEntryView,
  AiFileChange,
  AiFileRevert,
  AiTurnContext,
  AiTurnEndReason,
} from "@/ipc/types";
import { composeMessage, notedPermission, parseMessage } from "@/lib/ai/attachments";
import { askEditedFiles } from "../calls/EditFiles";
import { menuSources, useMcp } from "../mcp";
import { notifyAi } from "../notify";
import { joinMessages, messageBack, messageText, sendsQueued } from "../queue";
import {
  contextStartOf,
  getSlot,
  inBackground,
  isWorking,
  patchSlot,
  slotOf,
  tabOf,
  useAi,
  type PendingAttachment,
  type QueuedMessage,
  type Slot,
} from "../store";
import {
  editedFiles,
  entriesBefore,
  laterContextStart,
  laterMessages,
  LOCAL_ENTRY,
  newTurn,
  placeUserEntry,
  retryWait,
  upsertEntry,
} from "../turn";
import { extraId } from "./attach";
import { aiErrorMessage, turnContext, unlocked } from "./context";
import { generateTitle, loadHistory, retryFailedTitle } from "./conversations";
import { fileChangeDiff } from "./fileChanges";
import { giveBackQueued, joinFits, putBack, putBackDraft, putBackNewDraft, queueMessage, takeInput } from "./queued";
import { revertChange, reverting, revertSession } from "./reverts";
import { noteChange, runners, TurnRunner } from "./runner";
import { discardSideQuestion } from "./sideQuestions";
import { clearBackground, keepSlotMode, reloadSlot, remoteStops, slotBusy, slotWorking } from "./slots";
import { dismissSuggestion, suggestNext } from "./suggestions";

function withContext(s: Slot, view: AiConversationView): AiConversationView {
  return {
    ...view,
    context_start: laterContextStart(s.entries, contextStartOf(s), view.context_start),
  };
}

function rememberChoices(slotId: string, convId: string) {
  const { mcpOff, screen } = getSlot(slotId);
  useAi.setState((st) => ({
    mcpOff: mcpOff.length > 0 || st.mcpOff[convId] ? { ...st.mcpOff, [convId]: mcpOff } : st.mcpOff,
    screens: screen !== null ? { ...st.screens, [convId]: screen } : st.screens,
  }));
}

/** A stopped turn's cancelled results may only be in the store, and history order changed. */
async function afterTurn(slotId: string, reason: AiTurnEndReason, stoppedByUser: boolean, context: AiTurnContext) {
  if (useAi.getState().history) void loadHistory();
  const convId = getSlot(slotId).conversationId;
  if (reason === "stopped") await reloadSlot(slotId);
  else if (convId && reason !== "error") void retryFailedTitle(convId, context);
  // The conversation may have moved meanwhile (Connect to host); its queued message moved with it.
  const target = (convId && slotOf(convId)) || slotId;
  const continues = sendsQueued(reason, stoppedByUser) && !!getSlot(target).queued;
  // The conversation waits for the user now, unless its queued message goes on. A stop was the user's own.
  if (reason !== "stopped" && !continues) void notifyAi(target, reason === "error" ? "failed" : "done");
  if (sendsQueued(reason, stoppedByUser)) void sendQueued(target);
  else giveBackQueued(target);
  if (reason === "completed" && !continues) suggestNext(target, context);
}

async function sendQueued(slotId: string) {
  if (!getSlot(slotId).queued || slotWorking(slotId)) return;
  if (!(await sendMessage(slotId, ""))) giveBackQueued(slotId);
}

/**
 * Nothing can open that conversation again, so the message, and one queued after it, go back into the input
 * area of its tab.
 */
function giveBackUnstored(slotId: string, message: QueuedMessage) {
  giveBackQueued(slotId);
  putBack(slotId, message);
  clearBackground(slotId);
}

/** Rust stops what runs in the conversation first, a compaction too: what should wait goes to `queueMessage`. */
export async function sendMessage(slotId: string, raw: string): Promise<boolean> {
  const typed = raw.trim();
  const slot = getSlot(slotId);
  const queued = slot.queued;
  if (!typed && !queued) return false;
  // Not while a message is on its way (`ai_send`, `ai_edit_resend` or `ai_retry` has not returned): a new
  // conversation has no id yet, so a second message would start another one, and a message waiting for its
  // compaction would be stopped, and its pending entry dropped here. It waits in the queue instead.
  if (slot.turn?.phase === "starting") return queueMessage(slotId, raw);
  if (reverting(slotId)) return false;
  const context = turnContext(slotId);
  if (!context) {
    toast(t("ai.err.noModel"), "error");
    return false;
  }
  if (!joinFits(slotId, typed, queued)) return false;
  discardSideQuestion(slotId);
  dismissSuggestion(slotId);
  runners.get(slotId)?.dispose();

  const taken = typed ? takeInput(slotId, typed, queued) : null;
  const message = queued && taken ? joinMessages(queued, taken) : (taken ?? queued!);
  const text = messageText(message);
  const convId = slot.conversationId;
  const runner = new TurnRunner(slotId, convId, context, afterTurn);
  runners.set(slotId, runner);
  const local: AiEntryView = { role: "user", entry_id: LOCAL_ENTRY, created_at: Date.now(), text };
  patchSlot(slotId, (s) => ({
    entries: [...s.entries.filter((e) => e.entry_id !== LOCAL_ENTRY), local],
    turn: newTurn(),
    outcome: null,
    effortIgnored: false,
    remoteRunning: false,
    queued: null,
  }));
  try {
    const started = await api.ai_send({ conversation_id: slot.conversationId, text, context }, runner.onEvent);
    const conv = started.conversation;
    runner.started(conv.id);
    if (!convId) generateTitle(conv.id, context);
    if (useAi.getState().history) void loadHistory();
    if (runner.gone) {
      // The vault locked, or the tab closed, meanwhile. A new conversation left in the background has no slot to
      // open again, so what went back into its input area goes to its tab.
      const target = runner.slotId;
      if (target in useAi.getState().slots && inBackground(target) && !getSlot(target).conversationId)
        clearBackground(target);
      return true;
    }
    const target = runner.slotId;
    rememberChoices(target, conv.id);
    patchSlot(target, (s) => ({
      conversationId: conv.id,
      conversation: withContext(s, conv),
      entries: placeUserEntry(s.entries, started.user_entry),
    }));
    keepSlotMode(target, context.permission_mode);
    return true;
  } catch (e) {
    // The conversation may have moved meanwhile (Connect to host, or into the background); its runner moved
    // with it. Closing its tab or deleting it abandoned the runner; locking disposed it without abandoning.
    const target = runner.slotId;
    const abandoned = runner.abandoned;
    const disposed = runner.gone;
    runner.dispose();
    const { slots } = useAi.getState();
    const held = target in slots;
    if (held && inBackground(target) && !getSlot(target).conversationId) giveBackUnstored(target, message);
    else if (abandoned) {
      // Deleted or tab closed: discard without touching whatever is in the tab now.
    } else if (!disposed && held && getSlot(target).conversationId === convId) {
      // A message queued meanwhile goes back too, after this one.
      giveBackQueued(target);
      patchSlot(target, (s) => ({ entries: s.entries.filter((x) => x.entry_id !== LOCAL_ENTRY), turn: null }));
      putBack(target, message);
    } else if (convId) {
      // Locked (or ended before rejecting, then switched away): restore to the originating conversation
      // without touching another conversation's draft, turn, or queued message.
      const own = slotOf(convId);
      if (own) putBack(own, message);
      else putBackDraft(convId, message);
    } else if (held) {
      // Unstored foreground conversation disposed by lock (or ended before rejecting): restore to the tab's
      // new-chat draft without touching another conversation now shown in the tab.
      if (!getSlot(target).conversationId) putBack(target, message);
      else putBackNewDraft(tabOf(target), message);
    }
    // Stopped before it was stored, while the MCP servers started or the context was compacted: nothing was
    // stored, a new conversation was not created, and the message is back in the input.
    if (toAppError(e).code !== "cancelled") toast(aiErrorMessage(e), "error");
    return false;
  }
}

export async function retryTurn(slotId: string) {
  const slot = getSlot(slotId);
  const id = slot.conversationId;
  if (!id || isWorking(slot) || reverting(slotId)) return;
  const context = turnContext(slotId);
  if (!context) {
    toast(t("ai.err.noModel"), "error");
    return;
  }
  discardSideQuestion(slotId);
  dismissSuggestion(slotId);
  // A retry stores no message, so no note tells the model of a switch since (§13.5): it works in the
  // mode its messages named, or in manual approval when they named none.
  const runner = new TurnRunner(slotId, id, context, afterTurn, notedPermission(slot.entries) ?? "manual");
  runners.set(slotId, runner);
  patchSlot(slotId, { turn: newTurn(), outcome: null, effortIgnored: false });
  try {
    await api.ai_retry(id, context, runner.onEvent);
    if (!runner.gone) keepSlotMode(runner.slotId, context.permission_mode);
    // What failed the first message, such as a provider that was down, failed its title too.
    if (slot.entries.filter((e) => e.role === "user").length === 1) generateTitle(id, context);
  } catch (e) {
    runner.dispose();
    settleFailedStart(id);
    toast(aiErrorMessage(e), "error");
  }
}

function settleFailedStart(convId: string, patch: Partial<Slot> = {}): string | undefined {
  const target = slotOf(convId);
  if (target && !runners.has(target)) {
    patchSlot(target, { ...patch, turn: null });
    giveBackQueued(target);
  }
  return target;
}

/** `text` is sent untrimmed: `composeMessage` can start it with an empty line, which keeps a typed tag as text. */
export async function editAndResend(slotId: string, entryId: string, text: string): Promise<boolean> {
  const slot = getSlot(slotId);
  const id = slot.conversationId;
  if (!text.trim() || !id || isWorking(slot) || reverting(slotId)) return false;
  const later = laterMessages(slot.entries, entryId);
  // Read again: the refresh after the turn's last write may not have arrived yet. Without them the edit
  // cannot tell which changes it would leave on the host, so it is not sent.
  let fileChanges: AiFileChange[];
  try {
    fileChanges = await api.ai_file_changes(id);
  } catch (e) {
    toast(aiErrorMessage(e), "error");
    return false;
  }
  if (!unlocked() || getSlot(slotId).conversationId !== id) return false;
  patchSlot(slotId, { fileChanges });
  const { revert } = editedFiles(slot.entries, fileChanges, entryId);
  if (revert.length > 0) {
    // Only the changes on the server the tab is connected to can be reverted from it; the dialog says so of the
    // others, which Cancel keeps revertible.
    const server = await api.ai_session_server(revertSession(slotId)).catch(() => null);
    // The list is the confirmation, also for a file a call created: each revert asks nothing more.
    // Each revert waits for an idle conversation, as on the block: a turn may have started meanwhile.
    const send = await askEditedFiles({
      later,
      changes: revert,
      server,
      revert: (change) =>
        slotBusy(slotId)
          ? Promise.resolve<AiFileRevert>({ status: "failed", reason: "failed", detail: t("ai.revert.busy") })
          : revertChange(slotId, id, change),
      diff: (change) => fileChangeDiff(slotId, change).catch(() => null),
    });
    if (!send) return false;
  }
  const now = getSlot(slotId);
  if (now.conversationId !== id || isWorking(now)) return false;
  const context = turnContext(slotId);
  if (!context) {
    toast(t("ai.err.noModel"), "error");
    return false;
  }
  discardSideQuestion(slotId);
  dismissSuggestion(slotId);

  const runner = new TurnRunner(slotId, id, context, afterTurn);
  runners.set(slotId, runner);
  // Rust keeps the notes of the message it replaces, so its dividers stay while it is sent; the screen and the
  // permission mode it works out again (§13.5).
  const original = now.entries.find((e) => e.entry_id === entryId);
  const kept =
    original?.role === "user"
      ? parseMessage(original.text).notes.filter((n) => n.kind !== "terminal_state" && n.kind !== "permission_mode")
      : [];
  const local: AiEntryView = {
    role: "user",
    entry_id: LOCAL_ENTRY,
    created_at: Date.now(),
    text: composeMessage(text, [], kept),
  };
  patchSlot(slotId, (s) => ({
    entries: [...entriesBefore(s.entries, entryId), local],
    turn: newTurn(),
    outcome: null,
    effortIgnored: false,
  }));
  try {
    const started = await api.ai_edit_resend(id, entryId, text, context, runner.onEvent);
    if (useAi.getState().history) void loadHistory();
    if (runner.gone) return true;
    patchSlot(runner.slotId, (s) => ({
      conversation: withContext(s, started.conversation),
      entries: placeUserEntry(s.entries, started.user_entry),
    }));
    keepSlotMode(runner.slotId, context.permission_mode);
    return true;
  } catch (e) {
    runner.dispose();
    const target = settleFailedStart(id, { entries: now.entries });
    if (target) {
      // Stopped before it was stored: while the MCP servers started, which leaves the message and what followed
      // it, or during its compaction, which has deleted them. Either way the edited text goes back into the input
      // instead of being lost.
      if (toAppError(e).code === "cancelled") restoreDraft(target, text);
      void reloadSlot(target);
    }
    if (toAppError(e).code !== "cancelled") toast(aiErrorMessage(e), "error");
    return false;
  }
}

function restoreDraft(slotId: string, text: string) {
  const { attachments, typed } = parseMessage(text);
  // A skill or prompt keeps the command that attached it, so that running the command again replaces it: a
  // prompt's as the running servers name it now, whatever else the text holds (a joined message may start with
  // another).
  const { servers, status } = useMcp.getState();
  const prompts = menuSources(servers ?? [], status, getSlot(slotId).mcpOff).prompts;
  const extras: PendingAttachment[] = attachments.flatMap((a): PendingAttachment[] => {
    if (a.kind === "selection" || a.kind === "diagnostics") return [];
    const by =
      a.kind === "skill"
        ? a.name
        : a.kind === "mcp_prompt"
          ? prompts.find((p) => p.server === a.server && p.prompt.name === a.name)?.command
          : undefined;
    return [{ id: extraId(), attachment: a, ...(by ? { command: by } : {}) }];
  });
  patchSlot(slotId, (s) => messageBack(s, { typed, chips: [], extras, restore: () => [] }));
}

export async function stopTurn(slotId: string) {
  const runner = runners.get(slotId);
  if (runner) return runner.stop();
  const slot = getSlot(slotId);
  const id = slot.conversationId;
  if (slot.remoteRunning && id) {
    remoteStops.add(id);
    try {
      await api.ai_stop(id).catch(() => {});
      // The conversation may have gone into the background meanwhile, with its queued message.
      const target = slotOf(id);
      if (target) {
        patchSlot(target, { remoteRunning: false });
        await reloadSlot(target);
      }
    } finally {
      remoteStops.delete(id);
    }
    const target = slotOf(id);
    if (target) await sendQueued(target);
  } else if (slot.compacting && id) {
    await api.ai_stop(id).catch(() => {});
  }
}

/**
 * `then` runs once the summary is stored, before a message queued meanwhile goes, with the slot that shows the
 * conversation by then: it may have moved (Connect to host).
 */
export async function compactConversation(
  slotId: string,
  instructions: string | null = null,
  then?: (slotId: string) => void,
): Promise<boolean> {
  const slot = getSlot(slotId);
  const id = slot.conversationId;
  if (!id || isWorking(slot) || reverting(slotId)) return false;
  const context = turnContext(slotId);
  if (!context) {
    toast(t("ai.err.noModel"), "error");
    return false;
  }
  patchSlot(slotId, { compacting: true, compactRetry: null });
  noteChange(slotId);
  try {
    const entry = await api.ai_compact(id, context, instructions, (retry) => {
      const target = slotOf(id);
      if (target && getSlot(target).compacting) patchSlot(target, { compactRetry: retryWait(retry) });
    });
    const target = slotOf(id);
    if (!target) return true;
    patchSlot(target, (s) => ({
      compacting: false,
      entries: upsertEntry(s.entries, entry),
      conversation: s.conversation && { ...s.conversation, context_start: entry.entry_id },
    }));
    void reloadSlot(target);
    then?.(target);
    void sendQueued(target);
    return true;
  } catch (e) {
    const target = slotOf(id);
    const stopped = toAppError(e).code === "cancelled";
    if (target) {
      patchSlot(target, { compacting: false });
      // As after a turn: Stop sends the queued message, a failure gives it back.
      if (stopped) void sendQueued(target);
      else giveBackQueued(target);
    }
    if (!stopped) toast(aiErrorMessage(e), "error");
    return false;
  }
}
