import { beforeEach, describe, expect, it, vi } from "vitest";
import type {
  AiConversationView,
  AiEntryView,
  AiProviderView,
  AiSendInput,
  AiSendStarted,
  AiTurnContext,
  AiTurnEndReason,
  AiTurnEvent,
} from "@/ipc/types";

const ipc = vi.hoisted(() => ({
  send: vi.fn<(input: AiSendInput, onEvent: (event: AiTurnEvent) => void) => Promise<AiSendStarted>>(),
  title: vi.fn<(conversationId: string, context: AiTurnContext) => Promise<AiConversationView | null>>(),
}));
vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: {
    ai_send: ipc.send,
    ai_retry: () => Promise.resolve(),
    ai_conversation_generate_title: ipc.title,
    ai_stop: () => Promise.resolve(),
    ai_conversation_get: () => Promise.reject(new Error("not read here")),
    notification_show: () => Promise.resolve(),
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

  const exchange = async (text: string, reason: AiTurnEndReason) => {
    expect(await sendMessage(HOME_SLOT, text)).toBe(true);
    await flush();
    ipc.send.mock.lastCall![1]({ kind: "turn_ended", reason });
    await flush();
  };

  it("that failed are asked for once more when the message, which goes again by itself, has its answer", async () => {
    ipc.title.mockRejectedValueOnce({ kind: "ai", message: "overloaded" });
    await exchange(view.title, "completed");
    expect(ipc.title).toHaveBeenCalledTimes(2);
    expect(ipc.title).toHaveBeenLastCalledWith("c1", expect.objectContaining({ screen: null }));
    expect(getSlot(HOME_SLOT).conversation?.title).toBe("Site outage");

    await exchange("and now?", "completed");
    expect(ipc.title).toHaveBeenCalledTimes(2);
  });

  it("that fail after the answer are asked for once more too", async () => {
    let fail!: (e: unknown) => void;
    ipc.title.mockReturnValueOnce(new Promise((_, reject) => (fail = reject)));
    await exchange(view.title, "completed");
    expect(ipc.title).toHaveBeenCalledOnce();

    fail({ kind: "ai", message: "overloaded" });
    await flush();
    expect(ipc.title).toHaveBeenCalledTimes(2);
    expect(getSlot(HOME_SLOT).conversation?.title).toBe("Site outage");
  });

  it("that failed again are left alone", async () => {
    ipc.title.mockRejectedValue({ kind: "ai", message: "no such model" });
    await exchange(view.title, "completed");
    await exchange("and now?", "completed");
    expect(ipc.title).toHaveBeenCalledTimes(2);
  });

  it.each(["error", "stopped"] as const)(
    "that failed wait for an answer when the turn ends with %s",
    async (reason) => {
      ipc.title.mockRejectedValueOnce({ kind: "ai", message: "overloaded" });
      await exchange(view.title, reason);
      expect(ipc.title).toHaveBeenCalledOnce();

      await exchange("and now?", "completed");
      expect(ipc.title).toHaveBeenCalledTimes(2);
    },
  );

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
