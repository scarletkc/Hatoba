import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type {
  AiConversationDetail,
  AiConversationView,
  AiEntryView,
  AiProviderView,
  AiSendInput,
  AiSendStarted,
  AiTurnEndReason,
  AiTurnEvent,
} from "@/ipc/types";
import type { PasteAttachment } from "@/lib/ai/attachments";

const ipc = vi.hoisted(() => ({
  send: vi.fn<(input: AiSendInput, onEvent: (event: AiTurnEvent) => void) => Promise<AiSendStarted>>(),
  stop: vi.fn<(conversationId: string) => Promise<void>>(),
  get: vi.fn<(id: string) => Promise<AiConversationDetail>>(),
  compact: vi.fn<() => Promise<AiEntryView>>(),
  retry: vi.fn<(id: string, context: unknown, onEvent: (event: AiTurnEvent) => void) => Promise<void>>(),
  edit: vi.fn(),
}));
vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: {
    ai_send: ipc.send,
    ai_stop: ipc.stop,
    ai_conversation_get: ipc.get,
    ai_compact: ipc.compact,
    ai_retry: ipc.retry,
    ai_conversation_generate_title: () => Promise.resolve(null),
    ai_edit_resend: ipc.edit,
    ai_file_changes: () => Promise.resolve([]),
    notification_show: () => Promise.resolve(),
  },
}));
// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const { askAiAboutConnection, noteSelection, selectionAttachment, tabSelection } = await import("./actions/attach");
const { discardQueued, editQueued, queueMessage, removeQueuedAttachment } = await import("./actions/queued");
const { newConversation, reloadSlot, resetForLock } = await import("./actions/slots");
const { compactConversation, editAndResend, retryTurn, sendMessage, stopTurn } = await import("./actions/turns");
const { AiPanel } = await import("./AiPanel");
const { Composer } = await import("./composer/Composer");
const { joinMessages, messageBack, sendsQueued, takenBeside } = await import("./queue");
const { assistantUnfinished, blankSlot, getSlot, HOME_SLOT, patchSlot, tabActivity, useAi } = await import("./store");
const { newTurn } = await import("./turn");
type Slot = import("./store").Slot;
type QueuedMessage = import("./store").QueuedMessage;

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const view: AiConversationView = {
  id: "c1",
  title: "nginx 502",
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
const entries: AiEntryView[] = [{ role: "user", entry_id: "e1", created_at: 0, text: "Why does nginx return 502?" }];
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
const paste = (text: string): PasteAttachment => ({ kind: "paste", text, lines: 1 });
const TAB = "tab-1";

function slot(patch: Partial<Slot> = {}): Slot {
  return { ...blankSlot("manual"), conversationId: view.id, conversation: view, entries, ...patch };
}

function turns() {
  const sent: { text: string; emit: (event: AiTurnEvent) => void }[] = [];
  ipc.send.mockImplementation(async (input, onEvent) => {
    sent.push({ text: input.text, emit: onEvent });
    return {
      conversation: view,
      user_entry: { role: "user", entry_id: `u${sent.length}`, created_at: 0, text: input.text },
    };
  });
  return sent;
}

async function running(sent: ReturnType<typeof turns>, slotId = HOME_SLOT, text = "first") {
  await sendMessage(slotId, text);
  sent[sent.length - 1].emit({ kind: "request_started" });
}

const flush = () => new Promise((r) => setTimeout(r, 0));

beforeEach(() => {
  // Drops the runner of a turn that the test before left going.
  resetForLock();
  ipc.send.mockReset();
  ipc.stop.mockReset().mockResolvedValue(undefined);
  ipc.compact.mockReset();
  ipc.retry.mockReset().mockResolvedValue(undefined);
  ipc.edit.mockReset();
  ipc.get.mockReset().mockResolvedValue({ conversation: view, entries, running: false, file_changes: [] });
  useAi.setState({
    slots: { [HOME_SLOT]: slot(), [TAB]: slot({ conversationId: "c2", conversation: { ...view, id: "c2" } }) },
    catalog: { providers: [provider], settings: null, loaded: true },
    history: null,
    selections: {},
    diagnostics: {},
  });
});

describe("joining queued messages", () => {
  const message = (typed: string, extras: string[] = []): QueuedMessage => ({
    typed,
    chips: [],
    extras: extras.map((id) => ({ id, attachment: paste(id) })),
    restore: vi.fn(() => []),
  });

  it("makes one message in the order it was written", () => {
    const a = message("check the logs", ["x1"]);
    const b = message("and restart it", ["x2"]);
    const joined = joinMessages(a, b);
    expect(joined).toMatchObject({ typed: "check the logs\n\nand restart it", extras: [{ id: "x1" }, { id: "x2" }] });
    joined.restore([]);
    expect(a.restore).toHaveBeenCalledWith([]);
    expect(b.restore).toHaveBeenCalledWith([]);
  });

  it("goes back into the input area before what it holds", () => {
    const m = message("queued", ["x1"]);
    expect(messageBack({ draft: "", extras: [] }, m)).toMatchObject({ draft: "queued", extras: [{ id: "x1" }] });
    expect(messageBack({ draft: "typed since", extras: m.extras.map((x) => ({ ...x, id: "x2" })) }, m)).toMatchObject({
      draft: "queued\n\ntyped since",
      extras: [{ id: "x1" }, { id: "x2" }],
    });
  });

  it("leaves the input area's chip of a kind the queued message has", () => {
    const selection = { kind: "selection" as const, host: "", lines: 1, text: "502", truncated: false };
    const diagnostics = { kind: "diagnostics" as const, host: "prod", text: "timeout" };
    const queued = { ...message("why?"), chips: [selection] };
    const input = [diagnostics, { ...selection, text: "504" }, paste("log")];
    expect(takenBeside(input, null)).toEqual(input);
    expect(takenBeside(input, queued)).toEqual([diagnostics, paste("log")]);
  });

  it("is sent after a turn that completed or that the user stopped", () => {
    expect(sendsQueued("completed", false)).toBe(true);
    expect(sendsQueued("stopped", true)).toBe(true);
    expect(sendsQueued("stopped", false)).toBe(false);
    for (const reason of ["error", "length", "refused", "empty"] as const)
      expect(sendsQueued(reason, true)).toBe(false);
  });
});

describe("the queued message", () => {
  it("is sent once, in order, when the turn ends", async () => {
    const sent = turns();
    await running(sent);
    patchSlot(HOME_SLOT, { extras: [{ id: "x1", attachment: paste("error.log") }] });
    expect(queueMessage(HOME_SLOT, " check the logs ")).toBe(true);
    expect(queueMessage(HOME_SLOT, "then restart it")).toBe(true);
    expect(getSlot(HOME_SLOT)).toMatchObject({
      draft: "",
      extras: [],
      queued: { typed: "check the logs\n\nthen restart it" },
    });
    expect(ipc.send).toHaveBeenCalledTimes(1);

    patchSlot(HOME_SLOT, { draft: "still typing" });
    sent[0].emit({ kind: "turn_ended", reason: "completed" });
    await flush();
    expect(sent.map((x) => x.text)).toEqual([
      "first",
      '<pasted_text lines="1">\nerror.log\n</pasted_text>\n\ncheck the logs\n\nthen restart it',
    ]);
    expect(getSlot(HOME_SLOT)).toMatchObject({ queued: null, draft: "still typing" });

    sent[1].emit({ kind: "request_started" });
    sent[1].emit({ kind: "turn_ended", reason: "completed" });
    await flush();
    expect(ipc.send).toHaveBeenCalledTimes(2);
  });

  it("is sent once Stop or Esc has stopped the turn", async () => {
    const sent = turns();
    await running(sent);
    queueMessage(HOME_SLOT, "do this instead");
    await stopTurn(HOME_SLOT);
    expect(ipc.stop).toHaveBeenCalledWith("c1");
    expect(ipc.send).toHaveBeenCalledTimes(1);

    sent[0].emit({ kind: "turn_ended", reason: "stopped" });
    await flush();
    await flush();
    expect(ipc.get).toHaveBeenCalledWith("c1");
    expect(sent[1]?.text).toBe("do this instead");
    expect(getSlot(HOME_SLOT).queued).toBeNull();
  });

  it("goes back into the input area, unsent, when the turn ends any other way", async () => {
    for (const reason of ["error", "length", "refused", "empty"] satisfies AiTurnEndReason[]) {
      useAi.setState({ slots: { [HOME_SLOT]: slot() } });
      ipc.send.mockReset();
      const sent = turns();
      await running(sent);
      patchSlot(HOME_SLOT, { extras: [{ id: "x1", attachment: paste("a") }] });
      queueMessage(HOME_SLOT, "then this");
      patchSlot(HOME_SLOT, { draft: "and this", extras: [{ id: "x2", attachment: paste("b") }] });

      sent[0].emit({ kind: "turn_ended", reason });
      await flush();
      expect(ipc.send).toHaveBeenCalledTimes(1);
      expect(getSlot(HOME_SLOT)).toMatchObject({
        queued: null,
        draft: "then this\n\nand this",
        extras: [{ id: "x1" }, { id: "x2" }],
      });
    }
  });

  it("goes back into the input area when the vault locks, with its chips", async () => {
    useAi.setState({
      slots: { [TAB]: slot({ conversationId: "c2", conversation: { ...view, id: "c2" } }) },
      selections: {},
      diagnostics: {},
    });
    const sent = turns();
    await running(sent, TAB);
    noteSelection(TAB, "502 Bad Gateway");
    queueMessage(TAB, "why?");
    expect(getSlot(TAB).queued?.chips).toMatchObject([{ kind: "selection", text: "502 Bad Gateway" }]);
    expect(tabSelection(TAB).hidden).not.toBeNull();

    resetForLock();
    await flush();
    expect(getSlot(TAB)).toMatchObject({ queued: null, draft: "why?" });
    expect(tabSelection(TAB).hidden).toBeNull();
    expect(ipc.send).toHaveBeenCalledTimes(1);
  });

  it("stays with its conversation when another one is shown, and goes with its chips when the turn ends", async () => {
    useAi.setState({
      slots: { [TAB]: slot({ conversationId: "c2", conversation: { ...view, id: "c2" } }) },
      background: {},
      selections: {},
      diagnostics: {},
    });
    const sent = turns();
    await running(sent, TAB);
    noteSelection(TAB, "502 Bad Gateway");
    queueMessage(TAB, "why?");

    newConversation(TAB);
    expect(getSlot(TAB)).toMatchObject({ conversationId: null, queued: null, draft: "" });
    expect(tabSelection(TAB).hidden).not.toBeNull();
    sent[0].emit({ kind: "turn_ended", reason: "completed" });
    await flush();
    expect(sent[1].text).toMatch(/^<terminal_selection [^]*502 Bad Gateway[^]*why\?$/);
    expect(getSlot(TAB).draft).toBe("");
  });

  it("leaves out, when it goes back, a chip removed from it", async () => {
    const sent = turns();
    await running(sent, TAB);
    noteSelection(TAB, "502 Bad Gateway");
    askAiAboutConnection(TAB, "prod-api", "kind: timeout");
    queueMessage(TAB, "why?");
    for (const chip of getSlot(TAB).queued?.chips ?? []) removeQueuedAttachment(TAB, chip);
    editQueued(TAB);
    expect(getSlot(TAB)).toMatchObject({ queued: null, draft: "why?" });
    expect(selectionAttachment(TAB)).toBeNull();
    expect(useAi.getState().diagnostics[TAB]).toBeUndefined();
  });

  it("keeps its chips when it goes back after the tab's selection or diagnostics changed", async () => {
    for (const change of [() => noteSelection(TAB, "second error"), () => noteSelection(TAB, "")]) {
      useAi.setState({
        slots: { [TAB]: slot({ conversationId: "c2", conversation: { ...view, id: "c2" } }) },
        selections: {},
        diagnostics: {},
      });
      ipc.send.mockReset();
      const sent = turns();
      await running(sent, TAB);
      noteSelection(TAB, "first error");
      askAiAboutConnection(TAB, "prod-api", "kind: timeout");
      queueMessage(TAB, "why?");
      change();
      askAiAboutConnection(TAB, "prod-api", "kind: refused");
      editQueued(TAB);

      expect(getSlot(TAB).extras.map((x) => x.attachment)).toMatchObject([
        { kind: "diagnostics", text: expect.stringContaining("timeout") },
        { kind: "selection", text: "first error" },
      ]);
      expect(useAi.getState().diagnostics[TAB]).toMatchObject({ text: expect.stringContaining("refused") });
      sent[0].emit({ kind: "turn_ended", reason: "completed" });
      await flush();
      await sendMessage(TAB, getSlot(TAB).draft);
      expect(sent[1].text).toMatch(
        /^<connection_diagnostics [^]*timeout[^]*<terminal_selection [^]*first error[^]*why\?$/,
      );
      expect(useAi.getState().diagnostics[TAB]).toMatchObject({ text: expect.stringContaining("refused") });
      expect(getSlot(TAB).extras).toEqual([]);
    }
    expect(selectionAttachment(TAB)).toBeNull();
    noteSelection(TAB, "third error");
    expect(selectionAttachment(TAB)).toMatchObject({ text: "third error" });
  });

  it("is sent once Stop has stopped a turn an earlier page started, and goes back when that turn ends on its own", async () => {
    const sent = turns();
    patchSlot(HOME_SLOT, { remoteRunning: true });
    queueMessage(HOME_SLOT, "after the remote turn");
    ipc.stop.mockImplementationOnce(() => reloadSlot(HOME_SLOT));
    await stopTurn(HOME_SLOT);
    expect(sent.map((x) => x.text)).toEqual(["after the remote turn"]);

    useAi.setState({ slots: { [HOME_SLOT]: slot({ remoteRunning: true }) } });
    queueMessage(HOME_SLOT, "after the remote turn");
    await reloadSlot(HOME_SLOT);
    expect(getSlot(HOME_SLOT)).toMatchObject({ remoteRunning: false, queued: null, draft: "after the remote turn" });
    expect(ipc.send).toHaveBeenCalledTimes(1);
  });

  it("takes at most one selection: a second one stays in the input area", async () => {
    const sent = turns();
    await running(sent, TAB);
    noteSelection(TAB, "first error");
    queueMessage(TAB, "what is this?");
    noteSelection(TAB, "second error");
    queueMessage(TAB, "and this?");
    expect(getSlot(TAB).queued?.chips).toMatchObject([{ kind: "selection", text: "first error" }]);
    expect(selectionAttachment(TAB)).toMatchObject({ text: "second error" });
  });

  it("goes back into the box with Edit, and × discards it", async () => {
    const sent = turns();
    await running(sent);
    queueMessage(HOME_SLOT, "check the logs");
    patchSlot(HOME_SLOT, { draft: "more" });
    editQueued(HOME_SLOT);
    expect(getSlot(HOME_SLOT)).toMatchObject({ queued: null, draft: "check the logs\n\nmore" });

    queueMessage(HOME_SLOT, getSlot(HOME_SLOT).draft);
    discardQueued(HOME_SLOT);
    sent[0].emit({ kind: "turn_ended", reason: "completed" });
    await flush();
    expect(getSlot(HOME_SLOT)).toMatchObject({ queued: null, draft: "" });
    expect(ipc.send).toHaveBeenCalledTimes(1);
  });

  it("waits for the turn while a message is still on its way", async () => {
    let started!: (s: AiSendStarted) => void;
    ipc.send.mockImplementationOnce(() => new Promise((resolve) => (started = resolve)));
    void sendMessage(HOME_SLOT, "first");
    // Ctrl+Enter cannot stop a turn that has not started: the message is queued.
    expect(await sendMessage(HOME_SLOT, "second")).toBe(true);
    expect(ipc.send).toHaveBeenCalledTimes(1);
    expect(getSlot(HOME_SLOT).queued?.typed).toBe("second");
    started({ conversation: view, user_entry: { role: "user", entry_id: "u1", created_at: 0, text: "first" } });
  });

  it("goes back after the message it waited for, when that one was stopped before it was stored", async () => {
    let refuse!: (e: unknown) => void;
    ipc.send.mockImplementationOnce(() => new Promise((_, reject) => (refuse = reject)));
    const first = sendMessage(HOME_SLOT, "first");
    queueMessage(HOME_SLOT, "second");
    patchSlot(HOME_SLOT, { draft: "third" });
    refuse({ code: "cancelled", detail: "the message was stopped" });
    expect(await first).toBe(false);
    expect(getSlot(HOME_SLOT)).toMatchObject({ turn: null, queued: null, draft: "first\n\nsecond\n\nthird" });
  });
});

describe("a message queued during a compaction", () => {
  const summary: AiEntryView = { role: "summary", entry_id: "s1", created_at: 1, text: "They asked about nginx." };

  function compacting(then?: (slotId: string) => void) {
    let settle!: { store: (e: AiEntryView) => void; fail: (e: unknown) => void };
    ipc.compact.mockImplementationOnce(
      () => new Promise((resolve, reject) => (settle = { store: resolve, fail: reject })),
    );
    const done = compactConversation(HOME_SLOT, null, then);
    queueMessage(HOME_SLOT, "check the logs");
    patchSlot(HOME_SLOT, { draft: "still typing" });
    return { ...settle, done };
  }

  it("is sent once the summary is stored", async () => {
    const sent = turns();
    const { store, done } = compacting();
    expect(sent).toHaveLength(0);
    const conversation = { ...view, context_start: "s1" };
    ipc.get.mockResolvedValue({ conversation, entries: [...entries, summary], running: false, file_changes: [] });
    store(summary);
    expect(await done).toBe(true);
    expect(sent.map((x) => x.text)).toEqual(["check the logs"]);
    expect(getSlot(HOME_SLOT)).toMatchObject({
      compacting: false,
      queued: null,
      draft: "still typing",
      conversation: { context_start: "s1" },
    });
  });

  it("is sent once Stop has stopped the compaction", async () => {
    const sent = turns();
    const { fail, done } = compacting();
    await stopTurn(HOME_SLOT);
    expect(ipc.stop).toHaveBeenCalledExactlyOnceWith("c1");
    fail({ code: "cancelled", detail: "compaction was stopped" });
    expect(await done).toBe(false);
    expect(sent.map((x) => x.text)).toEqual(["check the logs"]);
  });

  it("goes back into the input area when the compaction fails", async () => {
    const { fail, done } = compacting();
    fail({ code: "ai", detail: "overloaded" });
    expect(await done).toBe(false);
    expect(getSlot(HOME_SLOT)).toMatchObject({ queued: null, draft: "check the logs\n\nstill typing" });
    expect(ipc.send).not.toHaveBeenCalled();
  });

  it("goes after the reply that Compact and Retry asks for", async () => {
    const sent = turns();
    const { store, done } = compacting((slotId) => void retryTurn(slotId));
    store(summary);
    await done;
    expect(ipc.retry).toHaveBeenCalledOnce();
    expect(sent).toHaveLength(0);
    ipc.retry.mock.calls[0][2]({ kind: "turn_ended", reason: "completed" });
    await flush();
    expect(sent.map((x) => x.text)).toEqual(["check the logs"]);
  });
});

describe("Ctrl+Enter during a turn", () => {
  it("stops the turn and sends the queued message with the box at once", async () => {
    const sent = turns();
    await running(sent, HOME_SLOT, "run the build");
    sent[0].emit({
      kind: "entry",
      entry: {
        role: "assistant",
        entry_id: "a1",
        created_at: 0,
        provider_id: "p1",
        model_id: "m1",
        text: "",
        reasoning: null,
        tool_calls: [{ id: "call_1", name: "run_command", arguments: "{}" }],
        finish: "tool_calls",
        usage: null,
        interrupted: false,
      },
    });
    queueMessage(HOME_SLOT, "check the logs");
    patchSlot(HOME_SLOT, { draft: "now" });

    expect(await sendMessage(HOME_SLOT, "now")).toBe(true);
    expect(sent.map((x) => x.text)).toEqual(["run the build", "check the logs\n\nnow"]);
    expect(getSlot(HOME_SLOT)).toMatchObject({ queued: null, draft: "" });

    // What the stopped turn sends after that no longer reaches the slot. Rust's cancelled result for its
    // call arrives with the new turn, before the new message.
    sent[0].emit({ kind: "turn_ended", reason: "stopped" });
    await flush();
    expect(getSlot(HOME_SLOT).turn).not.toBeNull();
    const cancelled: AiEntryView = {
      role: "tool",
      entry_id: "c9",
      created_at: 0,
      tool_call_id: "call_1",
      status: "cancelled",
      content: "cancelled",
      auto: null,
    };
    sent[1].emit({ kind: "entry", entry: cancelled });
    const ids = getSlot(HOME_SLOT).entries.map((e) => e.entry_id);
    expect(ids.indexOf("c9")).toBeLessThan(ids.indexOf("u2"));
    expect(ipc.send).toHaveBeenCalledTimes(2);
  });
});

describe("the input area", () => {
  let unmount: (() => void) | null = null;
  afterEach(() => {
    act(() => unmount?.());
    unmount = null;
  });

  function render(ui = <Composer slotId={HOME_SLOT} tools={false} />): HTMLTextAreaElement {
    const host = document.createElement("div");
    document.body.appendChild(host);
    const root = createRoot(host);
    act(() => root.render(ui));
    unmount = () => {
      root.unmount();
      host.remove();
    };
    return host.querySelector("textarea")!;
  }

  const key = (box: HTMLTextAreaElement, init: KeyboardEventInit & { keyCode?: number }) =>
    act(() => {
      box.dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init }));
    });

  it("never queues or sends while an IME composes", () => {
    turns();
    patchSlot(HOME_SLOT, { turn: { ...newTurn(), phase: "streaming" }, draft: "日本語" });
    const box = render();
    for (const ime of [{ isComposing: true, keyCode: 13 }, { keyCode: 229 }]) {
      key(box, { key: "Enter", ...ime });
      key(box, { key: "Enter", ctrlKey: true, ...ime });
    }
    expect(getSlot(HOME_SLOT)).toMatchObject({ queued: null, draft: "日本語" });
    expect(ipc.send).not.toHaveBeenCalled();

    key(box, { key: "Enter", keyCode: 13 });
    expect(getSlot(HOME_SLOT)).toMatchObject({ queued: { typed: "日本語" }, draft: "" });
    key(box, { key: "ArrowUp", keyCode: 38 });
    expect(getSlot(HOME_SLOT)).toMatchObject({ queued: null, draft: "日本語" });
    expect(ipc.send).not.toHaveBeenCalled();
  });

  it.each<[string, Partial<Slot>]>([
    ["a turn", { turn: { ...newTurn(), phase: "streaming" } }],
    ["what an earlier page started", { remoteRunning: true }],
    ["a compaction", { compacting: true }],
  ])("waits for %s everywhere alike", async (_what, working) => {
    patchSlot(HOME_SLOT, { ...working, draft: "next" });
    const box = render(<AiPanel slotId={HOME_SLOT} animate={false} />);
    expect(document.querySelector('button[aria-label="Stop"]')).not.toBeNull();
    expect(document.querySelector('button[aria-label="Send"]')).toBeNull();
    expect(box.placeholder).toContain("Enter queues");
    expect(tabActivity(useAi.getState(), HOME_SLOT)).toBe("running");
    expect(assistantUnfinished()).toBe(true);

    key(box, { key: "Enter", keyCode: 13 });
    expect(getSlot(HOME_SLOT)).toMatchObject({ queued: { typed: "next" }, draft: "" });
    await retryTurn(HOME_SLOT);
    expect(await editAndResend(HOME_SLOT, "e1", "edited")).toBe(false);
    expect(await compactConversation(HOME_SLOT)).toBe(false);
    for (const start of [ipc.send, ipc.retry, ipc.edit, ipc.compact]) expect(start).not.toHaveBeenCalled();

    if (working.turn) return; // Its runner stops it, which this slot has none of.
    key(box, { key: "Escape", keyCode: 27 });
    expect(ipc.stop).toHaveBeenCalledExactlyOnceWith("c1");
    await act(flush);
  });

  it("sends with Enter and with Ctrl+Enter while no turn runs", async () => {
    const sent = turns();
    patchSlot(HOME_SLOT, { draft: "hello" });
    const box = render();
    key(box, { key: "Enter", keyCode: 13 });
    await act(flush);
    sent[0].emit({ kind: "turn_ended", reason: "completed" });
    await act(flush);
    act(() => patchSlot(HOME_SLOT, { draft: "again" }));
    key(box, { key: "Enter", ctrlKey: true, keyCode: 13 });
    await act(flush);
    expect(sent.map((x) => x.text)).toEqual(["hello", "again"]);
  });

  it("sends the queued message alone with the card's Send Now, leaving the box", async () => {
    const sent = turns();
    await running(sent);
    queueMessage(HOME_SLOT, "do this instead");
    patchSlot(HOME_SLOT, { draft: "still typing" });
    render();
    const now = document.querySelector<HTMLButtonElement>('button[aria-label="Send Now"]')!;
    await act(async () => now.click());
    expect(ipc.stop).toHaveBeenCalledWith("c1");

    sent[0].emit({ kind: "turn_ended", reason: "stopped" });
    await act(flush);
    await act(flush);
    expect(sent.map((x) => x.text)).toEqual(["first", "do this instead"]);
    expect(getSlot(HOME_SLOT)).toMatchObject({ queued: null, draft: "still typing" });
  });
});
