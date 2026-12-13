import { beforeEach, describe, expect, it, vi } from "vitest";
import type {
  AiConversationDetail,
  AiConversationView,
  AiEntryView,
  AiProviderView,
  AiSendInput,
  AiSendStarted,
  AiSideAnswer,
  AiSideEvent,
  AiSideQuestionInput,
  AiTurnEvent,
} from "@/ipc/types";
import type { FileAttachment, PasteAttachment } from "@/lib/ai/attachments";

const ipc = vi.hoisted(() => ({
  get: vi.fn<(id: string) => Promise<AiConversationDetail>>(),
  send: vi.fn<(input: AiSendInput, onEvent: (event: AiTurnEvent) => void) => Promise<AiSendStarted>>(),
  stop: vi.fn<(conversationId: string) => Promise<void>>(),
  remove: vi.fn<(conversationId: string) => Promise<void>>(),
  sideQuestion: vi.fn<(input: AiSideQuestionInput, onEvent: (event: AiSideEvent) => void) => Promise<AiSideAnswer>>(),
  sideStop: vi.fn<(conversationId: string, questionId: number) => Promise<void>>(),
}));

vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: {
    ai_conversation_get: ipc.get,
    ai_send: ipc.send,
    ai_stop: ipc.stop,
    ai_conversation_delete: ipc.remove,
    ai_side_question: ipc.sideQuestion,
    ai_side_stop: ipc.sideStop,
    ai_allowances_list: () => Promise.resolve([]),
    prefs_save: () => Promise.resolve(),
  },
}));
// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const { askAiAboutConnection, noteSelection, selectionAttachment } = await import("./attach");
const { deleteConversation } = await import("./conversations");
const { askSideQuestion } = await import("./sideQuestions");
const { continueHomeConversation, detachSlot, newConversation, openConversation, reloadAll, resetForLock } =
  await import("./slots");
const { sendMessage } = await import("./turns");
const { blankSlot, getSlot, HOME_SLOT, patchSlot, useAi } = await import("../store");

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
const paste = (text: string): PasteAttachment => ({ kind: "paste", text, lines: 1 });
const file = (name: string, text: string): FileAttachment => ({ kind: "file", name, text, lines: 1 });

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
  vi.clearAllMocks();
  ipc.get.mockImplementation(async (id) => ({
    conversation: id === convA.id ? convA : convB,
    entries: [entry(`e-${id}`, `message in ${id}`)],
    file_changes: [],
    running: false,
  }));
  ipc.stop.mockResolvedValue();
  ipc.remove.mockResolvedValue();
  ipc.sideStop.mockResolvedValue();
  useAi.setState({
    slots: {
      [TAB]: {
        ...blankSlot("manual"),
        conversationId: convA.id,
        conversation: convA,
        entries: [entry("ea", "message in conv-a")],
      },
    },
    background: {},
    drafts: {},
    catalog: { providers: [provider], settings: null, loaded: true },
    selections: {},
    diagnostics: {},
    history: [convA, convB],
  });
});

