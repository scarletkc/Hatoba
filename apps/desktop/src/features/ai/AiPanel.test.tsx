import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AiConversationView, AiEntryView, AiProviderView, AiSettingsView } from "@/ipc/types";

// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const counts = vi.hoisted(() => ({
  followBottom: 0,
  copyButton: 0,
  revertHook: 0,
  highlight: 0,
}));

vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: {
    listen: async () => () => {},
    mcp_servers_list: async () => [],
    mcp_server_status: async () => null,
    ai_skill_commands: async () => [],
    ai_allowances_list: async () => [],
    prefs_save: async () => {},
  },
}));

vi.mock("./messages/followBottom", async (importActual) => {
  const actual = await importActual<typeof import("./messages/followBottom")>();
  return {
    ...actual,
    useFollowBottom: (...args: Parameters<typeof actual.useFollowBottom>) => {
      counts.followBottom++;
      return actual.useFollowBottom(...args);
    },
  };
});

vi.mock("./messages/MessageActions", async (importActual) => {
  const actual = await importActual<typeof import("./messages/MessageActions")>();
  return {
    ...actual,
    CopyButton: (props: Parameters<typeof actual.CopyButton>[0]) => {
      counts.copyButton++;
      return actual.CopyButton(props);
    },
  };
});

vi.mock("./calls/RevertChange", async (importActual) => {
  const actual = await importActual<typeof import("./calls/RevertChange")>();
  return {
    ...actual,
    useRevert: (...args: Parameters<typeof actual.useRevert>) => {
      counts.revertHook++;
      return actual.useRevert(...args);
    },
  };
});

vi.mock("./messages/highlight", async (importActual) => {
  const actual = await importActual<typeof import("./messages/highlight")>();
  return {
    ...actual,
    useHighlight: (...args: Parameters<typeof actual.useHighlight>) => {
      counts.highlight++;
      return actual.useHighlight(...args);
    },
  };
});

const { useApp } = await import("@/app/store");
const { AiPanel } = await import("./AiPanel");
const { resetMcp } = await import("./mcp");
const { blankSlot, HOME_SLOT, patchSlot, useAi } = await import("./store");
const { newTurn } = await import("./turn");

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const provider: AiProviderView = {
  id: "p1",
  name: "Mock",
  protocol: "chat_completions",
  base_url: "http://127.0.0.1/v1",
  has_api_key: false,
  auth_header: "x-api-key",
  models: [
    {
      id: "m1",
      name: "Model 1",
      context_window: 128_000,
      max_output_tokens: 4096,
      efforts: null,
      adaptive_thinking: null,
    },
  ],
  chatgpt: null,
  updated_at: 0,
};

const settings: AiSettingsView = {
  default_model: { provider_id: "p1", model_id: "m1" },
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

const conversation: AiConversationView = {
  id: "conv-1",
  title: "Server check",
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
};

function makeEntries(rounds: number): AiEntryView[] {
  const list: AiEntryView[] = [];
  for (let i = 0; i < rounds; i++) {
    const pad = String(i).padStart(3, "0");
    const callId = `call_${pad}`;
    list.push({
      role: "user",
      entry_id: `0100-${pad}-1`,
      created_at: i * 4000,
      text: `Check service ${i}`,
    });
    list.push({
      role: "assistant",
      entry_id: `0100-${pad}-2`,
      created_at: i * 4000 + 1000,
      provider_id: "p1",
      model_id: "m1",
      text: `Running check ${i}.`,
      reasoning: null,
      tool_calls: [
        {
          id: callId,
          name: "run_command",
          arguments: JSON.stringify({ command: `systemctl status nginx-${i}` }),
        },
      ],
      finish: "tool_calls",
      usage: {
        input_tokens: 1000 + i * 200,
        output_tokens: 100,
        estimated: false,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
      },
      interrupted: false,
    });
    list.push({
      role: "tool",
      entry_id: `0100-${pad}-3`,
      created_at: i * 4000 + 2000,
      tool_call_id: callId,
      status: "ok",
      content: `exit status: 0\nactive (running) ${i}`,
      auto: null,
    });
    list.push({
      role: "assistant",
      entry_id: `0100-${pad}-4`,
      created_at: i * 4000 + 3000,
      provider_id: "p1",
      model_id: "m1",
      text: `Service ${i} is healthy.\n\n\`\`\`sh\nsystemctl status nginx-${i}\n\`\`\``,
      reasoning: null,
      tool_calls: [],
      finish: "stop",
      usage: {
        input_tokens: 1200 + i * 200,
        output_tokens: 150,
        estimated: false,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
      },
      interrupted: false,
    });
  }
  return list;
}

const flush = () => act(() => new Promise((resolve) => setTimeout(resolve, 0)));

let root: Root | null = null;
let host: HTMLDivElement | null = null;

beforeEach(() => {
  resetMcp();
  useApp.setState({ phase: "unlocked" });
  useAi.setState({
    slots: {
      [HOME_SLOT]: {
        ...blankSlot("manual"),
        conversationId: conversation.id,
        conversation,
        entries: makeEntries(10),
      },
    },
    background: {},
    catalog: { providers: [provider], settings, loaded: true },
    history: null,
    forking: [],
    selections: {},
    diagnostics: {},
  });
});

afterEach(() => {
  vi.restoreAllMocks();
  act(() => root?.unmount());
  host?.remove();
  root = null;
  host = null;
});

async function mount() {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root!.render(<AiPanel slotId={HOME_SLOT} animate={false} />));
  await flush();
  return host;
}

