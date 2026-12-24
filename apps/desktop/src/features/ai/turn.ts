import type {
  AiAutoVerdict,
  AiEntryView,
  AiErrorCause,
  AiFileChange,
  AiRetry,
  AiToolCall,
  AiTurnEvent,
  AiUsage,
  McpToolInfo,
} from "@/ipc/types";
import { byteCount } from "@/lib/bytes";
import type { HardRule } from "./rules/autoRules";

export interface LiveResponse {
  text: string;
  reasoning: string;
  /** Of `text` and `reasoning`, added up as they stream: counting them again on every event would be slow. */
  bytes: number;
  thinking: boolean;
  toolCalls: AiToolCall[];
  usage: AiUsage | null;
}

export type CallState = "approval" | "judging" | "running";

export type AutoAsk = { rule: HardRule } | { verdict: AiAutoVerdict };

export interface CallInfo {
  id: string;
  state: CallState;
  mcp?: McpToolInfo | null;
  auto?: AutoAsk | null;
}

/** A failed request goes again at `until`, by this computer's clock. */
export interface RetryWait extends AiRetry {
  until: number;
}

export function retryWait(retry: AiRetry): RetryWait {
  return { ...retry, until: Date.now() + retry.wait_ms };
}

export interface RequestError {
  status: number | null;
  message: string;
  cause: AiErrorCause;
  /**
   * Where the context of the failed request started. Once the conversation's starts elsewhere, it was
   * compacted since, here or on another device.
   */
  contextStart: string | null;
}

export interface TurnState {
  phase: "starting" | "waiting" | "streaming" | "tools";
  live: LiveResponse | null;
  retry: RetryWait | null;
  calls: CallInfo[];
  error: RequestError | null;
}

export type TurnOutcome = { reason: "stopped" | "length" | "refused" | "empty" } | ({ reason: "error" } & RequestError);

export interface TurnSnapshot {
  entries: AiEntryView[];
  turn: TurnState | null;
  outcome: TurnOutcome | null;
  contextStart: string | null;
  effortIgnored?: boolean;
}

export function newTurn(): TurnState {
  return { phase: "starting", live: null, retry: null, calls: [], error: null };
}

export function withCall(calls: readonly CallInfo[], call: CallInfo): CallInfo[] {
  const i = calls.findIndex((c) => c.id === call.id);
  return i < 0 ? [...calls, call] : calls.map((c, at) => (at === i ? call : c));
}

export function approvalOf(turn: TurnState | null | undefined): CallInfo | null {
  return turn?.calls.find((c) => c.state === "approval") ?? null;
}

const emptyLive = (): LiveResponse => ({
  text: "",
  reasoning: "",
  bytes: 0,
  thinking: false,
  toolCalls: [],
  usage: null,
});

export const LOCAL_ENTRY = "~local";

const isPending = (e: AiEntryView) => e.entry_id.startsWith("~");

/**
 * Stored entries are ordered by `entry_id` (UUIDv7, §13.7), and what Rust stores before the user's pending
 * message (a stopped turn's cancelled results, a summary) comes before it, whichever reaches the panel first.
 */
export function upsertEntry(entries: AiEntryView[], entry: AiEntryView): AiEntryView[] {
  const i = entries.findIndex((e) => e.entry_id === entry.entry_id);
  if (i >= 0) {
    const next = entries.slice();
    next[i] = entry;
    return next;
  }
  if (isPending(entry)) return [...entries, entry];
  const at = entries.findIndex((e) => isPending(e) || e.entry_id > entry.entry_id);
  return at < 0 ? [...entries, entry] : [...entries.slice(0, at), entry, ...entries.slice(at)];
}

export function placeUserEntry(entries: AiEntryView[], entry: AiEntryView): AiEntryView[] {
  return upsertEntry(
    entries.filter((e) => e.entry_id !== LOCAL_ENTRY),
    entry,
  );
}

