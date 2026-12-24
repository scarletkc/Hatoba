import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AiConversationDetail, AiConversationView, AiEntryView, AiProviderView, AiTurnContext } from "@/ipc/types";
import type { PasteAttachment } from "@/lib/ai/attachments";
import { newTurn } from "../turn";

const ipc = vi.hoisted(() => ({
  suggest: vi.fn<(conversationId: string, replyId: string, context: AiTurnContext) => Promise<string | null>>(),
  stop: vi.fn<(conversationId: string) => Promise<void>>(),
  get: vi.fn<(conversationId: string) => Promise<AiConversationDetail>>(),
}));
vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: { ai_suggest_message: ipc.suggest, ai_suggest_stop: ipc.stop, ai_conversation_get: ipc.get },
}));
// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const { useApp } = await import("@/app/store");
const { DEFAULT_PREFS } = await import("@/app/defaultPrefs");
const {
  dismissAllSuggestions,
  dismissSuggestion,
  shownSuggestion,
  suggestNext: suggestAfter,
} = await import("./suggestions");
const { blankSlot, getSlot, HOME_SLOT, patchSlot, useAi } = await import("../store");
const { reloadSlot } = await import("./slots");

const view: AiConversationView = {
  id: "c1",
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
const paste: PasteAttachment = { kind: "paste", text: "a long log", lines: 30 };
const reply = (entry_id: string, model_id = "m1"): AiEntryView => ({
  role: "assistant",
  entry_id,
  created_at: 0,
  provider_id: "p1",
  model_id,
  text: "Up 3 days.",
  reasoning: null,
  tool_calls: [],
  finish: "stop",
  usage: null,
  interrupted: false,
});
const entries: AiEntryView[] = [{ role: "user", entry_id: "e1", created_at: 0, text: "uptime?" }, reply("e2")];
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
    {
      id: "m2",
      name: "Model 2",
      context_window: null,
      max_output_tokens: null,
      efforts: null,
      adaptive_thinking: null,
    },
  ],
  chatgpt: null,
  updated_at: 0,
};

/** What the turn's requests went out with. */
const sent: AiTurnContext = {
  provider_id: "p1",
  model_id: "m1",
  effort: "low",
  host_id: null,
  target: null,
  local: null,
  tab: false,
  session_id: null,
  disabled_mcp_servers: [],
  permission_mode: "manual",
  screen: { text: "$ uptime", alternate: false },
};
const suggestNext = (slotId: string) => suggestAfter(slotId, sent);

async function suggested(text: string) {
  const request = pending();
  suggestNext(HOME_SLOT);
  request.resolve(text);
  await flush();
}

function pending() {
  let settle!: { resolve: (text: string | null) => void; reject: (e: unknown) => void };
  ipc.suggest.mockImplementationOnce(() => new Promise((resolve, reject) => (settle = { resolve, reject })));
  return {
    resolve: (text: string | null) => settle.resolve(text),
    reject: (e: unknown) => settle.reject(e),
  };
}

const flush = () => new Promise((r) => setTimeout(r, 0));
const shown = () => shownSuggestion(getSlot(HOME_SLOT));

beforeEach(() => {
  ipc.suggest.mockReset();
  ipc.stop.mockReset().mockResolvedValue(undefined);
  useApp.setState({ prefs: { ...DEFAULT_PREFS, ai_prompt_suggestions: true } });
  useAi.setState({
    slots: {
      [HOME_SLOT]: {
        ...blankSlot("manual"),
        conversationId: view.id,
        conversation: view,
        entries,
        model: { provider_id: "p1", model_id: "m1" },
      },
    },
    background: {},
    catalog: { providers: [provider], settings: null, loaded: true },
  });
});

