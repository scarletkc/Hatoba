import { describe, expect, it } from "vitest";
import type { AiEntryView } from "@/ipc/types";
import { noteBlock } from "./attachments";
import { compactable, MIN_COMPACT_TOKENS, worthCompacting } from "./compaction";

const user = (id: string, text: string): AiEntryView => ({ role: "user", entry_id: id, created_at: 0, text });
const summary = (id: string, text: string): AiEntryView => ({ role: "summary", entry_id: id, created_at: 0, text });
const tool = (id: string, content: string): AiEntryView => ({
  role: "tool",
  entry_id: id,
  created_at: 0,
  tool_call_id: "c",
  status: "ok",
  content,
  auto: null,
});
const assistant = (id: string, input_tokens: number): AiEntryView => ({
  role: "assistant",
  entry_id: id,
  created_at: 0,
  provider_id: "p",
  model_id: "m1",
  text: "ok",
  reasoning: null,
  tool_calls: [],
  finish: "stop",
  usage: { input_tokens, output_tokens: 10, estimated: false, cache_read_tokens: 0, cache_write_tokens: 0 },
  interrupted: false,
});
const enough = "x".repeat(MIN_COMPACT_TOKENS * 4);

describe("whether there is anything to compact", () => {
  it("needs a message after the last summary", () => {
    expect(compactable([], null)).toBe(false);
    expect(compactable([user("1", "hi")], null)).toBe(true);
    const compacted = [user("1", "hi"), summary("2", "They said hi.")];
    expect(compactable(compacted, "2")).toBe(false);
    expect(compactable([...compacted, user("3", "and now?")], "2")).toBe(true);
  });
});

describe("whether compacting is worth it", () => {
  it("needs enough messages, however much the system prompt and tools take", () => {
    const short = [user("1", "hi"), assistant("2", 20_000)];
    expect(worthCompacting(short, null, false)).toBe(false);
    expect(worthCompacting([...short, tool("3", enough)], null, false)).toBe(true);
  });

  it("leaves out the notes that come back after a compaction", () => {
    const notes =
      `${noteBlock({ kind: "memory", entries: 1, body: enough })}\n\n` +
      `${noteBlock({ kind: "mcp_tools", servers: 1, tools: 9, body: enough })}\n\n` +
      `${noteBlock({ kind: "skills", count: 9, body: enough })}\n\n` +
      `${noteBlock({ kind: "environment", body: enough })}\n\n` +
      `${noteBlock({ kind: "user_instructions", body: enough })}\n\n` +
      `${noteBlock({ kind: "host_notes", host: "db", body: enough })}\n\n`;
    expect(worthCompacting([user("1", `${notes}hi`)], null, false)).toBe(false);
    expect(worthCompacting([user("1", `${notes}${enough}`)], null, false)).toBe(true);
  });

  it("counts the notes that a newer one replaced", () => {
    const instructions = (body: string) => `${noteBlock({ kind: "user_instructions", body })}\n\n`;
    const edited = user("2", `${instructions("Be brief.")}hi`);
    expect(worthCompacting([user("1", `${instructions(enough)}hi`), edited], null, false)).toBe(true);
    expect(worthCompacting([summary("1", `${instructions(enough)}Done.`), edited], "1", false)).toBe(true);
    expect(worthCompacting([edited, user("3", `${instructions(enough)}hi`)], null, false)).toBe(false);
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
