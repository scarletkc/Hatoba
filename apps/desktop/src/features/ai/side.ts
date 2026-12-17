import type { AiFinish, AiSideEvent } from "@/ipc/types";
import type { Slot } from "./store";
import { approvalOf } from "./turn";

/**
 * Nothing stores either: closing the bubble, a newer side question, a message or another conversation in the
 * slot discards them.
 */
export interface SideQuestion {
  id: number;
  conversationId: string;
  question: string;
  /** What went to Rust: the attachment blocks the input area added, then the typed text (spec §13.3). */
  sent: string;
  phase: "waiting" | "thinking" | "streaming" | "done" | "stopped" | "error";
  answer: string;
  finish: AiFinish | null;
  error: string | null;
}

export function newSideQuestion(id: number, conversationId: string, question: string, sent: string): SideQuestion {
  return { id, conversationId, question, sent, phase: "waiting", answer: "", finish: null, error: null };
}

/** `restarted`: the answer called tools, so Rust asks again without them and what streamed goes. */
export function reduceSideEvent(q: SideQuestion, ev: AiSideEvent): SideQuestion {
  if (!sideRunning(q)) return q;
  switch (ev.kind) {
    case "reasoning":
      return q.phase === "waiting" ? { ...q, phase: "thinking" } : q;
    case "text":
      return { ...q, phase: "streaming", answer: q.answer + ev.delta };
    case "restarted":
      return { ...q, phase: "waiting", answer: "" };
  }
}

export function sideRunning(q: SideQuestion | null | undefined): boolean {
  return !!q && (q.phase === "waiting" || q.phase === "thinking" || q.phase === "streaming");
}

export function canAskSide(slot: Pick<Slot, "conversationId" | "compacting" | "loading">, text: string): boolean {
  return !!slot.conversationId && !slot.compacting && !slot.loading && !!text.trim();
}

export function approvalCall(slot: Slot): string | null {
  return approvalOf(slot.turn)?.id ?? null;
}
