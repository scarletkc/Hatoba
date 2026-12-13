import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AiConversationDetail, AiConversationView, AiEntryView, AiProviderView } from "@/ipc/types";

const ipc = vi.hoisted(() => ({
  compact: vi.fn<() => Promise<AiEntryView>>(),
  get: vi.fn<(id: string) => Promise<AiConversationDetail>>(),
}));

vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: {
    ai_compact: ipc.compact,
    ai_conversation_get: ipc.get,
    ai_allowances_list: () => Promise.resolve([]),
  },
}));
// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const { detachSlot, openConversation, resetForLock } = await import("../actions/slots");
const { Composer } = await import("./Composer");
const { blankSlot, getSlot, patchSlot, useAi } = await import("../store");

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const TAB = "tab-1";
const OTHER = "tab-2";
const conv = (id: string, title: string): AiConversationView => ({
  id,
  title,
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
});
const convA = conv("conv-a", "Conversation A");
const convB = conv("conv-b", "Conversation B");
const entry = (id: string, text: string): AiEntryView => ({ role: "user", entry_id: id, created_at: 0, text });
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

let unmount: (() => void) | null = null;
afterEach(() => {
  act(() => unmount?.());
  unmount = null;
});

beforeEach(() => {
  vi.clearAllMocks();
  ipc.get.mockImplementation(async (id) => ({
    conversation: id === convA.id ? convA : convB,
    entries: [entry(`e-${id}`, "hello")],
    file_changes: [],
    running: false,
  }));
  useAi.setState({
    slots: {
      [TAB]: {
        ...blankSlot("manual"),
        conversationId: convA.id,
        conversation: convA,
        entries: [entry("ea", "hello")],
      },
    },
    background: {},
    drafts: {},
    newDrafts: {},
    catalog: { providers: [provider], settings: null, loaded: true },
    history: [convA, convB],
  });
});

const EMPTY = blankSlot("manual");

function Harness() {
  const s = useAi((st) => st.slots[TAB] ?? EMPTY);
  return <Composer slotId={TAB} slot={s} model={{ provider_id: "p1", model_id: "m1" }} tools={false} />;
}

function submitCompact(raw: string) {
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  act(() => {
    patchSlot(TAB, { draft: raw });
    root.render(<Harness />);
  });
  unmount = () => {
    root.unmount();
    host.remove();
  };
  const box = host.querySelector("textarea")!;
  act(() => {
    box.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
  });
}

describe("/compact draft restoration", () => {
  it("restores /compact input to the conversation's saved draft when its tab closes before compaction fails", async () => {
    let fail!: (e: unknown) => void;
    ipc.compact.mockImplementationOnce(() => new Promise((_, reject) => (fail = reject)));
    submitCompact("/compact keep error logs");
    expect(getSlot(TAB).draft).toBe("");

    detachSlot(TAB);
    fail({ code: "ai", detail: "overloaded" });
    await act(async () => {
      await new Promise((r) => setTimeout(r, 0));
    });

    await openConversation(OTHER, convA.id);
    expect(getSlot(OTHER)).toMatchObject({ conversationId: convA.id, draft: "/compact keep error logs" });
  });

  it("restores /compact input to the conversation's saved draft when locked and switched to another conversation", async () => {
    let fail!: (e: unknown) => void;
    ipc.compact.mockImplementationOnce(() => new Promise((_, reject) => (fail = reject)));
    submitCompact("/compact keep config");

    resetForLock();
    await openConversation(TAB, convB.id);
    patchSlot(TAB, { draft: "draft B" });

    fail({ code: "cancelled", detail: "locked" });
    await act(async () => {
      await new Promise((r) => setTimeout(r, 0));
    });

    expect(getSlot(TAB)).toMatchObject({ conversationId: convB.id, draft: "draft B" });
    await openConversation(TAB, convA.id);
    expect(getSlot(TAB)).toMatchObject({ conversationId: convA.id, draft: "/compact keep config" });
  });
});
