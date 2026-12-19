import type { AiEntryView, AiModelRef } from "@/ipc/types";

export const CHARS_PER_TOKEN = 4;

export const WARN_RATIO = 0.8;

export const AUTO_COMPACT_RATIO = 0.9;

/** Below this, the summary would be about as long as the messages it replaces. */
export const MIN_COMPACT_TOKENS = 2000;

export function estimateTokens(text: string): number {
  return Math.ceil(text.length / CHARS_PER_TOKEN);
}

function entryText(e: AiEntryView): string {
  switch (e.role) {
    case "user":
    case "summary":
      return e.text;
    case "tool":
      return e.content;
    case "assistant":
      return e.text + e.tool_calls.map((c) => c.name + c.arguments).join("");
  }
}

export function contextEntries(entries: AiEntryView[], contextStart: string | null): AiEntryView[] {
  if (!contextStart) return entries;
  const i = entries.findIndex((e) => e.entry_id === contextStart);
  return i < 0 ? entries : entries.slice(i);
}

/**
 * Counts the messages since the last summary, not the reported usage: that includes the system
 * prompt and the tool definitions, which compaction cannot shrink.
 */
export function worthCompacting(entries: AiEntryView[], contextStart: string | null, warn: boolean): boolean {
  let tokens = 0;
  for (const e of contextEntries(entries, contextStart)) {
    if (e.role !== "summary") tokens += estimateTokens(entryText(e));
  }
  return warn ? tokens > 0 : tokens >= MIN_COMPACT_TOKENS;
}

export interface MeterInput {
  entries: AiEntryView[];
  contextStart: string | null;
  model: AiModelRef | null;
  contextWindow: number | null;
  pending?: string;
  pendingChars?: number;
}

export interface MeterState {
  tokens: number;
  window: number | null;
  ratio: number | null;
  estimated: boolean;
  warn: boolean;
}

export function contextUsage({
  entries,
  contextStart,
  model,
  contextWindow,
  pending = "",
  pendingChars,
}: MeterInput): MeterState {
  let start = 0;
  if (contextStart) {
    const at = entries.findIndex((e) => e.entry_id === contextStart);
    if (at >= 0) start = at;
  }
  let base = 0;
  let estimated = false;
  let from = start;
  let hasUsage = false;
  for (let i = entries.length - 1; i >= start; i--) {
    const e = entries[i];
    if (e.role === "assistant" && e.usage) {
      base = e.usage.input_tokens + e.usage.output_tokens;
      estimated = e.usage.estimated;
      from = i + 1;
      hasUsage = true;
      break;
    }
  }
  if (!hasUsage && entries.length > start) estimated = true;
  let added = pendingChars !== undefined ? Math.ceil(pendingChars / CHARS_PER_TOKEN) : estimateTokens(pending);
  for (let i = from; i < entries.length; i++) added += estimateTokens(entryText(entries[i]));

  if (model) {
    for (let i = entries.length - 1; i >= 0; i--) {
      const e = entries[i];
      if (e.role !== "assistant") continue;
      if (e.provider_id !== model.provider_id || e.model_id !== model.model_id) estimated = true;
      break;
    }
  }

  const tokens = base + added;
  const window = contextWindow && contextWindow > 0 ? contextWindow : null;
  const ratio = window ? tokens / window : null;
  return { tokens, window, ratio, estimated, warn: ratio !== null && ratio >= WARN_RATIO };
}

export function formatTokens(n: number): string {
  if (n < 1000) return String(n);
  if (n < 10_000) return `${(n / 1000).toFixed(1).replace(/\.0$/, "")}k`;
  if (n < 1_000_000) return `${Math.round(n / 1000)}k`;
  return `${(n / 1_000_000).toFixed(1).replace(/\.0$/, "")}M`;
}

export type MessageFit = { level: "ok" } | { level: "warn" | "over"; tokens: number; window: number; ratio: number };

/**
 * Compaction cannot shrink the new message, so a message larger than the whole window cannot
 * be sent.
 */
export function messageFit(current: MeterState, messageTokens: number): MessageFit {
  if (current.window === null) return { level: "ok" };
  const tokens = current.tokens + messageTokens;
  const ratio = tokens / current.window;
  if (messageTokens > current.window)
    return { level: "over", tokens: messageTokens, window: current.window, ratio: messageTokens / current.window };
  if (ratio >= WARN_RATIO) return { level: "warn", tokens, window: current.window, ratio };
  return { level: "ok" };
}
