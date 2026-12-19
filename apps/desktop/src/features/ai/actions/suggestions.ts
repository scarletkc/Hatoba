import { useApp } from "@/app/store";
import { api } from "@/ipc/api";
import { getSlot, inBackground, patchSlot, slotOf, useAi, type Slot, type Suggestion } from "../store";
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

function follows(slot: Slot, s: Suggestion): boolean {
  return s.conversationId === slot.conversationId && s.reply === slot.entries.at(-1)?.entry_id && canSuggest(slot);
}

export function shownSuggestion(slot: Slot): string | null {
  const s = slot.suggestion;
  return s?.text && follows(slot, s) ? s.text : null;
}

/** After a reply, on a device that turned suggestions on. A conversation in a tab's background gets none. */
export function suggestNext(slotId: string) {
  if (!useApp.getState().prefs.ai_prompt_suggestions || inBackground(slotId)) return;
  const slot = getSlot(slotId);
  const convId = slot.conversationId;
  const reply = slot.entries.at(-1);
  const context = turnContext(slotId);
  if (!convId || reply?.role !== "assistant" || !context || !canSuggest(slot)) return;
  // Rust stops one still on its way.
  const id = ++suggestionSeq;
  patchSlot(slotId, { suggestion: { id, conversationId: convId, reply: reply.entry_id, text: null } });
  // The reply's model and level, whatever the composer picked since: the request sends the
  // conversation only where it went, and reads the cache there. Rust adds no notes, so no screen.
  const asked = {
    ...context,
    provider_id: reply.provider_id,
    model_id: reply.model_id,
    effort: slot.conversation?.effort ?? null,
    screen: null,
  };
  api.ai_suggest_message(convId, asked).then(
    (text) => settle(convId, id, text),
    () => settle(convId, id, null),
  );
}

function settle(convId: string, id: number, text: string | null) {
  const target = slotOf(convId);
  if (!target) return;
  patchSlot(target, (s) =>
    s.suggestion?.id !== id ? {} : { suggestion: text && follows(s, s.suggestion) ? { ...s.suggestion, text } : null },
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
