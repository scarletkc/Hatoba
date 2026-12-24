import { beforeEach, describe, expect, it, vi } from "vitest";
import type {
  AiConversationView,
  AiEntryView,
  AiProviderView,
  AiSendInput,
  AiSendStarted,
  AiTurnContext,
} from "@/ipc/types";

const ipc = vi.hoisted(() => ({
  send: vi.fn<(input: AiSendInput) => Promise<AiSendStarted>>(),
  title: vi.fn<(conversationId: string, context: AiTurnContext) => Promise<AiConversationView | null>>(),
}));
vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: {
    ai_send: ipc.send,
    ai_retry: () => Promise.resolve(),
    ai_conversation_generate_title: ipc.title,
    ai_stop: () => Promise.resolve(),
  },
}));
// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const { useApp } = await import("@/app/store");
const { DEFAULT_PREFS } = await import("@/app/defaultPrefs");
const { blankSlot, getSlot, HOME_SLOT, useAi } = await import("../store");
const { newConversation } = await import("./slots");
const { retryTurn, sendMessage } = await import("./turns");

const view: AiConversationView = {
  id: "c1",
  title: "the site is down, can you see why?",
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
const flush = () => new Promise((r) => setTimeout(r, 0));

beforeEach(() => {
  ipc.send.mockReset().mockImplementation(async (input) => ({
    conversation: view,
    user_entry: { role: "user", entry_id: "u1", created_at: 0, text: input.text },
  }));
  ipc.title.mockReset().mockResolvedValue({ ...view, title: "Site outage" });
  useApp.setState({ prefs: DEFAULT_PREFS });
  useAi.setState({
    slots: { [HOME_SLOT]: blankSlot("manual") },
    background: {},
    catalog: { providers: [provider], settings: null, loaded: true },
    history: null,
  });
  newConversation(HOME_SLOT);
});

describe("generated titles", () => {
  it("replace the title taken from the first message, without holding the message up", async () => {
    let written!: (view: AiConversationView) => void;
    ipc.title.mockReturnValue(new Promise((resolve) => (written = resolve)));
    expect(await sendMessage(HOME_SLOT, view.title)).toBe(true);
    expect(getSlot(HOME_SLOT).conversation?.title).toBe(view.title);

    written({ ...view, title: "Site outage" });
    await flush();
    expect(getSlot(HOME_SLOT).conversation?.title).toBe("Site outage");
    expect(ipc.title).toHaveBeenCalledExactlyOnceWith("c1", expect.objectContaining({ screen: null }));
  });

  it("are asked for with a conversation's first message only", async () => {
    useAi.setState({ slots: { [HOME_SLOT]: { ...blankSlot("manual"), conversationId: "c1", conversation: view } } });
    expect(await sendMessage(HOME_SLOT, "and now?")).toBe(true);
    expect(ipc.title).not.toHaveBeenCalled();
  });

  it("are asked for again when the first message is retried, and not for a later one", async () => {
    const user = (entry_id: string): AiEntryView => ({ role: "user", entry_id, created_at: 0, text: view.title });
    const open = (entries: AiEntryView[]) =>
      useAi.setState({
        slots: { [HOME_SLOT]: { ...blankSlot("manual"), conversationId: "c1", conversation: view, entries } },
      });
    open([user("u1"), user("u2")]);
    await retryTurn(HOME_SLOT);
    expect(ipc.title).not.toHaveBeenCalled();

    newConversation(HOME_SLOT);
    open([user("u1")]);
    await retryTurn(HOME_SLOT);
    await flush();
    expect(ipc.title).toHaveBeenCalledExactlyOnceWith("c1", expect.objectContaining({ screen: null }));
    expect(getSlot(HOME_SLOT).conversation?.title).toBe("Site outage");
  });

  it("are not asked for with the setting off", async () => {
    useApp.setState({ prefs: { ...DEFAULT_PREFS, ai_generate_titles: false } });
    expect(await sendMessage(HOME_SLOT, view.title)).toBe(true);
    expect(ipc.title).not.toHaveBeenCalled();
  });

  it("leave the first message as the title when they fail", async () => {
    ipc.title.mockRejectedValue({ kind: "ai", message: "no such model" });
    expect(await sendMessage(HOME_SLOT, view.title)).toBe(true);
    await flush();
    expect(getSlot(HOME_SLOT)).toMatchObject({ conversationId: "c1", conversation: { title: view.title } });
  });
});
