import { toast } from "@hatoba/ui";
import { listHosts } from "@/app/data";
import { useApp } from "@/app/store";
import { getLocale, t } from "@/i18n";
import { api } from "@/ipc/api";
import type { AiConversationView, AiTurnContext } from "@/ipc/types";
import { safeFileName } from "@/lib/fileName";
import { pickSavePath } from "@/lib/native";
import { hostInfo } from "../calls/hostInfo";
import { conversationMarkdown } from "../history/exportMarkdown";
import { forkModel, forkTitle } from "@/lib/ai/fork";
import {
  catalogSyncState,
  dropDraft,
  getSlot,
  registerCatalogReload,
  saveDraft,
  slotOf,
  updateConversation,
  useAi,
  type Slot,
} from "../store";
import { aiErrorMessage } from "./context";
import { focusInput } from "./panel";
import { lastChange, runners } from "./runner";
import { discardSideInputsFor } from "./sideQuestions";
import {
  clearSlot,
  conversationBusy,
  openConversation,
  reloadSlot,
  setSlotModel,
  slotWorking,
  stopSlot,
} from "./slots";

let catalogReads = 0;

export async function loadCatalog() {
  const sync = catalogSyncState();
  if (sync.saving > 0) {
    sync.defer();
    return;
  }
  sync.clearWaiting();
  const edits = sync.edits;
  const read = ++catalogReads;
  try {
    const [providers, settings] = await Promise.all([api.ai_providers_list(), api.ai_settings_get()]);
    if (read !== catalogReads) return;
    const after = catalogSyncState();
    if (edits !== after.edits) {
      if (after.saving > 0) after.defer();
      else void loadCatalog();
      return;
    }
    useAi.setState({ catalog: { providers, settings, loaded: true } });
  } catch {
    if (read === catalogReads) useAi.setState((st) => ({ catalog: { ...st.catalog, loaded: true } }));
  }
}

registerCatalogReload(loadCatalog);

/** Counts the renames, pins, forks and deletes that are done: a list read before one may lack it. */
let historyEdits = 0;
let historyReads = 0;
let latestHistoryRead = Promise.resolve();

/** Settles once the newest read has, also when another read or an edit overtook this one. */
export function loadHistory(): Promise<void> {
  latestHistoryRead = readHistory(++historyReads);
  return latestHistoryRead;
}

/** Locking drops the reads under way: their titles are what the vault holds. */
export function dropHistoryReads() {
  historyReads++;
  latestHistoryRead = Promise.resolve();
}

async function readHistory(read: number): Promise<void> {
  const edits = historyEdits;
  try {
    const history = await api.ai_conversations_list();
    if (read !== historyReads) return latestHistoryRead;
    if (edits !== historyEdits) return loadHistory();
    useAi.setState({ history, historyFailed: false });
  } catch {
    if (read !== historyReads) return latestHistoryRead;
    useAi.setState((st) => ({ history: st.history ?? [], historyFailed: true }));
  }
}

function conversationEdited(view: AiConversationView) {
  historyEdits++;
  updateConversation(view);
}

/** A sync pull may have brought entries from another device (§13.7). Running turns keep their state. */
export function refreshAfterSync() {
  if (useAi.getState().history) void loadHistory();
  for (const [id, s] of Object.entries(useAi.getState().slots)) {
    if (s.conversationId && !s.turn && !s.loading && !s.compacting && !runners.has(id)) void reloadSlot(id);
  }
}

export async function renameConversation(id: string, title: string) {
  try {
    conversationEdited(await api.ai_conversation_rename(id, title));
  } catch (e) {
    toast(aiErrorMessage(e), "error");
  }
}

/**
 * `context` is what the first message, or its retry, went out with. A title that doesn't come leaves the message's
 * first line, and Rust asks for none once the title is another.
 */
export function generateTitle(id: string, context: AiTurnContext) {
  firstTitles.set(id, askForTitle(id, context));
}

/**
 * Once a turn got its answer. What failed the title, such as an overloaded provider, may have failed the message
 * too, which goes again by itself while a title does not. The title can fail after the answer, since the quick
 * model can be on another provider.
 */
export async function retryFailedTitle(id: string, context: AiTurnContext) {
  const first = firstTitles.get(id);
  firstTitles.delete(id);
  if ((await first) === "failed") void askForTitle(id, context);
}

const firstTitles = new Map<string, Promise<"done" | "failed">>();

