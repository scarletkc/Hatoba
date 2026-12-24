import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AiConversationView, AiProviderView } from "@/ipc/types";

const ipc = vi.hoisted(() => ({ stop: vi.fn<(conversationId: string) => Promise<void>>() }));

vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: { ai_suggest_stop: ipc.stop, ai_allowances_list: () => Promise.resolve([]) },
}));
// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const { Composer } = await import("./Composer");
const { blankSlot, getSlot, patchSlot, useAi } = await import("../store");

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const TAB = "tab-1";
const conv: AiConversationView = {
  id: "conv-a",
  title: "uptime",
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
      context_window: null,
      max_output_tokens: null,
      efforts: null,
      adaptive_thinking: null,
    },
  ],
  chatgpt: null,
  updated_at: 0,
};

let box: HTMLTextAreaElement;
let unmount: (() => void) | null = null;
afterEach(() => {
  act(() => unmount?.());
  unmount = null;
});

beforeEach(() => {
  ipc.stop.mockReset().mockResolvedValue(undefined);
  useAi.setState({
    slots: {
      [TAB]: {
        ...blankSlot("manual"),
        conversationId: conv.id,
        conversation: conv,
        entries: [
          { role: "user", entry_id: "e1", created_at: 0, text: "uptime?" },
          {
            role: "assistant",
            entry_id: "e2",
            created_at: 0,
            provider_id: "p1",
            model_id: "m1",
            text: "Up 3 days.",
            reasoning: null,
            tool_calls: [],
            finish: "stop",
            usage: null,
            interrupted: false,
          },
        ],
        suggestion: { id: 1, conversationId: conv.id, reply: "e2", text: "and the load?" },
      },
    },
    background: {},
    catalog: { providers: [provider], settings: null, loaded: true },
  });
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  act(() => root.render(<Composer slotId={TAB} tools={false} />));
  unmount = () => {
    root.unmount();
    host.remove();
  };
  box = host.querySelector("textarea")!;
});

const press = (key: string, init: KeyboardEventInit = {}) =>
  act(() => {
    box.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...init }));
  });

describe("the suggested next message in the input box", () => {
  it("shows in place of the placeholder, and Tab puts it in the box", () => {
    expect(box.placeholder).toBe("and the load?");
    press("Tab", { shiftKey: true });
    expect(getSlot(TAB).draft).toBe("");
    press("Tab");
    expect(getSlot(TAB).draft).toBe("and the load?");
    expect(box.placeholder).not.toBe("and the load?");
  });

  it("puts it in the box with Right too", () => {
    press("ArrowRight");
    expect(getSlot(TAB).draft).toBe("and the load?");
  });

  it("shows again once the text is deleted, typed or put in with Tab", () => {
    act(() => patchSlot(TAB, { draft: "w" }));
    expect(box.placeholder).not.toBe("and the load?");
    act(() => patchSlot(TAB, { draft: "" }));
    expect(box.placeholder).toBe("and the load?");

    press("Tab");
    act(() => patchSlot(TAB, { draft: "" }));
    expect(box.placeholder).toBe("and the load?");
    expect(ipc.stop).not.toHaveBeenCalled();
  });

  it("stops a request on its way once the box has text", () => {
    act(() => patchSlot(TAB, { suggestion: { id: 2, conversationId: conv.id, reply: "e2", text: null } }));
    act(() => patchSlot(TAB, { draft: "w" }));
    expect(getSlot(TAB).suggestion).toBeNull();
    expect(ipc.stop).toHaveBeenCalledWith(conv.id);
  });

  it("goes once an entry comes after its reply, and stops a request on its way", () => {
    act(() => patchSlot(TAB, { suggestion: { id: 3, conversationId: conv.id, reply: "e2", text: null } }));
    const synced = { role: "user", entry_id: "e3", created_at: 0, text: "and disk?" } as const;
    act(() => patchSlot(TAB, (s) => ({ entries: [...s.entries, synced] })));
    expect(getSlot(TAB).suggestion).toBeNull();
    expect(ipc.stop).toHaveBeenCalledWith(conv.id);
  });

  it("hides while a long paste is attached, and Tab moves on", () => {
    act(() => patchSlot(TAB, { extras: [{ id: "x1", attachment: { kind: "paste", text: "a long log", lines: 30 } }] }));
    expect(box.placeholder).not.toBe("and the load?");
    press("Tab");
    expect(getSlot(TAB).draft).toBe("");
    act(() => patchSlot(TAB, { extras: [] }));
    expect(box.placeholder).toBe("and the load?");
  });
});
