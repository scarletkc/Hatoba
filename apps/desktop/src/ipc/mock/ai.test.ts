import { afterEach, describe, expect, it, vi } from "vitest";
import { parseMessage } from "@/lib/ai/attachments";
import type { AiProviderView, AiSettingsView, AiTurnContext, AiTurnEvent } from "../types";
import { createAiMock } from "./ai";
import type { AiMockDeps } from "./aiShared";

const PROVIDER = {
  id: "p",
  name: "Mock",
  models: [{ id: "m", name: "Mock model", context_window: 200_000 }],
} as unknown as AiProviderView;

const CONTEXT: AiTurnContext = {
  provider_id: "p",
  model_id: "m",
  effort: null,
  host_id: "h-prod-api",
  target: null,
  local: null,
  tab: true,
  session_id: "s1",
  disabled_mcp_servers: [],
  permission_mode: "manual",
  screen: null,
};

async function toolsFor(lang: string, text: string): Promise<string[]> {
  history.replaceState(null, "", `/?lang=${lang}`);
  const mock = createAiMock({
    providers: async () => [PROVIDER],
    settings: async () => ({}) as AiSettingsView,
  });
  const tools: string[] = [];
  await new Promise<void>((resolve) => {
    const onEvent = (event: AiTurnEvent) => {
      if (event.kind === "tool_call") tools.push(event.name);
      if (event.kind === "done" || event.kind === "turn_ended") resolve();
    };
    void mock.ai_send({ conversation_id: null, text, context: CONTEXT }, onEvent);
  });
  return tools;
}

afterEach(() => history.replaceState(null, "", "/"));

describe.each([
  [
    "zh-CN",
    [
      "磁盘还剩多少空间？",
      "屏幕上显示了什么？",
      "在 shell 里输入一条命令。",
      "搜索 nginx upstream 的报错。",
      "编辑 nginx 配置。",
    ],
  ],
  [
    "zh-TW",
    [
      "磁碟還剩多少空間？",
      "螢幕上顯示了什麼？",
      "在 shell 裡輸入一條命令。",
      "搜尋 nginx upstream 的錯誤。",
      "編輯 nginx 設定。",
    ],
  ],
])("the demo's suggestions in %s", (lang, [disk, screen, type, search, edit]) => {
  it.each([
    [disk, ["run_command"]],
    [screen, ["read_terminal"]],
    [type, ["send_input"]],
    [search, ["web_search"]],
    [edit, ["read_file", "edit_file"]],
  ])("%s calls its tools", async (text, tools) => {
    expect(await toolsFor(lang, text)).toEqual(tools);
  });
});

describe("the lists of MCP tools and skills", () => {
  const listsOf = (text: string) =>
    parseMessage(text)
      .notes.filter((n) => n.kind === "mcp_tools" || n.kind === "skills")
      .map((n) => n.body);

  function mockWithTools() {
    let state = "stopped";
    const status = async () => ({ state, tools: state === "running" ? [{ name: "mcp__files__echo" }] : [] });
    const mcp = {
      servers: async () => [{ id: "files", name: "files", enabled: true }],
      status,
      start: async () => {
        state = "running";
        return status();
      },
      toolInfo: async () => null,
    } as unknown as AiMockDeps["mcp"];
    return createAiMock({
      providers: async () => [PROVIDER],
      settings: async () => ({}) as AiSettingsView,
      skills: async () => [{ name: "nginx", description: "Debug nginx" }],
      mcp,
    });
  }

  it("has the tools of a server that the first message starts", async () => {
    const mock = mockWithTools();
    const { user_entry } = await mock.ai_send({ conversation_id: null, text: "hello", context: CONTEXT }, () => {});
    expect(listsOf(user_entry.role === "user" ? user_entry.text : "")).toEqual([
      expect.stringContaining("- files (1 tool): mcp__files__echo"),
      expect.stringContaining("- nginx: Debug nginx"),
    ]);
  });

  it("starts a summary with them, and the message after it has none", async () => {
    vi.useFakeTimers();
    try {
      const mock = mockWithTools();
      const sent = mock.ai_send({ conversation_id: null, text: "hello", context: CONTEXT }, () => {});
      await vi.advanceTimersByTimeAsync(60_000);
      const id = (await sent).conversation.id;
      const compacted = mock.ai_compact(id, CONTEXT, null, () => {});
      await vi.advanceTimersByTimeAsync(60_000);
      const summary = await compacted;
      expect(listsOf(summary.role === "summary" ? summary.text : "")).toHaveLength(2);
      const next = mock.ai_send({ conversation_id: id, text: "again", context: CONTEXT }, () => {});
      await vi.advanceTimersByTimeAsync(60_000);
      const { user_entry } = await next;
      expect(user_entry.role === "user" && user_entry.text).toBe("again");
      const off = { ...CONTEXT, session_id: null };
      const last = mock.ai_send({ conversation_id: id, text: "still there?", context: off }, () => {});
      await vi.advanceTimersByTimeAsync(60_000);
      const stored = (await last).user_entry;
      const text = stored.role === "user" ? stored.text : "";
      expect(parseMessage(text).notes).toEqual([
        { kind: "terminal_change", to: "detached" },
        { kind: "environment", body: expect.stringContaining("is not connected now") },
      ]);
      expect(parseMessage(text).typed).toBe("still there?");
    } finally {
      vi.useRealTimers();
    }
  });
});

it("ends a compaction when a message is sent, as Rust does", async () => {
  vi.useFakeTimers();
  try {
    const mock = createAiMock({ providers: async () => [PROVIDER], settings: async () => ({}) as AiSettingsView });
    const send = async (id: string | null) => {
      const sent = mock.ai_send({ conversation_id: id, text: "hello", context: CONTEXT }, () => {});
      await vi.advanceTimersByTimeAsync(60_000);
      return (await sent).conversation.id;
    };
    const id = await send(null);
    const compacted = expect(mock.ai_compact(id, CONTEXT, null, () => {})).rejects.toMatchObject({ code: "cancelled" });
    await send(id);
    await compacted;
    const detail = mock.ai_conversation_get(id);
    await vi.advanceTimersByTimeAsync(300);
    expect((await detail).entries.some((e) => e.role === "summary")).toBe(false);
  } finally {
    vi.useRealTimers();
  }
});

it("keeps that a reply was stopped before any of it arrived, as Rust does", async () => {
  vi.useFakeTimers();
  // Long enough for a call's delays, and too short for the first word of a reply.
  const settle = async <T>(call: Promise<T>) => {
    await vi.advanceTimersByTimeAsync(300);
    return call;
  };
  try {
    const mock = createAiMock({ providers: async () => [PROVIDER], settings: async () => ({}) as AiSettingsView });
    const send = (id: string | null, text: string) =>
      settle(mock.ai_send({ conversation_id: id, text, context: CONTEXT }, () => {}));
    const { id } = (await send(null, "hello")).conversation;
    await settle(mock.ai_stop(id));
    const { entries } = await settle(mock.ai_conversation_get(id));
    expect(entries.at(-1)).toMatchObject({ role: "assistant", text: "", tool_calls: [], interrupted: true });
    const { user_entry } = await send(id, "again");
    expect(parseMessage(user_entry.role === "user" ? user_entry.text : "").notes).toContainEqual({
      kind: "interrupted",
    });
  } finally {
    vi.useRealTimers();
  }
});
