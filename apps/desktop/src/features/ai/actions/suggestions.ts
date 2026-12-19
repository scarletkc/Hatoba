import { useApp } from "@/app/store";
import { api } from "@/ipc/api";
import { getSlot, inBackground, patchSlot, slotOf, useAi, type Slot } from "../store";
import { turnContext } from "./context";

let suggestionSeq = 0;

/** Text or an attachment in the input area: the user started the next message. */
export function startedMessage(slot: Slot): boolean {
  return !!slot.draft || slot.extras.length > 0;
}

/** A suggestion stands for the next message, so it waits for an idle conversation and an empty input area. */
function canSuggest(slot: Slot): boolean {
  return (
    !!slot.conversationId &&
    !slot.turn &&
    !slot.remoteRunning &&
    !slot.compacting &&
    !slot.queued &&
    !startedMessage(slot)
  );
}

export function shownSuggestion(slot: Slot): string | null {
  const s = slot.suggestion;
  return s?.text && s.conversationId === slot.conversationId && canSuggest(slot) ? s.text : null;
}

/** After a reply, on a device that turned suggestions on. A conversation in a tab's background gets none. */
export function suggestNext(slotId: string) {
  if (!useApp.getState().prefs.ai_prompt_suggestions || inBackground(slotId)) return;
  const slot = getSlot(slotId);
  const convId = slot.conversationId;
  const context = turnContext(slotId);
  if (!convId || !context || !canSuggest(slot)) return;
  // Rust stops one still on its way.
  const id = ++suggestionSeq;
  patchSlot(slotId, { suggestion: { id, conversationId: convId, text: null } });
  // Rust adds no notes to the request, so it needs no screen.
  api.ai_suggest_message(convId, { ...context, screen: null }).then(
    (text) => settle(convId, id, text),
    () => settle(convId, id, null),
  );
}

function settle(convId: string, id: number, text: string | null) {
  const target = slotOf(convId);
  if (!target) return;
  patchSlot(target, (s) =>
    s.suggestion?.id !== id ? {} : { suggestion: text && canSuggest(s) ? { ...s.suggestion, text } : null },
  );
}

/** Typing, a message or another conversation in the slot discards it, and stops its request. */
export function dismissSuggestion(slotId: string) {
  const s = getSlot(slotId).suggestion;
  if (!s) return;
  if (s.text === null) void api.ai_suggest_stop(s.conversationId).catch(() => {});
  patchSlot(slotId, { suggestion: null });
}

export function dismissAllSuggestions() {
  for (const slotId of Object.keys(useAi.getState().slots)) dismissSuggestion(slotId);
}

/** Returns the text for the input box, once. */
export function takeSuggestion(slotId: string): string | null {
  const text = shownSuggestion(getSlot(slotId));
  if (text) patchSlot(slotId, { suggestion: null });
  return text;
}
