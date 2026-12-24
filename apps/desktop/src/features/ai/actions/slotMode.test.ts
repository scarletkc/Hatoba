import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AiConversationView, AiEntryView, AiPermissionMode, AiProviderView, AiTurnContext } from "@/ipc/types";

const ipc = vi.hoisted(() => ({ sent: [] as AiTurnContext[], fail: false }));
const message: AiEntryView = { role: "user", entry_id: "u1", created_at: 0, text: "Why does nginx return 502?" };
const view = (id: string): AiConversationView => ({
  id,
  title: id,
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
const start = async (id: string, context: AiTurnContext) => {
  if (ipc.fail) throw new Error("refused");
  ipc.sent.push(context);
  return { conversation: view(id), user_entry: message };
};
vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: {
    ai_send: (input: { context: AiTurnContext }) => start("new", input.context),
    ai_edit_resend: (id: string, _entry: string, _text: string, context: AiTurnContext) => start(id, context),
    ai_retry: (id: string, context: AiTurnContext) => start(id, context),
    ai_conversation_get: async (id: string) => ({
      conversation: view(id),
      entries: [message],
      running: false,
      file_changes: [],
    }),
    ai_conversation_fork: async (id: string) => view(`${id}-fork`),
    ai_conversation_generate_title: async () => null,
    ai_conversations_list: async () => [],
    ai_file_changes: async () => [],
    ai_stop: async () => {},
  },
}));
// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const { DEFAULT_PREFS, useApp } = await import("@/app/store");
const { blankSlot, getSlot, HOME_SLOT, patchSlot, slotMode, useAi } = await import("../store");
const { turnContext } = await import("./context");
const { forkConversation } = await import("./conversations");
const { newConversation, openConversation, setSlotMode, stopSlot } = await import("./slots");
const { editAndResend, retryTurn, sendMessage } = await import("./turns");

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

const setDefault = (ai_permission_mode: AiPermissionMode) =>
  useApp.setState({ prefs: { ...DEFAULT_PREFS, ai_permission_mode } });

/** The one the panel shows, which has to be the one the next message goes out in. */
function mode(): AiPermissionMode {
  const shown = slotMode(getSlot(HOME_SLOT));
  expect(turnContext(HOME_SLOT)?.permission_mode).toBe(shown);
  return shown;
}

/** Leaves the conversation and opens it from History. */
async function reopen(id: string) {
  stopSlot(HOME_SLOT);
  patchSlot(HOME_SLOT, { turn: null });
  newConversation(HOME_SLOT);
  await openConversation(HOME_SLOT, id);
  expect(getSlot(HOME_SLOT).conversationId).toBe(id);
}

beforeEach(() => {
  ipc.sent = [];
  ipc.fail = false;
  useApp.setState({ phase: "unlocked" });
  setDefault("manual");
  useAi.setState({
    slots: {},
    modes: {},
    history: null,
    catalog: { providers: [provider], settings: null, loaded: true },
  });
});

const acts: [string, () => Promise<unknown>][] = [
  ["a message", () => sendMessage(HOME_SLOT, "Why?")],
  ["an edited message", () => editAndResend(HOME_SLOT, message.entry_id, "Why now?")],
  ["a retry", () => retryTurn(HOME_SLOT)],
];

describe("a conversation's permission mode", () => {
  it.each<[string, () => void]>([
    ["never touched", () => {}],
    ["with a draft", () => patchSlot(HOME_SLOT, { draft: "Why" })],
    ["from New Conversation", () => newConversation(HOME_SLOT)],
  ])("follows the default in an empty conversation, %s, until the user picks one", (_name, make) => {
    make();
    setDefault("bypass");
    expect(mode()).toBe("bypass");
    setSlotMode(HOME_SLOT, "bypass");
    setDefault("manual");
    expect(mode()).toBe("bypass");
  });

  it("is the conversation's own from its first message on, also after it is opened again", async () => {
    expect(await sendMessage(HOME_SLOT, "Why?")).toBe(true);
    expect(ipc.sent[0].permission_mode).toBe("manual");
    setDefault("bypass");
    expect(mode()).toBe("manual");
    await reopen("new");
    expect(mode()).toBe("manual");
  });

  it("still follows the default when the first message was not sent", async () => {
    ipc.fail = true;
    expect(await sendMessage(HOME_SLOT, "Why?")).toBe(false);
    setDefault("bypass");
    expect(mode()).toBe("bypass");
  });

  it.each(acts)("still follows the default in one from an earlier run when %s was not sent", async (_name, act) => {
    await openConversation(HOME_SLOT, "new");
    ipc.fail = true;
    await act();
    setDefault("bypass");
    expect(mode()).toBe("bypass");
    await reopen("new");
    expect(mode()).toBe("bypass");
  });

  it.each(acts)("follows the default in one from an earlier run until %s goes out", async (_name, act) => {
    await openConversation(HOME_SLOT, "new");
    setDefault("bypass");
    expect(mode()).toBe("bypass");
    await act();
    expect(ipc.sent[0].permission_mode).toBe("bypass");
    setDefault("manual");
    expect(mode()).toBe("bypass");
    await reopen("new");
    expect(mode()).toBe("bypass");
  });

  it("starts a fork in the default, whatever the original is in", async () => {
    useAi.setState({ slots: { [HOME_SLOT]: { ...blankSlot("bypass"), conversationId: "c1", entries: [message] } } });
    await forkConversation(HOME_SLOT, "c1", null);
    expect(getSlot(HOME_SLOT).conversationId).toBe("c1-fork");
    expect(mode()).toBe("manual");
  });
});
