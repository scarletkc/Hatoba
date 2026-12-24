import type { AiEntryView } from "@/ipc/types";
import { type Note, parseMessage, SUMMARY_NOTES } from "./attachments";
import { contextEntries, entryText, estimateTokens } from "./meter";

/** As in Rust: a context that is only a summary has nothing left to summarize. */
export function compactable(entries: AiEntryView[], contextStart: string | null): boolean {
  return contextEntries(entries, contextStart).some((e) => e.role === "user" || e.role === "assistant");
}

/** Below this, the summary would be about as long as the messages it replaces. */
export const MIN_COMPACT_TOKENS = 2000;

/** Without the newest note of each kind that comes back with the summary, which drops the older ones. */
function shrinkableTokens(entries: AiEntryView[]): number {
  let tokens = 0;
  const kept = new Map<Note["kind"], number>();
  for (const e of entries) {
    if (e.role !== "summary") tokens += estimateTokens(entryText(e));
    if (e.role !== "user" && e.role !== "summary") continue;
    for (const note of parseMessage(e.text).notes) {
      if (!SUMMARY_NOTES.includes(note.kind) || !("body" in note)) continue;
      const size = estimateTokens(note.body);
      if (e.role === "summary") tokens += size;
      kept.set(note.kind, size);
    }
  }
  for (const size of kept.values()) tokens -= size;
  return tokens;
}

/**
 * Counts the messages since the last summary and the notes that newer ones replaced, not the
 * reported usage: that includes the system prompt and the tool definitions, which compaction
 * cannot shrink.
 */
export function worthCompacting(entries: AiEntryView[], contextStart: string | null, warn: boolean): boolean {
  const tokens = shrinkableTokens(contextEntries(entries, contextStart));
  return warn ? tokens > 0 : tokens >= MIN_COMPACT_TOKENS;
}