function resetCounts() {
  counts.followBottom = 0;
  counts.copyButton = 0;
  counts.revertHook = 0;
  counts.highlight = 0;
}

describe("AiPanel composer isolation and message memoization", () => {
  it("does not re-render MessageList, messages, ToolBlocks, or re-parse tool args while typing", async () => {
    const el = await mount();
    const textarea = el.querySelector<HTMLTextAreaElement>("textarea")!;
    expect(textarea).not.toBeNull();

    const jsonSpy = vi.spyOn(JSON, "parse");
    let nfCalls = 0;
    const OrigNF = Intl.NumberFormat;
    vi.spyOn(Intl, "NumberFormat").mockImplementation(function (
      this: Intl.NumberFormat,
      ...args: ConstructorParameters<typeof Intl.NumberFormat>
    ) {
      nfCalls++;
      return new OrigNF(...args);
    } as unknown as typeof Intl.NumberFormat);

    resetCounts();

    for (const draft of ["h", "he", "hel", "hell", "hello"]) {
      act(() => patchSlot(HOME_SLOT, { draft }));
    }

    expect(textarea.value).toBe("hello");
    expect(counts.followBottom).toBe(0);
    expect(counts.copyButton).toBe(0);
    expect(counts.revertHook).toBe(0);
    expect(counts.highlight).toBe(0);
    expect(jsonSpy).not.toHaveBeenCalled();
    expect(nfCalls).toBe(0);
  });

  it("does not re-render MessageList while dragging the panel resize handle", async () => {
    const el = await mount();
    const separator = el.querySelector<HTMLDivElement>("[role=separator]")!;
    separator.setPointerCapture = () => {};
    resetCounts();

    act(() => {
      separator.dispatchEvent(new MouseEvent("pointerdown", { button: 0, clientX: 600, bubbles: true }));
    });
    act(() => {
      separator.dispatchEvent(new MouseEvent("pointermove", { clientX: 520, bubbles: true }));
      separator.dispatchEvent(new MouseEvent("pointermove", { clientX: 480, bubbles: true }));
      separator.dispatchEvent(new MouseEvent("pointerup", { clientX: 480, bubbles: true }));
    });

    expect(counts.followBottom).toBe(0);
    expect(counts.copyButton).toBe(0);
    expect(counts.revertHook).toBe(0);
  });

  it("skips historical messages, tool blocks, and unchanged code blocks while streaming", async () => {
    await mount();
    const jsonSpy = vi.spyOn(JSON, "parse");

    act(() => {
      patchSlot(HOME_SLOT, {
        turn: {
          ...newTurn(),
          phase: "streaming",
          live: {
            text: "Start\n\n```sh\necho ok\n```\n\n",
            reasoning: "",
            bytes: 0,
            thinking: false,
            toolCalls: [],
            usage: null,
          },
        },
      });
    });

    resetCounts();
    jsonSpy.mockClear();

    for (let i = 1; i <= 5; i++) {
      act(() => {
        patchSlot(HOME_SLOT, (cur) => ({
          turn: cur.turn
            ? {
                ...cur.turn,
                live: {
                  text: `Start\n\n\`\`\`sh\necho ok\n\`\`\`\n\nchunk ${i}`,
                  reasoning: "",
                  bytes: 0,
                  thinking: false,
                  toolCalls: [],
                  usage: null,
                },
              }
            : null,
        }));
      });
    }

    expect(counts.followBottom).toBe(5);
    expect(counts.copyButton).toBe(0);
    expect(counts.revertHook).toBe(0);
    // Closed code block in the live reply kept the same language and text, so CodeBlock bailed out.
    expect(counts.highlight).toBe(0);
    expect(jsonSpy).not.toHaveBeenCalled();
  });

  it("memoizes parsed tool call arguments across re-renders of ToolBlock", async () => {
    const el = await mount();
    const toolButton = el.querySelector<HTMLButtonElement>("button[aria-expanded]")!;
    const jsonSpy = vi.spyOn(JSON, "parse");

    // Expanding once parses once for prettyArgs (not again for summary/label).
    act(() => toolButton.click());
    expect(jsonSpy).toHaveBeenCalledTimes(1);

    // Flipping busy on the slot re-renders ToolBlock without re-parsing its arguments.
    jsonSpy.mockClear();
    act(() => patchSlot(HOME_SLOT, { compacting: true }));
    act(() => patchSlot(HOME_SLOT, { compacting: false }));
    expect(jsonSpy).not.toHaveBeenCalled();
  });
});
