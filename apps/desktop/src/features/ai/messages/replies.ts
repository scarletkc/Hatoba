import type { AiEntryView } from "@/ipc/types";
import { pairResults } from "@/lib/ai/fork";
import { blankStop } from "../turn";

export interface ReplyEnd {
  text: string;
  at: number;
}

export interface Replies {
  ends: Map<string, ReplyEnd>;
  open: string | null;
}

interface Reply {
  last: string;
  parts: string[];
  at: number;
}

/**
 * A message keeps its leading indentation, which can make a code block, and loses only the blank lines
 * around it. A call's result counts for its reply, even when sync stored it after the user's next message.
 * Calls and results pair as in Rust's `pair_results`, so a reused ID or a duplicate result doesn't move another
 * reply's time.
 */
export function replies(entries: AiEntryView[]): Replies {
  const pairs = pairResults(entries);
  const list: Reply[] = [];
  let reply: Reply | null = null;
  for (const [i, e] of entries.entries()) {
    if (e.role === "user") reply = null;
    if (e.role !== "assistant" || blankStop(e)) continue;
    if (!reply) list.push((reply = { last: e.entry_id, parts: [], at: 0 }));
    reply.last = e.entry_id;
    reply.at = Math.max(reply.at, e.created_at);
    if (e.text.trim()) reply.parts.push(e.text.replace(/^(?:[ \t]*\n)+/, "").trimEnd());
    for (const c of e.tool_calls.keys()) {
      const answer = pairs.get(`${i}:${c}`);
      if (answer !== undefined) reply.at = Math.max(reply.at, entries[answer].created_at);
    }
  }
  return {
    ends: new Map(list.map((r) => [r.last, { text: r.parts.join("\n\n"), at: r.at }])),
    open: reply?.last ?? null,
  };
}
