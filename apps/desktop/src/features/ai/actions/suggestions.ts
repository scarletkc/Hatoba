import { useApp } from "@/app/store";
import { api } from "@/ipc/api";
import type { AiTurnContext } from "@/ipc/types";
import { getSlot, inBackground, patchSlot, slotOf, useAi, type Slot, type Suggestion } from "../store";

let suggestionSeq = 0;

/** Text or an attachment in the input area: the user started the next message. */
function startedMessage(slot: Slot): boolean {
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

/** Still the slot's conversation, and nothing after its reply, such as entries a sync brings. */
function current(slot: Slot, s: Suggestion): boolean {
  return s.conversationId === slot.conversationId && s.reply === slot.entries.at(-1)?.entry_id;
}

/**
 * The conversation went on, or the user started the next message while the request still runs. One that
 * arrived stays under what the user types, so it shows again once the input area is empty.
 */
export function suggestionOutdated(slot: Slot): boolean {
  const s = slot.suggestion;
  return !!s && (!current(slot, s) || (s.text === null && startedMessage(slot)));
}

export function shownSuggestion(slot: Slot): string | null {
  const s = slot.suggestion;
  return s?.text && current(slot, s) && canSuggest(slot) ? s.text : null;
}

/**
 * After a reply, on a device that turned suggestions on. A conversation in a tab's background gets none.
 * `context` is what the turn's requests went out with, whatever the slot picked or moved to since: the
 * request goes to the reply's model at its level with the same host and tools, so it sends nothing anywhere
 * that the user's sending did not, and reads the cache there.
 */
export function suggestNext(slotId: string, context: AiTurnContext) {
  if (!useApp.getState().prefs.ai_prompt_suggestions || inBackground(slotId)) return;
  const slot = getSlot(slotId);
  const convId = slot.conversationId;
  const reply = slot.entries.at(-1);
  if (!convId || reply?.role !== "assistant" || !canSuggest(slot)) return;
  // Rust stops one still on its way.
  const id = ++suggestionSeq;
  patchSlot(slotId, { suggestion: { id, conversationId: convId, reply: reply.entry_id, text: null } });
  // Rust adds no notes to the request, so it needs no screen.
  api.ai_suggest_message(convId, reply.entry_id, { ...context, screen: null }).then(
    (text) => settle(convId, id, text),
    () => settle(convId, id, null),
  );
}

function settle(convId: string, id: number, text: string | null) {
  const target = slotOf(convId);
  if (!target) return;
  patchSlot(target, (s) =>
    s.suggestion?.id !== id
      ? {}
      : { suggestion: text && current(s, s.suggestion) && canSuggest(s) ? { ...s.suggestion, text } : null },
  );
}

/** Also stops a request still on its way. */
export function dismissSuggestion(slotId: string) {
  const s = getSlot(slotId).suggestion;
  if (!s) return;
  if (s.text === null) void api.ai_suggest_stop(s.conversationId).catch(() => {});
  patchSlot(slotId, { suggestion: null });
}

export function dismissAllSuggestions() {
  for (const slotId of Object.keys(useAi.getState().slots)) dismissSuggestion(slotId);
}
