import type { AiEntryView, AiModelRef, AiUsage } from "@/ipc/types";
import { byteCount } from "../bytes";

/** The same as `crates/hatoba-ai/src/tokens.rs`, which automatic compaction goes by. */
const BYTES_PER_TOKEN = 4;

export const WARN_RATIO = 0.8;

export const AUTO_COMPACT_RATIO = 0.9;

/** What Auto stands for, in tokens. Keep in step with `AUTO_COMPACT_LIMIT_AUTO` in hatoba-core's model/settings.rs. */
export const AUTO_COMPACT_LIMIT_AUTO = 400_000;

export function tokensOfBytes(bytes: number): number {
  return Math.ceil(bytes / BYTES_PER_TOKEN);
}

export function estimateTokens(text: string): number {
  return tokensOfBytes(byteCount(text));
}

export function entryText(e: AiEntryView): string {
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

export interface MeterInput {
  entries: AiEntryView[];
  contextStart: string | null;
  model: AiModelRef | null;
  contextWindow: number | null;
  /** The setting: `null` is Auto. */
  compactLimit: number | null;
  pendingBytes?: number;
}

export interface MeterState {
  tokens: number;
  /** The model's context window, or the auto-compact limit when that is smaller. */
  window: number | null;
  modelWindow: number | null;
  ratio: number | null;
  estimated: boolean;
  warn: boolean;
}

export function contextUsage({
  entries,
  contextStart,
  model,
  contextWindow,
  compactLimit,
  pendingBytes = 0,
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
  let added = tokensOfBytes(pendingBytes);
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
  const modelWindow = contextWindow && contextWindow > 0 ? contextWindow : null;
  const window = modelWindow && Math.min(modelWindow, compactLimit ?? AUTO_COMPACT_LIMIT_AUTO);
  const ratio = window ? tokens / window : null;
  return { tokens, window, modelWindow, ratio, estimated, warn: ratio !== null && ratio >= WARN_RATIO };
}

export interface CacheHits {
  /** Shares of the input tokens that the provider's prompt cache served, from 0 to 1. */
  conversation: number;
  /** Null when the last response is the only one counted, or is not counted itself. */
  last: number | null;
  /** A provider that reports no cache counts looks the same as one that cached nothing. */
  reported: boolean;
}

/** Null while no response has usage that the provider reported. */
export function cacheHits(entries: AiEntryView[]): CacheHits | null {
  const usages = entries.flatMap((e) => (e.role === "assistant" ? [e.usage] : []));
  const counted = usages.filter((u) => u !== null && !u.estimated && u.input_tokens > 0) as AiUsage[];
  if (counted.length === 0) return null;
  const sum = (key: "input_tokens" | "cache_read_tokens" | "cache_write_tokens") =>
    counted.reduce((total, u) => total + u[key], 0);
  const last = counted[counted.length - 1];
  return {
    conversation: sum("cache_read_tokens") / sum("input_tokens"),
    last: counted.length > 1 && last === usages[usages.length - 1] ? last.cache_read_tokens / last.input_tokens : null,
    reported: sum("cache_read_tokens") + sum("cache_write_tokens") > 0,
  };
}

export function formatPercent(ratio: number): string {
  const percent = Math.min(999, Math.round(ratio * 100));
  return percent === 0 && ratio > 0 ? "<1%" : `${percent}%`;
}

export function formatTokens(n: number): string {
  if (n < 1000) return String(n);
  if (n < 10_000) return `${(n / 1000).toFixed(1).replace(/\.0$/, "")}k`;
  if (n < 1_000_000) return `${Math.round(n / 1000)}k`;
  return `${(n / 1_000_000).toFixed(1).replace(/\.0$/, "")}M`;
}

export type MessageFit = { level: "ok" } | { level: "warn" | "over"; tokens: number; window: number; ratio: number };

/**
 * Compaction cannot shrink the new message, so a message larger than the model's whole window
 * cannot be sent.
 */
export function messageFit(current: MeterState, messageTokens: number): MessageFit {
  if (current.window === null || current.modelWindow === null) return { level: "ok" };
  const tokens = current.tokens + messageTokens;
  const ratio = tokens / current.window;
  if (messageTokens > current.modelWindow)
    return {
      level: "over",
      tokens: messageTokens,
      window: current.modelWindow,
      ratio: messageTokens / current.modelWindow,
    };
  if (ratio >= WARN_RATIO) return { level: "warn", tokens, window: current.window, ratio };
  return { level: "ok" };
}
