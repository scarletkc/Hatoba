import type { AiTurnEndReason } from "@/ipc/types";
import { attachmentBytes, composeMessage, MESSAGE_MAX_BYTES, type Attachment } from "@/lib/ai/attachments";
import type { InputChip, PendingAttachment, QueuedMessage, Slot } from "./store";

export function messageAttachments(m: QueuedMessage): Attachment[] {
  return [...m.chips, ...m.extras.map((x) => x.attachment)];
}

export function messageText(m: QueuedMessage): string {
  return composeMessage(m.typed, messageAttachments(m));
}

export function withinCap(m: QueuedMessage): boolean {
  return messageAttachments(m).reduce((n, a) => n + attachmentBytes(a), 0) <= MESSAGE_MAX_BYTES;
}

/**
 * The diagnostics and the selection go before them, as in any message (`orderAttachments`), and the skill or
 * prompt of a `/` command that both ran goes once.
 */
export function joinMessages(first: QueuedMessage, then: QueuedMessage): QueuedMessage {
  // A `/` command run in both keeps the later run's skill or prompt.
  const rerun = new Set(then.extras.flatMap((x) => (x.command ? [x.command] : [])));
  return {
    typed: [first.typed, then.typed].filter(Boolean).join("\n\n"),
    chips: [...first.chips, ...then.chips],
    extras: [...first.extras.filter((x) => !x.command || !rerun.has(x.command)), ...then.extras],
    restore: (kept) => [...first.restore(kept), ...then.restore(kept)],
  };
}

export function pickInput(
  live: readonly InputChip[],
  extras: readonly PendingAttachment[],
  beside: readonly Attachment[] = [],
): { chips: InputChip[]; extras: PendingAttachment[]; left: PendingAttachment[] } {
  const kinds = new Set(beside.map((a) => a.kind));
  const taken: PendingAttachment[] = [];
  const left: PendingAttachment[] = [];
  for (const x of extras) {
    const kind = x.attachment.kind;
    if (kind === "selection" || kind === "diagnostics") {
      if (kinds.has(kind)) {
        left.push(x);
        continue;
      }
      kinds.add(kind);
    }
    taken.push(x);
  }
  return { chips: live.filter((c) => !kinds.has(c.kind)), extras: taken, left };
}

export function takenBeside(attachments: readonly Attachment[], queued: QueuedMessage | null): Attachment[] {
  const kinds = new Set(queued ? messageAttachments(queued).map((a) => a.kind) : []);
  return attachments.filter((a) => {
    if (a.kind !== "selection" && a.kind !== "diagnostics") return true;
    if (kinds.has(a.kind)) return false;
    kinds.add(a.kind);
    return true;
  });
}

export function messageBack(s: Pick<Slot, "draft" | "extras">, m: QueuedMessage): Pick<Slot, "draft" | "extras"> {
  return { draft: s.draft.trim() ? `${m.typed}\n\n${s.draft}` : m.typed, extras: [...m.extras, ...s.extras] };
}

export function sendsQueued(reason: AiTurnEndReason, stoppedByUser: boolean): boolean {
  return reason === "completed" || (reason === "stopped" && stoppedByUser);
}
