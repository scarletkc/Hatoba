import { describe, expect, it } from "vitest";
import type { AiEntryView, AiUsage } from "@/ipc/types";
import { cacheHits, contextUsage, estimateTokens, formatPercent, formatTokens, messageFit } from "./meter";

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
const assistant = (
  id: string,
  usage: (Omit<AiUsage, "cache_read_tokens" | "cache_write_tokens"> & Partial<AiUsage>) | null,
  model = "m1",
): AiEntryView => ({
  role: "assistant",
  entry_id: id,
  created_at: 0,
  provider_id: "p",
  model_id: model,
  text: "ok",
  reasoning: null,
  tool_calls: [],
  finish: "stop",
  usage: usage && { cache_read_tokens: 0, cache_write_tokens: 0, ...usage },
  interrupted: false,
});
const M1 = { provider_id: "p", model_id: "m1" };

describe("context meter", () => {
  it("adds an estimate for text after the last reported usage", () => {
    const entries = [
      user("1", "hi"),
      assistant("2", { input_tokens: 900, output_tokens: 100, estimated: false }),
      tool("3", "x".repeat(400)),
    ];
    const m = contextUsage({ entries, contextStart: null, model: M1, contextWindow: 2000, compactLimit: null });
    expect(m.tokens).toBe(1100);
    expect(m.ratio).toBeCloseTo(0.55);
    expect(m.estimated).toBe(false);
    expect(m.warn).toBe(false);
  });

  it("counts streamed text and warns at 80%", () => {
    const entries = [user("1", "hi"), assistant("2", { input_tokens: 1500, output_tokens: 100, estimated: false })];
    const m = contextUsage({
      entries,
      contextStart: null,
      model: M1,
      contextWindow: 2000,
      compactLimit: null,
      pendingBytes: 40,
    });
    expect(m.tokens).toBe(1610);
    expect(m.warn).toBe(true);
  });

  it("marks estimates: server-estimated usage, no usage yet, and after a model switch", () => {
    const est = [user("1", "hi"), assistant("2", { input_tokens: 10, output_tokens: 5, estimated: true })];
    expect(
      contextUsage({ entries: est, contextStart: null, model: M1, contextWindow: null, compactLimit: null }).estimated,
    ).toBe(true);

    const fresh = [user("1", "x".repeat(8))];
    const m = contextUsage({ entries: fresh, contextStart: null, model: M1, contextWindow: null, compactLimit: null });
    expect(m).toMatchObject({ tokens: 2, estimated: true, modelWindow: null, warn: false });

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
        compactLimit: null,
      }).estimated,
    ).toBe(true);
    expect(
      contextUsage({
        entries: switched,
        contextStart: null,
        model: M1,
        contextWindow: 100,
        compactLimit: null,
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
    const m = contextUsage({ entries, contextStart: "3", model: M1, contextWindow: 1000, compactLimit: null });
    expect(m.tokens).toBe(12);
    expect(m.estimated).toBe(true);
  });

  it("measures against the auto-compact limit when the model's window is larger", () => {
    const entries = [user("1", "hi"), assistant("2", { input_tokens: 170_000, output_tokens: 0, estimated: false })];
    const at = (contextWindow: number | null, compactLimit: number | null) =>
      contextUsage({ entries, contextStart: null, model: M1, contextWindow, compactLimit });
    expect(at(1_000_000, 200_000)).toMatchObject({ window: 200_000, ratio: 0.85, warn: true });
    expect(at(1_000_000, null)).toMatchObject({ window: 400_000, ratio: 0.425, warn: false });
    expect(at(200_000, 500_000)).toMatchObject({ window: 200_000, warn: true });
    expect(at(null, 200_000)).toMatchObject({ window: 200_000, modelWindow: null, warn: true });
  });

  it("is empty for an empty conversation", () => {
    expect(
      contextUsage({ entries: [], contextStart: null, model: null, contextWindow: 1000, compactLimit: null }),
    ).toMatchObject({
      tokens: 0,
      estimated: false,
      ratio: 0,
    });
  });
});

describe("token helpers", () => {
  it("estimates about four UTF-8 bytes per token, as Rust does", () => {
    expect(estimateTokens("")).toBe(0);
    expect(estimateTokens("abcde")).toBe(2);
    expect(estimateTokens("重启服务")).toBe(3);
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

describe("how the next message fits", () => {
  const state = (tokens: number, window: number) => ({
    tokens,
    window,
    modelWindow: window,
    ratio: tokens / window,
    estimated: false,
    warn: false,
  });

  it("says nothing below 80%", () => {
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

  it("only warns about a message that passes the auto-compact limit but fits the model", () => {
    const limited = { ...state(0, 100_000), modelWindow: 1_000_000 };
    expect(messageFit(limited, 150_000)).toMatchObject({ level: "warn", window: 100_000 });
    expect(messageFit(limited, 1_000_001)).toMatchObject({ level: "over", window: 1_000_000 });
  });

  it("only warns when the model's window is unknown", () => {
    const unknown = { ...state(350_000, 400_000), modelWindow: null };
    expect(messageFit(unknown, 20_000)).toMatchObject({ level: "warn", ratio: 0.925 });
    expect(messageFit(unknown, 900_000).level).toBe("warn");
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

describe("cache hit rate", () => {
  const response = (id: string, input: number, read: number, write = 0, estimated = false) =>
    assistant(id, {
      input_tokens: input,
      output_tokens: 10,
      estimated,
      cache_read_tokens: read,
      cache_write_tokens: write,
    });

  it("weighs the conversation's responses by their input", () => {
    const hits = cacheHits([user("1", "hi"), response("2", 1000, 0, 900), tool("3", "x"), response("4", 3000, 2700)]);
    expect(hits).toEqual({ conversation: 0.675, last: 0.9, reported: true });
  });

  it("gives one figure while one response counts, and none before", () => {
    expect(cacheHits([user("1", "hi")])).toBeNull();
    expect(cacheHits([assistant("1", null), response("2", 500, 0, 0, true)])).toBeNull();
    expect(cacheHits([response("1", 1000, 0, 900)])).toEqual({ conversation: 0, last: null, reported: true });
  });

  it("leaves out estimated responses, also as the last one", () => {
    const entries = [response("1", 1000, 0), response("2", 1000, 800), response("3", 9000, 0, 0, true)];
    expect(cacheHits(entries)).toEqual({ conversation: 0.4, last: null, reported: true });
  });

  it("tells a provider that reports no cache counts from a miss", () => {
    expect(cacheHits([response("1", 1000, 0), response("2", 2000, 0)])?.reported).toBe(false);
    expect(cacheHits([response("1", 1000, 0, 900), response("2", 2000, 0, 1900)])?.reported).toBe(true);
  });

  it("shows a small share as less than 1%", () => {
    expect([0, 0.001, 0.876, 1].map(formatPercent)).toEqual(["0%", "<1%", "88%", "100%"]);
  });
});