async function askForTitle(id: string, context: AiTurnContext) {
  if (!useApp.getState().prefs.ai_generate_titles) return "done";
  try {
    // Rust sends no notes with the request, so it needs no screen.
    const view = await api.ai_conversation_generate_title(id, { ...context, screen: null });
    if (view) conversationEdited(view);
    return "done";
  } catch {
    return "failed";
  }
}

export async function pinConversation(id: string, pinned: boolean) {
  try {
    conversationEdited(await api.ai_conversation_pin(id, pinned));
  } catch (e) {
    toast(aiErrorMessage(e), "error");
  }
}

/**
 * The fork stays in History when the slot moved on while Rust copied (another conversation, or a
 * message, a turn or a compaction started, even one that has ended since), or a file change of its
 * conversation is being reverted.
 */
export async function forkConversation(slotId: string, id: string, entryId: string | null) {
  if (conversationBusy(id) || useAi.getState().forking.includes(id)) return;
  useAi.setState((st) => ({ forking: [...st.forking, id] }));
  const shown = slotOf(id);
  const source = shown ? getSlot(shown) : null;
  const original = source?.conversation ?? useAi.getState().history?.find((c) => c.id === id) ?? null;
  // A message the original's next reply answered with another model goes on with that model.
  const model = entryId && source ? forkModel(source.entries, entryId) : null;
  // The stored slot itself: one never used is not stored, and getSlot makes a new blank one each time.
  const before = useAi.getState().slots[slotId];
  const changedBefore = lastChange.get(slotId);
  const working = slotWorking(slotId);
  try {
    // The number in the title skips those History has.
    if (!useAi.getState().history) await loadHistory();
    const taken = (useAi.getState().history ?? []).map((c) => c.title);
    const fork = await api.ai_conversation_fork(id, entryId, forkTitle(t, original?.title ?? "", taken));
    conversationEdited(fork);
    // Another conversation shown, or a turn or compaction started since, even one that has ended or a conversation
    // shown again, is the slot moving on; what one under way when Fork was chosen does meanwhile is not. Every
    // message, stored entry and reload gives the slot a new entries array, so in an idle slot the same array also
    // means nothing else happened in it.
    const now = useAi.getState().slots[slotId];
    const movedOn =
      now?.conversationId !== before?.conversationId ||
      lastChange.get(slotId) !== changedBefore ||
      (!working && (now?.entries !== before?.entries || !!now?.turn));
    if (movedOn || before?.reverting || now?.reverting) {
      toast(t("ai.fork.inHistory"), "success");
      return;
    }
    await openConversation(slotId, fork.id);
    if (model && getSlot(slotId).conversationId === fork.id) setSlotModel(slotId, model);
    toast(t("ai.fork.done"), "success");
    focusInput();
  } catch (e) {
    toast(aiErrorMessage(e), "error");
  } finally {
    useAi.setState((st) => ({ forking: st.forking.filter((x) => x !== id) }));
  }
}

export async function exportConversation(id: string) {
  try {
    const detail = await api.ai_conversation_get(id);
    const conversation = detail.conversation;
    const host = listHosts().find((h) => h.id === conversation.host_id);
    const when = new Intl.DateTimeFormat(getLocale(), { dateStyle: "medium", timeStyle: "short" });
    const text = conversationMarkdown(
      {
        conversation,
        entries: detail.entries,
        host: hostInfo(host),
      },
      { t, time: (ms) => when.format(ms) },
    );
    const path = await pickSavePath(`${safeFileName(conversation.title, t("ai.export.fileName"))}.md`, {
      name: "Markdown",
      extensions: ["md"],
    });
    if (!path) return;
    await api.save_text_file(path, text);
    toast(t("ai.export.done"), "success");
  } catch (e) {
    toast(aiErrorMessage(e), "error");
  }
}

export async function deleteConversation(id: string) {
  const slotId = slotOf(id);
  let saved: Pick<Slot, "draft" | "extras"> | null = null;
  if (slotId) {
    stopSlot(slotId);
    saved = getSlot(slotId);
    clearSlot(slotId);
  }
  try {
    await api.ai_conversation_delete(id);
    discardSideInputsFor(id);
    dropDraft(id);
    historyEdits++;
    useAi.setState((st) => ({ history: st.history?.filter((c) => c.id !== id) ?? null }));
  } catch (e) {
    if (saved) saveDraft(id, saved);
    toast(aiErrorMessage(e), "error");
  }
}
