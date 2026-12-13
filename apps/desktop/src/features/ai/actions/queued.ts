import { toast } from "@hatoba/ui";
import type { Attachment } from "@/lib/ai/attachments";
import { joinMessages, messageAttachments, messageBack, pickInput, withinCap } from "../queue";
import {
  getSlot,
  inBackground,
  patchDraft,
  patchNewDraft,
  patchSlot,
  useAi,
  type InputChip,
  type PendingAttachment,
  type QueuedMessage,
} from "../store";
import {
  extraId,
  hideSelection,
  liveChips,
  removeDiagnostics,
  setTabSelection,
  tabSelection,
  tooMuchMessage,
} from "./attach";
import { focusInput } from "./panel";

function inputMessage(
  slotId: string,
  typed: string,
  beside: QueuedMessage | null,
): { message: QueuedMessage; left: PendingAttachment[] } {
  const picked = pickInput(liveChips(slotId), getSlot(slotId).extras, beside ? messageAttachments(beside) : []);
  const { seq, hidden: hiddenBefore } = tabSelection(slotId);
  const restore = (kept: readonly Attachment[]) => {
    const stray: InputChip[] = [];
    for (const chip of picked.chips) {
      if (!kept.includes(chip)) continue;
      if (chip.kind === "selection" && tabSelection(slotId).seq === seq)
        setTabSelection(slotId, (sel) => ({ ...sel, hidden: hiddenBefore }));
      else if (chip.kind === "diagnostics" && !useAi.getState().diagnostics[slotId])
        useAi.setState((st) => ({ diagnostics: { ...st.diagnostics, [slotId]: chip } }));
      else stray.push(chip);
    }
    return stray;
  };
  return { message: { typed, chips: picked.chips, extras: picked.extras, restore }, left: picked.left };
}

export function takeInput(slotId: string, typed: string, beside: QueuedMessage | null = null): QueuedMessage {
  const { message, left } = inputMessage(slotId, typed, beside);
  if (message.chips.some((c) => c.kind === "selection")) hideSelection(slotId);
  if (message.chips.some((c) => c.kind === "diagnostics")) removeDiagnostics(slotId);
  patchSlot(slotId, { draft: "", extras: left });
  return message;
}

export function putBack(slotId: string, message: QueuedMessage) {
  // A conversation in the background keeps its chips in its own input area: their places are its tab's.
  const chips = inBackground(slotId) ? message.chips : message.restore(message.chips);
  const stray = chips.map((attachment) => ({ id: extraId(), attachment }));
  patchSlot(slotId, (s) => messageBack(s, { ...message, extras: [...stray, ...message.extras] }));
}

export function putBackDraft(conversationId: string, message: QueuedMessage) {
  const stray = message.chips.map((attachment) => ({ id: extraId(), attachment }));
  patchDraft(conversationId, (d) => messageBack(d, { ...message, extras: [...stray, ...message.extras] }));
}

export function putBackNewDraft(tabId: string, message: QueuedMessage) {
  const stray = message.chips.map((attachment) => ({ id: extraId(), attachment }));
  patchNewDraft(tabId, (d) => messageBack(d, { ...message, extras: [...stray, ...message.extras] }));
}

export function joinFits(slotId: string, typed: string, queued: QueuedMessage | null): boolean {
  if (!queued || !typed || withinCap(joinMessages(queued, inputMessage(slotId, typed, queued).message))) return true;
  toast(tooMuchMessage(), "error");
  return false;
}

export function queueMessage(slotId: string, raw: string): boolean {
  const typed = raw.trim();
  const queued = getSlot(slotId).queued;
  if (!typed || !joinFits(slotId, typed, queued)) return false;
  const taken = takeInput(slotId, typed, queued);
  patchSlot(slotId, { queued: queued ? joinMessages(queued, taken) : taken });
  return true;
}

export function giveBackQueued(slotId: string) {
  const queued = getSlot(slotId).queued;
  if (!queued) return;
  patchSlot(slotId, { queued: null });
  putBack(slotId, queued);
}

export function editQueued(slotId: string) {
  giveBackQueued(slotId);
  focusInput();
}

export function discardQueued(slotId: string) {
  patchSlot(slotId, { queued: null });
}

export function removeQueuedAttachment(slotId: string, attachment: Attachment) {
  patchSlot(slotId, (s) =>
    s.queued
      ? {
          queued: {
            ...s.queued,
            chips: s.queued.chips.filter((c) => c !== attachment),
            extras: s.queued.extras.filter((x) => x.attachment !== attachment),
          },
        }
      : {},
  );
}
