import { toast } from "@hatoba/ui";
import { t } from "@/i18n";
import { api, toAppError } from "@/ipc/api";
import type { AiTurnContext } from "@/ipc/types";
import { messageText } from "../queue";
import { approvalCall, canAskSide, newSideQuestion, reduceSideEvent, sideRunning, type SideQuestion } from "../side";
import { contextStartOf, getSlot, inBackground, patchDraft, patchSlot, slotOf, type QueuedMessage } from "../store";
import { extraId } from "./attach";
import { requestError, turnContext } from "./context";
import { takeInput } from "./queued";

let sideSeq = 0;

const sideInputs = new Map<number, { convId: string; raw: string; message: QueuedMessage }>();

export function discardSideInputsFor(convId: string) {
  for (const [id, entry] of sideInputs) {
    if (entry.convId === convId) sideInputs.delete(id);
  }
}

function patchSide(convId: string, id: number, update: (q: SideQuestion) => SideQuestion) {
  const target = slotOf(convId);
  if (target) patchSlot(target, (s) => (s.side?.id === id ? { side: update(s.side) } : {}));
}

function giveBackSideInput(convId: string, id: number) {
  const taken = sideInputs.get(id);
  if (!taken) return;
  sideInputs.delete(id);
  const { message } = taken;
  const target = slotOf(convId);
  const chips = target && !inBackground(target) ? message.restore(message.chips) : message.chips;
  const stray = chips.map((attachment) => ({ id: extraId(), attachment }));
  if (target)
    patchSlot(target, (s) => ({ draft: s.draft || taken.raw, extras: [...stray, ...message.extras, ...s.extras] }));
  else patchDraft(convId, (d) => ({ draft: d.draft || taken.raw, extras: [...stray, ...message.extras, ...d.extras] }));
}

/**
 * A side question already on its way in the conversation is replaced, and what it took from the input area
 * stays out.
 */
export function askSideQuestion(slotId: string, raw: string, fromInput = true, shown: string = raw): boolean {
  const slot = getSlot(slotId);
  const typed = raw.trim();
  const convId = slot.conversationId;
  if (!convId || !canAskSide(slot, typed)) return false;
  const context = turnContext(slotId);
  if (!context) {
    toast(t("ai.err.noModel"), "error");
    return false;
  }
  if (slot.side) sideInputs.delete(slot.side.id);
  const id = ++sideSeq;
  let text = typed;
  if (fromInput) {
    const taken = takeInput(slotId, typed);
    text = messageText(taken);
    // What goes back into the box when the question fails: what was typed, `/btw` included.
    sideInputs.set(id, { convId, raw: shown, message: taken });
  }
  void runSide(slotId, newSideQuestion(id, convId, typed, text), context, approvalCall(slot));
  return true;
}

export function retrySideQuestion(slotId: string) {
  const slot = getSlot(slotId);
  const q = slot.side;
  if (!q || sideRunning(q) || slot.conversationId !== q.conversationId || !canAskSide(slot, q.sent)) return;
  const context = turnContext(slotId);
  if (!context) {
    toast(t("ai.err.noModel"), "error");
    return;
  }
  void runSide(slotId, newSideQuestion(++sideSeq, q.conversationId, q.question, q.sent), context, approvalCall(slot));
}

async function runSide(slotId: string, q: SideQuestion, context: AiTurnContext, approval: string | null) {
  patchSlot(slotId, { side: q });
  const contextStart = contextStartOf(getSlot(slotId));
  const update = (f: (cur: SideQuestion) => SideQuestion) => patchSide(q.conversationId, q.id, f);
  try {
    const answer = await api.ai_side_question(
      { conversation_id: q.conversationId, question_id: q.id, text: q.sent, context, approval_call_id: approval },
      (ev) => update((cur) => reduceSideEvent(cur, ev)),
    );
    sideInputs.delete(q.id);
    update((cur) => (sideRunning(cur) ? { ...cur, phase: "done", answer: answer.text, finish: answer.finish } : cur));
  } catch (e) {
    // Refused, failed, or the vault locked (a stop gave the input back already, and a newer side question
    // or a message that replaced it keeps the input area as it is).
    giveBackSideInput(q.conversationId, q.id);
    // Stopped, replaced by a newer side question, or the vault locked.
    if (toAppError(e).code === "cancelled") update((cur) => (sideRunning(cur) ? { ...cur, phase: "stopped" } : cur));
    // What streamed before the failure goes: it may be the start of an answer that was dropped. A failure
    // that comes after the user stopped the question changes nothing.
    else
      update((cur) =>
        sideRunning(cur) ? { ...cur, phase: "error", answer: "", error: requestError(e, contextStart) } : cur,
      );
  }
}

export function stopSideQuestion(slotId: string) {
  const q = getSlot(slotId).side;
  if (!q || !sideRunning(q)) return;
  patchSide(q.conversationId, q.id, (cur) => ({ ...cur, phase: "stopped" }));
  giveBackSideInput(q.conversationId, q.id);
  void api.ai_side_stop(q.conversationId, q.id).catch(() => {});
}

export function dismissSideQuestion(slotId: string) {
  stopSideQuestion(slotId);
  patchSlot(slotId, { side: null });
}

/**
 * A message discards the slot's side question, whose bubble would otherwise stay below the new turn. What it
 * took from the input area stays out, since it was asked.
 */
export function discardSideQuestion(slotId: string) {
  const q = getSlot(slotId).side;
  if (!q) return;
  sideInputs.delete(q.id);
  if (sideRunning(q)) void api.ai_side_stop(q.conversationId, q.id).catch(() => {});
  patchSlot(slotId, { side: null });
}