export function reduceTurnEvent(s: TurnSnapshot, ev: AiTurnEvent): TurnSnapshot {
  const turn = s.turn;
  switch (ev.kind) {
    case "opened":
      return s;
    case "request_started":
      return {
        ...s,
        outcome: null,
        turn: { ...(turn ?? newTurn()), phase: "waiting", live: emptyLive(), retry: null, error: null },
      };
    case "retrying":
      if (!turn) return s;
      return { ...s, turn: { ...turn, live: turn.live && emptyLive(), retry: retryWait(ev.retry) } };
    case "thinking":
      if (!turn) return s;
      return {
        ...s,
        turn: { ...turn, phase: "streaming", live: { ...(turn.live ?? emptyLive()), thinking: true }, retry: null },
      };
    case "text":
    case "reasoning":
    case "tool_call":
    case "usage": {
      if (!turn) return s;
      const live = turn.live ?? emptyLive();
      const next: LiveResponse =
        ev.kind === "text"
          ? { ...live, text: live.text + ev.delta, bytes: live.bytes + byteCount(ev.delta) }
          : ev.kind === "reasoning"
            ? { ...live, reasoning: live.reasoning + ev.delta, bytes: live.bytes + byteCount(ev.delta) }
            : ev.kind === "tool_call"
              ? { ...live, toolCalls: [...live.toolCalls, { id: ev.id, name: ev.name, arguments: ev.arguments }] }
              : {
                  ...live,
                  usage: {
                    input_tokens: ev.input_tokens,
                    output_tokens: ev.output_tokens,
                    estimated: ev.estimated,
                    cache_read_tokens: ev.cache_read_tokens,
                    cache_write_tokens: ev.cache_write_tokens,
                  },
                };
      return { ...s, turn: { ...turn, phase: "streaming", live: next, retry: null } };
    }
    case "entry": {
      const next = { ...s, entries: upsertEntry(s.entries, ev.entry), turn: turn && { ...turn, retry: null } };
      if (ev.entry.role === "summary") return { ...next, contextStart: ev.entry.entry_id };
      if (!next.turn || ev.entry.role !== "assistant") return next;
      return { ...next, turn: { ...next.turn, live: null } };
    }
    case "done":
      if (!turn) return s;
      return {
        ...s,
        turn: { ...turn, live: null, retry: null, phase: ev.finish === "tool_calls" ? "tools" : turn.phase },
      };
    case "removed":
      return { ...s, entries: entriesBefore(s.entries, ev.entry_id) };
    case "effort_ignored":
      return { ...s, effortIgnored: true };
    case "tool_ran":
      return s;
    case "error": {
      const { status, message, cause } = ev;
      const error: RequestError = { status, message, cause, contextStart: s.contextStart };
      return turn ? { ...s, turn: { ...turn, error } } : { ...s, outcome: { reason: "error", ...error } };
    }
    case "turn_ended": {
      let outcome: TurnOutcome | null;
      switch (ev.reason) {
        case "completed":
          outcome = null;
          break;
        case "error":
          outcome = turn?.error
            ? { reason: "error", ...turn.error }
            : s.outcome?.reason === "error"
              ? s.outcome
              : { reason: "error", status: null, message: "", cause: "other", contextStart: s.contextStart };
          break;
        default:
          outcome = { reason: ev.reason };
      }
      return { ...s, turn: null, outcome };
    }
  }
}

/**
 * A command's conversation view can be older than a summary its turn already stored, so it must not move the
 * start back.
 */
export function laterContextStart(entries: AiEntryView[], a: string | null, b: string | null): string | null {
  if (!a || !b || a === b) return a ?? b;
  const ia = entries.findIndex((e) => e.entry_id === a);
  const ib = entries.findIndex((e) => e.entry_id === b);
  if (ia < 0) return b;
  if (ib < 0) return a;
  return ia > ib ? a : b;
}

/** A reply the user stopped before any of it arrived: it only keeps that they did, so nothing shows it. */
export function blankStop(entry: AiEntryView): boolean {
  return entry.role === "assistant" && entry.interrupted && !entry.text.trim() && entry.tool_calls.length === 0;
}

