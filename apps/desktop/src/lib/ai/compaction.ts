import type { AiEntryView } from "@/ipc/types";
import { parseMessage } from "./attachments";
import { contextEntries, entryText, estimateTokens } from "./meter";

/** As in Rust: a context that is only a summary has nothing left to summarize. */
export function compactable(entries: AiEntryView[], contextStart: string | null): boolean {
  return contextEntries(entries, contextStart).some((e) => e.role === "user" || e.role === "assistant");
}

/** Below this, the summary would be about as long as the messages it replaces. */
export const MIN_COMPACT_TOKENS = 2000;

/** Without the notes that come back with the summary: the memories and the lists of MCP tools and skills. */
function shrinkableTokens(e: AiEntryView): number {
  if (e.role === "summary") return 0;
  let tokens = estimateTokens(entryText(e));
  if (e.role !== "user") return tokens;
  for (const note of parseMessage(e.text).notes) {
    if (note.kind === "memory" || note.kind === "mcp_tools" || note.kind === "skills")
      tokens -= estimateTokens(note.body);
  }
  return tokens;
}

/**
 * Counts the messages since the last summary, not the reported usage: that includes the system
 * prompt and the tool definitions, which compaction cannot shrink.
 */
export function worthCompacting(entries: AiEntryView[], contextStart: string | null, warn: boolean): boolean {
  const tokens = contextEntries(entries, contextStart).reduce((n, e) => n + shrinkableTokens(e), 0);
  return warn ? tokens > 0 : tokens >= MIN_COMPACT_TOKENS;
}
