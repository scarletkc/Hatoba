import { describe, expect, it } from "vitest";
import type { AiEntryView, AiUsage } from "@/ipc/types";
import { contextUsage, estimateTokens, formatTokens, messageFit, MIN_COMPACT_TOKENS, worthCompacting } from "./meter";

const user = (id: string, text: string): AiEntryView => ({ role: "user", entry_id: id, created_at: 0, text });
const tool = (id: string, content: string): AiEntryView => ({
  role: "tool",
  entry_id: id,
  created_at: 0,
  tool_call_id: "c",
  status: "ok",
  content,
  auto: null,
});
const summary = (id: string, text: string): AiEntryView => ({ role: "summary", entry_id: id, created_at: 0, text });
const assistant = (id: string, usage: AiUsage | null, model = "m1"): AiEntryView => ({
  role: "assistant",
  entry_id: id,
  created_at: 0,
  provider_id: "p",
  model_id: model,
  text: "ok",
  reasoning: null,
  tool_calls: [],
  finish: "stop",
  usage,
});
const M1 = { provider_id: "p", model_id: "m1" };

describe("context meter", () => {
  it("adds an estimate for text after the last reported usage", () => {
    const entries = [
      user("1", "hi"),
      assistant("2", { input_tokens: 900, output_tokens: 100, estimated: false }),
      tool("3", "x".repeat(400)),
    ];
    const m = contextUsage({ entries, contextStart: null, model: M1, contextWindow: 2000 });
    expect(m.tokens).toBe(1100);
    expect(m.ratio).toBeCloseTo(0.55);
    expect(m.estimated).toBe(false);
    expect(m.warn).toBe(false);
  });

  it("counts streamed text and warns at 80%", () => {
    const entries = [user("1", "hi"), assistant("2", { input_tokens: 1500, output_tokens: 100, estimated: false })];
    const m = contextUsage({ entries, contextStart: null, model: M1, contextWindow: 2000, pending: "y".repeat(40) });
    expect(m.tokens).toBe(1610);
    expect(m.warn).toBe(true);
  });

  it("marks estimates: server-estimated usage, no usage yet, and after a model switch", () => {
    const est = [user("1", "hi"), assistant("2", { input_tokens: 10, output_tokens: 5, estimated: true })];
    expect(contextUsage({ entries: est, contextStart: null, model: M1, contextWindow: null }).estimated).toBe(true);

    const fresh = [user("1", "x".repeat(8))];
    const m = contextUsage({ entries: fresh, contextStart: null, model: M1, contextWindow: null });
    expect(m).toMatchObject({ tokens: 2, estimated: true, ratio: null, window: null, warn: false });

    const switched = [
      user("1", "hi"),
      assistant("2", { input_tokens: 10, output_tokens: 5, estimated: false }),
      tool("3", "ok"),
      user("4", "next"),
    ];
    expect(
      contextUsage({
        entries: switched,
        contextStart: null,
        model: { provider_id: "p", model_id: "m2" },
        contextWindow: 100,
      }).estimated,
    ).toBe(true);
    expect(
      contextUsage({
        entries: switched,
        contextStart: null,
        model: M1,
        contextWindow: 100,
      }).estimated,
    ).toBe(false);
  });

  it("counts only entries from context_start", () => {
    const entries = [
      user("1", "a".repeat(4000)),
      assistant("2", { input_tokens: 5000, output_tokens: 500, estimated: false }),
      summary("3", "s".repeat(40)),
      user("4", "q".repeat(8)),
    ];
    const m = contextUsage({ entries, contextStart: "3", model: M1, contextWindow: 1000 });
    expect(m.tokens).toBe(12);
    expect(m.estimated).toBe(true);
  });

  it("is empty for an empty conversation", () => {
    expect(contextUsage({ entries: [], contextStart: null, model: null, contextWindow: 1000 })).toMatchObject({
      tokens: 0,
      estimated: false,
      ratio: 0,
    });
  });
});

describe("token helpers", () => {
  it("estimates about four characters per token", () => {
    expect(estimateTokens("")).toBe(0);
    expect(estimateTokens("abcde")).toBe(2);
  });

  it("formats counts compactly", () => {
    expect(formatTokens(950)).toBe("950");
    expect(formatTokens(1200)).toBe("1.2k");
    expect(formatTokens(4000)).toBe("4k");
    expect(formatTokens(128_400)).toBe("128k");
    expect(formatTokens(1_000_000)).toBe("1M");
    expect(formatTokens(1_250_000)).toBe("1.3M");
  });
});

describe("whether compacting is worth it", () => {
  const enough = "x".repeat(MIN_COMPACT_TOKENS * 4);

  it("needs enough messages, however much the system prompt and tools take", () => {
    const short = [user("1", "hi"), assistant("2", { input_tokens: 20_000, output_tokens: 10, estimated: false })];
    expect(worthCompacting(short, null, false)).toBe(false);
    expect(worthCompacting([...short, tool("3", enough)], null, false)).toBe(true);
  });

  it("counts only what follows the last summary", () => {
    const compacted = [user("1", enough), summary("2", enough)];
    expect(worthCompacting(compacted, "2", false)).toBe(false);
    expect(worthCompacting(compacted, "2", true)).toBe(false);
    expect(worthCompacting([...compacted, user("3", enough)], "2", false)).toBe(true);
  });

  it("is always worth it near the limit, unless there is nothing to compact", () => {
    expect(worthCompacting([user("1", "hi")], null, true)).toBe(true);
    expect(worthCompacting([], null, true)).toBe(false);
  });
});

describe("how the next message fits", () => {
  const state = (tokens: number, window: number | null) => ({
    tokens,
    window,
    ratio: window ? tokens / window : null,
    estimated: false,
    warn: false,
  });

  it("says nothing without a context window or below 80%", () => {
    expect(messageFit(state(500_000, null), 900_000)).toEqual({ level: "ok" });
    expect(messageFit(state(30_000, 100_000), 49_000)).toEqual({ level: "ok" });
  });

  it("warns from 80% of the window with the current context", () => {
    expect(messageFit(state(30_000, 100_000), 50_000)).toEqual({
      level: "warn",
      tokens: 80_000,
      window: 100_000,
      ratio: 0.8,
    });
    // Past the window together, but compaction can make room: still a warning.
    expect(messageFit(state(90_000, 100_000), 50_000)).toMatchObject({ level: "warn", tokens: 140_000 });
  });

  it("blocks a message larger than the whole window", () => {
    expect(messageFit(state(0, 100_000), 100_001)).toEqual({
      level: "over",
      tokens: 100_001,
      window: 100_000,
      ratio: 1.00001,
    });
    expect(messageFit(state(0, 100_000), 100_000).level).toBe("warn");
  });
});
