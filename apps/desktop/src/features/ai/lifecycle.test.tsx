import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AiConversationDetail, AiSettingsView, McpServerStatus, McpServerView } from "@/ipc/types";

// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const ipc = vi.hoisted(() => ({
  handlers: new Map<string, (payload: never) => void>(),
  calls: [] as string[],
  listed: Promise.resolve(),
}));

const mcpServer: McpServerView = {
  id: "srv-1",
  name: "github",
  transport: { kind: "stdio", command: "npx", args: [], env_keys: [] },
  always_ask: false,
  enabled: true,
  always_allow: false,
  always_allow_tools: [],
  updated_at: 0,
};

const mcpStatus: McpServerStatus = {
  server_id: "srv-1",
  state: "running",
  error: null,
  stderr: [],
  tools: [],
  prompts: [],
  resources: [],
};

const aiSettings: AiSettingsView = {
  default_model: null,
  default_effort: null,
  search_provider_id: null,
  native_search: true,
  builtin_skill_enabled: true,
  custom_instructions: "",
  send_terminal_screen: true,
  judge_model: null,
  quick_model: null,
  memory: true,
  text_size: 13,
  auto_compact_limit: null,
};

const conversationDetail: AiConversationDetail = {
  conversation: {
    id: "conv-1",
    title: "Test",
    host_id: null,
    quick_target: null,
    origin: null,
    local: null,
    pinned: false,
    context_start: null,
    effort: null,
    created_at: 0,
    updated_at: 0,
    last_activity: 0,
  },
  entries: [],
  running: false,
  file_changes: [],
};

vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: {
    listen: async (event: string, handler: (payload: never) => void) => {
      ipc.handlers.set(event, handler);
      return () => {
        if (ipc.handlers.get(event) === handler) ipc.handlers.delete(event);
      };
    },
    ai_providers_list: async () => {
      ipc.calls.push("ai_providers_list");
      return [];
    },
    ai_settings_get: async () => {
      ipc.calls.push("ai_settings_get");
      return aiSettings;
    },
    ai_conversations_list: async () => {
      ipc.calls.push("ai_conversations_list");
      await ipc.listed;
      return [conversationDetail.conversation];
    },
    ai_conversation_get: async () => {
      ipc.calls.push("ai_conversation_get");
      return conversationDetail;
    },
    ai_file_changes: async () => {
      ipc.calls.push("ai_file_changes");
      return [];
    },
    mcp_servers_list: async () => {
      ipc.calls.push("mcp_servers_list");
      return [mcpServer];
    },
    mcp_server_status: async () => {
      ipc.calls.push("mcp_server_status");
      return mcpStatus;
    },
  },
}));

const { useApp } = await import("@/app/store");
const { loadHistory } = await import("./actions/conversations");
const { useAiLifecycle } = await import("./lifecycle");
const { resetMcp, useMcp } = await import("./mcp");
const { blankSlot, useAi } = await import("./store");
const { newTurn } = await import("./turn");

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function Harness() {
  useAiLifecycle();
  return null;
}

function emit<T>(event: string, payload: T) {
  act(() => {
    ipc.handlers.get(event)?.(payload as never);
  });
}

const flush = () => act(() => new Promise((resolve) => setTimeout(resolve, 0)));

let root: Root | null = null;
let host: HTMLDivElement | null = null;

beforeEach(() => {
  ipc.handlers.clear();
  ipc.calls.length = 0;
  resetMcp();
  useAi.setState({ slots: {}, background: {}, history: null, historyFailed: false });
  useApp.setState({ phase: "unlocked" });
});

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = null;
  host = null;
});

async function mount() {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root!.render(<Harness />));
  await flush();
  ipc.calls.length = 0;
}

describe("a lock while the history is read", () => {
  it.each([
    ["event", () => emit("vault://locked", null)],
    ["phase", () => act(() => useApp.setState({ phase: "locked" }))],
  ])("keeps the titles out of the store (%s)", async (_name, lock) => {
    await mount();
    let answer = () => {};
    ipc.listed = new Promise((resolve) => (answer = resolve));
    const read = loadHistory();
    lock();
    answer();
    await read;
    expect(useAi.getState()).toMatchObject({ history: null, historyFailed: false });
  });
});

describe("useAiLifecycle vault://changed handling", () => {
  it("skips catalog and MCP reloads on ai-scope changes while still refreshing history and idle slots", async () => {
    await mount();
    expect(useMcp.getState().servers).toEqual([mcpServer]);

    useAi.setState({
      history: [],
      slots: {
        idle: { ...blankSlot("manual"), conversationId: "conv-1" },
        busy: {
          ...blankSlot("manual"),
          conversationId: "conv-2",
          turn: newTurn(),
        },
      },
    });

    emit("vault://changed", { scope: "ai" });
    await flush();

    expect(ipc.calls).not.toContain("ai_providers_list");
    expect(ipc.calls).not.toContain("ai_settings_get");
    expect(ipc.calls).not.toContain("mcp_servers_list");
    expect(ipc.calls).not.toContain("mcp_server_status");
    expect(ipc.calls).toContain("ai_conversations_list");
    expect(ipc.calls.filter((c) => c === "ai_conversation_get")).toHaveLength(1);
  });

  it("reloads catalog, MCP status, history, and idle slots on all-scope changes", async () => {
    await mount();
    expect(useMcp.getState().servers).toEqual([mcpServer]);

    useAi.setState({
      history: [],
      slots: {
        idle: { ...blankSlot("manual"), conversationId: "conv-1" },
      },
    });

    emit("vault://changed", { scope: "all" });
    await flush();

    expect(ipc.calls).toContain("ai_providers_list");
    expect(ipc.calls).toContain("ai_settings_get");
    expect(ipc.calls).toContain("mcp_servers_list");
    expect(ipc.calls).toContain("mcp_server_status");
    expect(ipc.calls).toContain("ai_conversations_list");
    expect(ipc.calls).toContain("ai_conversation_get");
  });

  it("does not load MCP on all-scope changes when MCP has not been loaded", async () => {
    await mount();
    resetMcp();
    expect(useMcp.getState().servers).toBeNull();

    emit("vault://changed", { scope: "all" });
    await flush();

    expect(ipc.calls).toContain("ai_providers_list");
    expect(ipc.calls).toContain("ai_settings_get");
    expect(ipc.calls).not.toContain("mcp_servers_list");
    expect(ipc.calls).not.toContain("mcp_server_status");
  });

  it("ignores vault://changed events while locked", async () => {
    await mount();
    act(() => useApp.setState({ phase: "locked" }));
    await flush();
    ipc.calls.length = 0;

    emit("vault://changed", { scope: "all" });
    emit("vault://changed", { scope: "ai" });
    await flush();

    expect(ipc.calls).toEqual([]);
  });
});