describe("the suggested next message", () => {
  it("is asked for only on a device that turned it on, without the screen", async () => {
    useApp.setState({ prefs: DEFAULT_PREFS });
    suggestNext(HOME_SLOT);
    expect(ipc.suggest).not.toHaveBeenCalled();

    useApp.setState({ prefs: { ...DEFAULT_PREFS, ai_prompt_suggestions: true } });
    const request = pending();
    suggestNext(HOME_SLOT);
    expect(ipc.suggest).toHaveBeenCalledWith("c1", "e2", { ...sent, screen: null });
    expect(shown()).toBeNull();
    request.resolve("and the load?");
    await flush();
    expect(shown()).toBe("and the load?");
  });

  it("goes out with what the turn sent, whatever the composer picked since", () => {
    patchSlot(HOME_SLOT, { model: { provider_id: "p1", model_id: "m2" }, effort: "high" });
    pending();
    suggestNext(HOME_SLOT);
    expect(ipc.suggest).toHaveBeenCalledWith("c1", "e2", expect.objectContaining({ model_id: "m1", effort: "low" }));
  });

  it("follows only the reply it was asked after, not one a sync brings", async () => {
    await suggested("and the load?");
    const synced = [
      ...entries,
      { role: "user", entry_id: "e3", created_at: 0, text: "and disk?" } as const,
      reply("e4"),
    ];
    patchSlot(HOME_SLOT, { entries: synced });
    expect(shown()).toBeNull();

    const request = pending();
    suggestNext(HOME_SLOT);
    patchSlot(HOME_SLOT, {
      entries: [...synced, { role: "user", entry_id: "e5", created_at: 0, text: "ok" }, reply("e6")],
    });
    request.resolve("and the load?");
    await flush();
    expect(getSlot(HOME_SLOT).suggestion).toBeNull();

    patchSlot(HOME_SLOT, { entries: entries.slice(0, 1) });
    suggestNext(HOME_SLOT);
    expect(ipc.suggest).toHaveBeenCalledTimes(2);
  });

  it("goes with its request once a sync brings an entry after its reply, with no input box mounted", async () => {
    pending();
    suggestNext(HOME_SLOT);
    const synced = { role: "user", entry_id: "e3", created_at: 0, text: "and disk?" } as const;
    ipc.get.mockResolvedValueOnce({
      conversation: view,
      entries: [...entries, synced],
      file_changes: [],
      running: false,
    });
    await reloadSlot(HOME_SLOT);
    expect(getSlot(HOME_SLOT).suggestion).toBeNull();
    expect(ipc.stop).toHaveBeenCalledWith("c1");
  });

  it("shows only while the conversation is idle and the box empty", async () => {
    await suggested("and the load?");
    patchSlot(HOME_SLOT, { turn: newTurn() });
    expect(shown()).toBeNull();
    patchSlot(HOME_SLOT, { turn: null, compacting: true });
    expect(shown()).toBeNull();
    patchSlot(HOME_SLOT, { compacting: false });
    expect(shown()).toBe("and the load?");
    patchSlot(HOME_SLOT, { draft: "what about" });
    expect(shown()).toBeNull();
    patchSlot(HOME_SLOT, { draft: "", extras: [{ id: "x1", attachment: paste }] });
    expect(shown()).toBeNull();
    patchSlot(HOME_SLOT, { extras: [] });
    expect(shown()).toBe("and the load?");
  });

  it("is dropped when it arrives after the input area got text or an attachment", async () => {
    let request = pending();
    suggestNext(HOME_SLOT);
    patchSlot(HOME_SLOT, { draft: "what about" });
    request.resolve("and the load?");
    await flush();
    expect(getSlot(HOME_SLOT).suggestion).toBeNull();

    patchSlot(HOME_SLOT, { draft: "" });
    request = pending();
    suggestNext(HOME_SLOT);
    patchSlot(HOME_SLOT, { extras: [{ id: "x1", attachment: paste }] });
    request.resolve("and the load?");
    await flush();
    expect(getSlot(HOME_SLOT).suggestion).toBeNull();
    suggestNext(HOME_SLOT);
    expect(ipc.suggest).toHaveBeenCalledTimes(2);
  });

  it("goes away everywhere, shown or on its way, when the setting is turned off", async () => {
    await suggested("and the load?");
    useAi.setState((st) => ({
      slots: {
        ...st.slots,
        "tab-1": { ...st.slots[HOME_SLOT], suggestion: { id: 99, conversationId: "c2", reply: "e9", text: null } },
      },
    }));
    dismissAllSuggestions();
    expect(getSlot(HOME_SLOT).suggestion).toBeNull();
    expect(getSlot("tab-1").suggestion).toBeNull();
    expect(ipc.stop).toHaveBeenCalledExactlyOnceWith("c2");
  });

  it("stops its request when dismissed on its way", async () => {
    const request = pending();
    suggestNext(HOME_SLOT);
    dismissSuggestion(HOME_SLOT);
    expect(ipc.stop).toHaveBeenCalledWith("c1");
    request.reject({ code: "cancelled", detail: "the suggestion was stopped" });
    await flush();
    expect(getSlot(HOME_SLOT).suggestion).toBeNull();

    await suggested("and the load?");
    dismissSuggestion(HOME_SLOT);
    expect(ipc.stop).toHaveBeenCalledTimes(1);
  });

  it("is not asked for in a tab's background or with a message queued", () => {
    useAi.setState((st) => ({ background: { [HOME_SLOT]: "tab-1" }, slots: st.slots }));
    suggestNext(HOME_SLOT);
    useAi.setState({ background: {} });
    patchSlot(HOME_SLOT, { queued: { typed: "next", chips: [], extras: [], restore: () => [] } });
    suggestNext(HOME_SLOT);
    expect(ipc.suggest).not.toHaveBeenCalled();
  });
});