describe("per-conversation drafts", () => {
  it("keeps each conversation's unsent text and attachments when switching A -> B -> A", async () => {
    const aExtras = [
      { id: "x1", attachment: paste("nginx log") },
      { id: "x2", attachment: file("nginx.conf", "server {}") },
    ];
    const bExtras = [{ id: "x3", attachment: paste("df output") }];
    patchSlot(TAB, { draft: "draft for A", extras: aExtras });

    await openConversation(TAB, convB.id);
    expect(getSlot(TAB)).toMatchObject({ conversationId: convB.id, draft: "", extras: [] });

    patchSlot(TAB, { draft: "draft for B", extras: bExtras });

    await openConversation(TAB, convA.id);
    expect(getSlot(TAB)).toMatchObject({ conversationId: convA.id, draft: "draft for A", extras: aExtras });

    await openConversation(TAB, convB.id);
    expect(getSlot(TAB)).toMatchObject({ conversationId: convB.id, draft: "draft for B", extras: bExtras });
  });

  it("starts New conversation with an empty box and restores the previous conversation's draft later", async () => {
    const aExtras = [{ id: "x1", attachment: paste("trace") }];
    patchSlot(TAB, { draft: "half written", extras: aExtras });

    newConversation(TAB);
    expect(getSlot(TAB)).toMatchObject({ conversationId: null, draft: "", extras: [] });

    await openConversation(TAB, convA.id);
    expect(getSlot(TAB)).toMatchObject({ conversationId: convA.id, draft: "half written", extras: aExtras });
  });

  it("keeps terminal selection and diagnostics chips with the tab when switching conversations", async () => {
    noteSelection(TAB, "502 Bad Gateway");
    askAiAboutConnection(TAB, "prod-api", "kind: timeout");
    patchSlot(TAB, { draft: "draft for A" });

    await openConversation(TAB, convB.id);
    expect(getSlot(TAB)).toMatchObject({ conversationId: convB.id, draft: "", extras: [] });
    expect(selectionAttachment(TAB)).toMatchObject({ text: "502 Bad Gateway" });
    expect(useAi.getState().diagnostics[TAB]).toMatchObject({ host: "prod-api" });

    newConversation(TAB);
    expect(getSlot(TAB)).toMatchObject({ conversationId: null, draft: "", extras: [] });
    expect(selectionAttachment(TAB)).toMatchObject({ text: "502 Bad Gateway" });
    expect(useAi.getState().diagnostics[TAB]).toMatchObject({ host: "prod-api" });
  });

  it("moves the conversation's draft with it on Continue Here, leaving the home tab empty", () => {
    const homeExtras = [{ id: "x1", attachment: paste("upstream log") }];
    useAi.setState({
      slots: {
        [HOME_SLOT]: {
          ...blankSlot("manual"),
          conversationId: convA.id,
          conversation: convA,
          entries: [entry("ea", "hi")],
          draft: "home draft",
          extras: homeExtras,
        },
        [TAB]: { ...blankSlot("manual"), draft: "tab unstored draft" },
      },
      selections: {},
      diagnostics: {},
    });
    noteSelection(TAB, "502 Bad Gateway");
    askAiAboutConnection(TAB, "prod-api", "kind: timeout");

    expect(continueHomeConversation(TAB)).toBe(true);
    expect(getSlot(TAB)).toMatchObject({ conversationId: convA.id, draft: "home draft", extras: homeExtras });
    expect(getSlot(HOME_SLOT)).toMatchObject({ conversationId: null, draft: "", extras: [] });
    expect(selectionAttachment(TAB)).toMatchObject({ text: "502 Bad Gateway" });
    expect(useAi.getState().diagnostics[TAB]).toMatchObject({ host: "prod-api" });
  });

  it("moves a conversation's draft with it when opened from another tab, and preserves the replaced tab's draft", async () => {
    useAi.setState({
      slots: {
        [TAB]: {
          ...blankSlot("manual"),
          conversationId: convA.id,
          conversation: convA,
          entries: [entry("ea", "a")],
          draft: "draft A",
        },
        [OTHER]: {
          ...blankSlot("manual"),
          conversationId: convB.id,
          conversation: convB,
          entries: [entry("eb", "b")],
          draft: "draft B",
        },
      },
    });

    await openConversation(TAB, convB.id);
    expect(getSlot(TAB)).toMatchObject({ conversationId: convB.id, draft: "draft B" });
    expect(getSlot(OTHER)).toMatchObject({ conversationId: null, draft: "" });

    await openConversation(OTHER, convA.id);
    expect(getSlot(OTHER)).toMatchObject({ conversationId: convA.id, draft: "draft A" });
  });

  it("keeps a conversation's draft when its tab closes and restores it in another tab", async () => {
    const aExtras = [{ id: "x1", attachment: paste("closed tab paste") }];
    patchSlot(TAB, { draft: "before closing", extras: aExtras });

    detachSlot(TAB);
    expect(useAi.getState().slots).not.toHaveProperty(TAB);

    await openConversation(OTHER, convA.id);
    expect(getSlot(OTHER)).toMatchObject({ conversationId: convA.id, draft: "before closing", extras: aExtras });
  });

  it("keeps drafts across vault lock and unlock for both open and offscreen conversations", async () => {
    patchSlot(TAB, { draft: "draft A" });
    await openConversation(TAB, convB.id);
    patchSlot(TAB, { draft: "draft B" });

    resetForLock();
    expect(getSlot(TAB).draft).toBe("draft B");

    reloadAll();
    await flush();
    expect(getSlot(TAB)).toMatchObject({ conversationId: convB.id, draft: "draft B" });

    await openConversation(TAB, convA.id);
    expect(getSlot(TAB)).toMatchObject({ conversationId: convA.id, draft: "draft A" });
  });

  it("drops a conversation's draft when the conversation is deleted (open or offscreen)", async () => {
    patchSlot(TAB, { draft: "draft A", extras: [{ id: "x1", attachment: paste("log") }] });
    await openConversation(TAB, convB.id);
    patchSlot(TAB, { draft: "draft B", extras: [{ id: "x2", attachment: paste("log2") }] });

    // Delete currently shown B: tab becomes empty, no draft carried over.
    await deleteConversation(convB.id);
    expect(getSlot(TAB)).toMatchObject({ conversationId: null, draft: "", extras: [] });

    // Delete offscreen A: reopening A later has no draft.
    await deleteConversation(convA.id);
    await openConversation(TAB, convA.id);
    expect(getSlot(TAB)).toMatchObject({ conversationId: convA.id, draft: "", extras: [] });
  });

  it("keeps a conversation's draft when deletion fails (open or offscreen)", async () => {
    const aExtras = [{ id: "x1", attachment: paste("log") }];
    const bExtras = [{ id: "x2", attachment: paste("log2") }];
    patchSlot(TAB, { draft: "draft A", extras: aExtras });
    await openConversation(TAB, convB.id);
    patchSlot(TAB, { draft: "draft B", extras: bExtras });

    // Failed delete of offscreen A keeps A's draft.
    ipc.remove.mockRejectedValueOnce(new Error("vault locked"));
    await deleteConversation(convA.id);
    expect(useAi.getState().drafts[convA.id]).toEqual({ draft: "draft A", extras: aExtras });

    // Failed delete of currently open B preserves B's draft for reopening.
    ipc.remove.mockRejectedValueOnce(new Error("vault locked"));
    await deleteConversation(convB.id);
    await openConversation(TAB, convB.id);
    expect(getSlot(TAB)).toMatchObject({ conversationId: convB.id, draft: "draft B", extras: bExtras });

    await openConversation(TAB, convA.id);
    expect(getSlot(TAB)).toMatchObject({ conversationId: convA.id, draft: "draft A", extras: aExtras });
  });

  it("returns a stopped message to its own conversation's draft even after switching to another conversation", async () => {
    let fail!: (e: unknown) => void;
    ipc.send.mockImplementationOnce(() => new Promise((_, reject) => (fail = reject)));
    const sending = sendMessage(TAB, "unsaved message for A");

    await openConversation(TAB, convB.id);
    patchSlot(TAB, { draft: "typing in B" });

    fail({ code: "cancelled", detail: "stopped" });
    expect(await sending).toBe(false);
    expect(getSlot(TAB)).toMatchObject({ conversationId: convB.id, draft: "typing in B" });

    await openConversation(TAB, convA.id);
    expect(getSlot(TAB)).toMatchObject({ conversationId: convA.id, draft: "unsaved message for A" });
  });

  it("returns a failed side question's input to its own conversation's draft even when offscreen", async () => {
    let fail!: (e: unknown) => void;
    ipc.sideQuestion.mockImplementationOnce(() => new Promise((_, reject) => (fail = reject)));
    const aExtra = { id: "x1", attachment: paste("side paste") };
    patchSlot(TAB, { draft: "why did it fail?", extras: [aExtra] });
    expect(askSideQuestion(TAB, getSlot(TAB).draft)).toBe(true);
    expect(getSlot(TAB)).toMatchObject({ draft: "", extras: [] });

    // Lock clears side state without calling stopSideQuestion, then user switches to B before the RPC rejects.
    resetForLock();
    await openConversation(TAB, convB.id);
    patchSlot(TAB, { draft: "typing in B" });

    fail({ code: "ai", detail: "overloaded" });
    await flush();
    expect(getSlot(TAB)).toMatchObject({ conversationId: convB.id, draft: "typing in B", extras: [] });

    await openConversation(TAB, convA.id);
    expect(getSlot(TAB)).toMatchObject({
      conversationId: convA.id,
      draft: "why did it fail?",
      extras: [{ id: "x1", attachment: paste("side paste") }],
    });
  });

  it("does not leak an unstored background conversation's failed first message into a stored conversation", async () => {
    useAi.setState({ slots: { [TAB]: blankSlot("manual") }, background: {} });
    let fail!: (e: unknown) => void;
    ipc.send.mockImplementationOnce(() => new Promise((_, reject) => (fail = reject)));
    const sending = sendMessage(TAB, "first question");

    await openConversation(TAB, convB.id);
    patchSlot(TAB, { draft: "draft B" });

    fail({ code: "cancelled", detail: "stopped" });
    expect(await sending).toBe(false);
    expect(getSlot(TAB)).toMatchObject({ conversationId: convB.id, draft: "draft B" });
  });
});
