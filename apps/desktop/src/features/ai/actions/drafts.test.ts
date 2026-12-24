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
  AiTurnContext,
  AiTurnEvent,
} from "@/ipc/types";
import { composeMessage, parseMessage, type FileAttachment, type PasteAttachment } from "@/lib/ai/attachments";

const ipc = vi.hoisted(() => ({
  get: vi.fn<(id: string) => Promise<AiConversationDetail>>(),
  send: vi.fn<(input: AiSendInput, onEvent: (event: AiTurnEvent) => void) => Promise<AiSendStarted>>(),
  edit: vi.fn<(id: string, entryId: string, text: string, context: AiTurnContext) => Promise<AiSendStarted>>(),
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
    ai_edit_resend: ipc.edit,
    ai_file_changes: () => Promise.resolve([]),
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
const { queueMessage } = await import("./queued");
const { askSideQuestion } = await import("./sideQuestions");
const { continueHomeConversation, detachSlot, newConversation, openConversation, reloadAll, resetForLock } =
  await import("./slots");
const { editAndResend, sendMessage, stopTurn } = await import("./turns");
const { blankSlot, getSlot, HOME_SLOT, patchSlot, useAi } = await import("../store");
const { useApp } = await import("@/app/store");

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
    newDrafts: {},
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

  it("does not put a late failed ai_send back into the tab after deleting the foreground conversation", async () => {
    let fail!: (e: unknown) => void;
    ipc.send.mockImplementationOnce(() => new Promise((_, reject) => (fail = reject)));
    const sending = sendMessage(TAB, "message for deleted A");

    await deleteConversation(convA.id);
    expect(getSlot(TAB)).toMatchObject({ conversationId: null, draft: "", extras: [] });

    fail({ code: "cancelled", detail: "deleted" });
    expect(await sending).toBe(false);
    expect(getSlot(TAB)).toMatchObject({ conversationId: null, draft: "", extras: [] });
  });

  it("does not clobber another conversation's draft, turn, or queued message when an old ai_send fails after lock", async () => {
    let failA!: (e: unknown) => void;
    ipc.send
      .mockImplementationOnce(() => new Promise((_, reject) => (failA = reject)))
      .mockImplementationOnce(() => new Promise(() => {}));
    const sendingA = sendMessage(TAB, "old message for A");

    resetForLock();
    await openConversation(TAB, convB.id);
    void sendMessage(TAB, "new turn on B");
    queueMessage(TAB, "queued on B");

    failA({ code: "cancelled", detail: "locked" });
    expect(await sendingA).toBe(false);
    expect(getSlot(TAB)).toMatchObject({
      conversationId: convB.id,
      draft: "",
      extras: [],
    });
    expect(getSlot(TAB).turn).not.toBeNull();
    expect(getSlot(TAB).queued?.typed).toBe("queued on B");

    // A's unsent message was still recovered into A's own draft.
    await openConversation(OTHER, convA.id);
    expect(getSlot(OTHER)).toMatchObject({ conversationId: convA.id, draft: "old message for A" });
  });

  it("recovers an unstored foreground conversation's message after lock whether staying or switching to B", async () => {
    // Staying on the new conversation after lock.
    newConversation(TAB);
    let fail1!: (e: unknown) => void;
    ipc.send.mockImplementationOnce(() => new Promise((_, reject) => (fail1 = reject)));
    const sending1 = sendMessage(TAB, "first unsaved after lock");
    resetForLock();
    fail1({ code: "cancelled", detail: "locked" });
    expect(await sending1).toBe(false);
    expect(getSlot(TAB)).toMatchObject({ conversationId: null, draft: "first unsaved after lock" });

    // Switching to B after lock does not pollute B and recovers into the tab's new-chat draft.
    patchSlot(TAB, { draft: "" });
    let fail2!: (e: unknown) => void;
    ipc.send.mockImplementationOnce(() => new Promise((_, reject) => (fail2 = reject)));
    const sending2 = sendMessage(TAB, "second unsaved after lock");
    resetForLock();
    await openConversation(TAB, convB.id);
    patchSlot(TAB, { draft: "draft B" });
    fail2({ code: "cancelled", detail: "locked" });
    expect(await sending2).toBe(false);
    expect(getSlot(TAB)).toMatchObject({ conversationId: convB.id, draft: "draft B" });
    newConversation(TAB);
    expect(getSlot(TAB)).toMatchObject({ conversationId: null, draft: "second unsaved after lock" });
  });

  it("recovers a stopped message even when the runner ended before ai_send rejected", async () => {
    let fail!: (e: unknown) => void;
    let emit!: (ev: AiTurnEvent) => void;
    ipc.send.mockImplementationOnce((_input, onEvent) => {
      emit = onEvent;
      return new Promise((_, reject) => (fail = reject));
    });
    const sending = sendMessage(TAB, "stopped early");
    emit({ kind: "turn_ended", reason: "stopped" });
    fail({ code: "cancelled", detail: "stopped" });
    expect(await sending).toBe(false);
    expect(getSlot(TAB)).toMatchObject({ conversationId: convA.id, draft: "stopped early" });
  });

  it("recovers the message when the user clicks Stop and the vault locks before ai_send rejects", async () => {
    let fail!: (e: unknown) => void;
    ipc.send.mockImplementationOnce(() => new Promise((_, reject) => (fail = reject)));
    const sending = sendMessage(TAB, "stop then lock");
    void stopTurn(TAB);
    resetForLock();
    fail({ code: "cancelled", detail: "locked" });
    expect(await sending).toBe(false);
    expect(getSlot(TAB)).toMatchObject({ conversationId: convA.id, draft: "stop then lock" });
  });

  it("restores a tab's saved new-conversation draft immediately when its open chat moves to another tab", async () => {
    newConversation(TAB);
    const newExtras = [{ id: "x10", attachment: paste("new chat clip") }];
    patchSlot(TAB, { draft: "my new chat draft", extras: newExtras });

    await openConversation(TAB, convA.id);
    // Moving convA to OTHER restores TAB's saved new-conversation draft right away instead of hiding it.
    await openConversation(OTHER, convA.id);
    expect(getSlot(TAB)).toMatchObject({
      conversationId: null,
      draft: "my new chat draft",
      extras: newExtras,
    });

    // Opening convB in TAB saves the restored draft again, and New conversation brings it back.
    await openConversation(TAB, convB.id);
    newConversation(TAB);
    expect(getSlot(TAB)).toMatchObject({
      conversationId: null,
      draft: "my new chat draft",
      extras: newExtras,
    });
  });

  it("preserves returned queued messages and in-flight side-question input when deletion fails", async () => {
    ipc.send.mockImplementationOnce(() => new Promise(() => {}));
    ipc.sideQuestion.mockImplementationOnce(() => new Promise(() => {}));
    void sendMessage(TAB, "running turn");
    queueMessage(TAB, "queued follow-up");
    patchSlot(TAB, { draft: "/btw quick check" });
    expect(askSideQuestion(TAB, "quick check", true, "/btw quick check")).toBe(true);
    expect(getSlot(TAB).draft).toBe("");

    ipc.remove.mockRejectedValueOnce(new Error("vault locked"));
    await deleteConversation(convA.id);

    await openConversation(TAB, convA.id);
    expect(getSlot(TAB).draft).toContain("queued follow-up");
    expect(getSlot(TAB).draft).toContain("/btw quick check");
  });

  it("keeps an unsaved new conversation's draft when opening another conversation", async () => {
    newConversation(TAB);
    const newExtras = [{ id: "x9", attachment: paste("log") }];
    patchSlot(TAB, { draft: "long question for a new chat", extras: newExtras });

    await openConversation(TAB, convB.id);
    expect(getSlot(TAB)).toMatchObject({ conversationId: convB.id, draft: "", extras: [] });

    newConversation(TAB);
    expect(getSlot(TAB)).toMatchObject({
      conversationId: null,
      draft: "long question for a new chat",
      extras: newExtras,
    });
  });

  it("gives back a first message that failed before storage after the tab opened another conversation", async () => {
    newConversation(TAB);
    let fail!: (e: unknown) => void;
    ipc.send.mockImplementationOnce(() => new Promise((_, reject) => (fail = reject)));
    const sending = sendMessage(TAB, "please check disk usage on web-1");

    await openConversation(TAB, convB.id);
    patchSlot(TAB, { draft: "draft B" });

    fail({ code: "internal", detail: "mcp failed" });
    expect(await sending).toBe(false);
    expect(getSlot(TAB)).toMatchObject({ conversationId: convB.id, draft: "draft B" });

    newConversation(TAB);
    expect(getSlot(TAB)).toMatchObject({
      conversationId: null,
      draft: "please check disk usage on web-1",
    });
  });

  it("restores the tab's saved new-conversation draft when deleting the open conversation", async () => {
    newConversation(TAB);
    const newExtras = [{ id: "x11", attachment: paste("unsent log") }];
    patchSlot(TAB, { draft: "draft X for new chat", extras: newExtras });

    await openConversation(TAB, convA.id);
    expect(getSlot(TAB)).toMatchObject({ conversationId: convA.id, draft: "", extras: [] });

    await deleteConversation(convA.id);
    expect(getSlot(TAB)).toMatchObject({
      conversationId: null,
      draft: "draft X for new chat",
      extras: newExtras,
    });
  });

  it("restores the tab's new-conversation draft while preserving A's own draft when deleting A fails", async () => {
    newConversation(TAB);
    patchSlot(TAB, { draft: "draft X for new chat" });

    await openConversation(TAB, convA.id);
    const aExtras = [{ id: "x12", attachment: paste("a context") }];
    patchSlot(TAB, { draft: "draft for A", extras: aExtras });

    ipc.remove.mockRejectedValueOnce(new Error("vault locked"));
    await deleteConversation(convA.id);

    expect(getSlot(TAB)).toMatchObject({
      conversationId: null,
      draft: "draft X for new chat",
      extras: [],
    });
    expect(useAi.getState().drafts[convA.id]).toEqual({ draft: "draft for A", extras: aExtras });

    await openConversation(TAB, convA.id);
    expect(getSlot(TAB)).toMatchObject({
      conversationId: convA.id,
      draft: "draft for A",
      extras: aExtras,
    });
    newConversation(TAB);
    expect(getSlot(TAB)).toMatchObject({
      conversationId: null,
      draft: "draft X for new chat",
      extras: [],
    });
  });
});

describe("an edited message", () => {
  it("keeps a tag the user typed at its start as text", async () => {
    useApp.setState({ phase: "unlocked" });
    const typed = "<environment>\nstaging\n</environment>\n\nWhy?";
    ipc.edit.mockImplementation(async (_id, _entryId, text) => ({
      conversation: convA,
      user_entry: entry("e2", text),
    }));
    expect(await editAndResend(TAB, "ea", composeMessage(typed, []))).toBe(true);
    const [stored] = getSlot(TAB).entries;
    expect(parseMessage(stored.role === "user" ? stored.text : "")).toEqual({ notes: [], attachments: [], typed });
  });
});