/**
 * Whether the user stopped the last turn, as its entries tell once its outcome is gone. A reply that a failed
 * request cut off is `interrupted` too and its calls are cancelled, but its `finish` is `length`.
 */
export function endsStopped(entries: AiEntryView[]): boolean {
  const i = entries.findLastIndex((e) => e.role !== "tool");
  const last = entries[i];
  if (last?.role !== "assistant" || last.finish === "length") return false;
  return last.interrupted || entries.slice(i + 1).some((e) => e.role === "tool" && e.status === "cancelled");
}

export function entriesBefore(entries: AiEntryView[], entryId: string): AiEntryView[] {
  const i = entries.findIndex((e) => e.entry_id === entryId);
  return i < 0 ? entries : entries.slice(0, i);
}

export function laterMessages(entries: AiEntryView[], entryId: string): number {
  const i = entries.findIndex((e) => e.entry_id === entryId);
  return i < 0 ? 0 : entries.slice(i + 1).filter((e) => e.role !== "tool" && !blankStop(e)).length;
}

export interface EditedFiles {
  revert: AiFileChange[];
  untracked: number;
}

export function editedFiles(entries: AiEntryView[], changes: AiFileChange[], entryId: string): EditedFiles {
  const i = entries.findIndex((e) => e.entry_id === entryId);
  if (i < 0) return { revert: [], untracked: 0 };
  const deleted = entries.slice(i + 1);
  const responses = new Set(deleted.flatMap((e) => (e.role === "assistant" ? [e.entry_id] : [])));
  const kept = changes.filter((c) => responses.has(c.response_id));
  const keyOf = (c: AiFileChange) => `${c.response_id}:${c.tool_call_id}`;
  const known = new Set(kept.filter((c) => c.state !== "dropped").map(keyOf));
  // A dropped change stays on the host too, also one whose write failed partway (its result is an error).
  const staying = new Set(kept.filter((c) => c.state === "dropped").map(keyOf));
  let response: (AiEntryView & { role: "assistant" }) | null = null;
  for (const e of deleted) {
    if (e.role === "assistant") response = e;
    if (e.role !== "tool" || e.status !== "ok" || !response) continue;
    const call = response.tool_calls.find((c) => c.id === e.tool_call_id);
    const key = `${response.entry_id}:${e.tool_call_id}`;
    if ((call?.name === "edit_file" || call?.name === "write_file") && !known.has(key)) staying.add(key);
  }
  return { revert: kept.filter((c) => c.state === "written" || c.state === "unfinished"), untracked: staying.size };
}

/** The `data-reveal` key of a call's block: by its response too, since responses may reuse call ids. */
export function callRevealKey(responseId: string, callId: string): string {
  return `call:${responseId}:${callId}`;
}

export function revealKey(entries: AiEntryView[], entry: AiEntryView): string | null {
  if (entry.role !== "tool") return `entry:${entry.entry_id}`;
  const at = entries.indexOf(entry);
  const response = entries
    .slice(0, at < 0 ? entries.length : at)
    .findLast((e) => e.role === "assistant" && e.tool_calls.some((c) => c.id === entry.tool_call_id));
  return response ? callRevealKey(response.entry_id, entry.tool_call_id) : null;
}

/**
 * The tool calls of the newest assistant entry that have no result yet, in order. Results answer the
 * calls with their id in order, as Rust pairs them, so of calls that share an id the first ones are
 * answered first.
 */
export function unansweredCalls(entries: AiEntryView[]): AiToolCall[] {
  for (let i = entries.length - 1; i >= 0; i--) {
    const e = entries[i];
    if (e.role !== "assistant") continue;
    const results = new Map<string, number>();
    for (const x of entries.slice(i + 1))
      if (x.role === "tool") results.set(x.tool_call_id, (results.get(x.tool_call_id) ?? 0) + 1);
    return e.tool_calls.filter((c) => {
      const left = results.get(c.id) ?? 0;
      if (left > 0) results.set(c.id, left - 1);
      return left === 0;
    });
  }
  return [];
}
