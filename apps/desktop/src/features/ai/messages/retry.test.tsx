import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AiConversationView, AiErrorCause, AiProviderView, AiRetry, AiTurnEvent } from "@/ipc/types";
import type { Slot } from "../store";

const ipc = vi.hoisted(() => ({
  compact: vi.fn(),
  get: vi.fn(),
  stop: vi.fn(() => Promise.resolve()),
  retry: vi.fn(() => Promise.resolve()),
}));
vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: {
    ai_compact: ipc.compact,
    ai_conversation_get: ipc.get,
    ai_stop: ipc.stop,
    ai_retry: ipc.retry,
    ai_conversation_generate_title: () => Promise.resolve(null),
    ai_allowances_list: () => Promise.resolve([]),
  },
}));
// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const { useApp } = await import("@/app/store");
const { Composer } = await import("../composer/Composer");
const { reloadSlot } = await import("../actions/slots");
const { compactConversation } = await import("../actions/turns");
const { newSideQuestion, reduceSideEvent } = await import("../side");
const { blankSlot, getSlot, useAi } = await import("../store");
const { newTurn, reduceTurnEvent } = await import("../turn");
const { MessageList } = await import("./Messages");

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const provider: AiProviderView = {
  id: "p1",
  name: "Mock",
  protocol: "chat_completions",
  base_url: "http://127.0.0.1/v1",
  has_api_key: false,
  auth_header: "x-api-key",
  models: [
    { id: "m1", name: "M", context_window: null, max_output_tokens: null, efforts: null, adaptive_thinking: null },
  ],
  chatgpt: null,
  updated_at: 0,
};
const overloaded: AiRetry = {
  cause: "provider",
  status: 529,
  message: "Overloaded, try later",
  wait_ms: 11_000,
  attempt: 2,
  attempts: 10,
};
const asked = { role: "user" as const, entry_id: "u1", created_at: 0, text: "check the disk" };
const summary = { role: "summary" as const, entry_id: "s1", created_at: 1, text: "They checked the disk." };
const conversation: AiConversationView = {
  id: "c1",
  title: "Disk",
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
const compactedDetail = {
  conversation: { ...conversation, context_start: "s1" },
  entries: [asked, summary],
  running: false,
  file_changes: [],
};
const catalog = useAi.getState().catalog;

let unmount: (() => void) | null = null;
beforeEach(() => {
  vi.useFakeTimers();
  vi.clearAllMocks();
  ipc.get.mockResolvedValue(compactedDetail);
});
afterEach(() => {
  act(() => unmount?.());
  unmount = null;
  vi.useRealTimers();
  useAi.setState({ slots: {}, catalog, modelMenu: null });
  useApp.setState({ settingsOpen: false, settingsTab: null, settingsSection: null });
});

function mount(patch: Partial<Slot>): HTMLDivElement {
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  useAi.setState({
    slots: {
      home: {
        ...blankSlot(),
        conversationId: "c1",
        conversation,
        entries: [asked],
        model: { provider_id: "p1", model_id: "m1" },
        ...patch,
      },
    },
    catalog: { providers: [provider], settings: null, loaded: true },
  });
  act(() =>
    root.render(
      <>
        <MessageList slotId="home" host={null} empty={null} />
        <Composer slotId="home" tools={false} />
      </>,
    ),
  );
  unmount = () => {
    root.unmount();
    host.remove();
  };
  return host;
}

const waiting = () =>
  reduceTurnEvent(
    { entries: [], turn: { ...newTurn(), phase: "waiting" }, outcome: null, contextStart: null },
    { kind: "retrying", retry: overloaded },
  ).turn;
const shown = (host: HTMLElement) => host.querySelector("[role=status] > [aria-hidden]:last-child")?.textContent;
const button = (host: HTMLElement, label: string) =>
  [...host.querySelectorAll("button")].find((b) => b.textContent === label);

describe("a request that goes again", () => {
  it("counts down in place of the pending line, and says it to a screen reader once", () => {
    const host = mount({ turn: waiting() });
    const spoken = () => host.querySelector("[role=status] > span:nth-child(2)")?.textContent;
    const whole = "Overloaded (HTTP 529) · retrying in 11 s · attempt 2/10";
    expect(shown(host)).toBe(whole);
    expect(host.textContent).not.toContain("Waiting for the model…");
    // The banner says it once the attempts run out.
    expect(host.textContent).not.toContain("Overloaded, try later");
    act(() => void vi.advanceTimersByTime(3000));
    // As many characters, all digits as wide: the line never changes size.
    expect(shown(host)).toBe("Overloaded (HTTP 529) · retrying in \u20078 s · attempt 2/10");
    expect(spoken()).toBe(whole);
    act(() => void vi.advanceTimersByTime(8000));
    expect(host.textContent).toContain("Waiting for the model…");
    expect(host.textContent).not.toContain("retrying");
  });

  it("shows no attempt while there is no connection, but what keeps it from connecting", () => {
    const message = "could not connect to the server: <b>Connection refused</b>";
    const retry: AiRetry = { cause: "network", status: null, message, wait_ms: 60_000, attempt: null, attempts: 10 };
    const side = reduceSideEvent(newSideQuestion(1, "c1", "why?", "why?"), { kind: "retrying", retry });
    const host = mount({ side });
    expect(shown(host)).toBe("Can’t reach the provider · retrying in 60 s");
    expect(host.textContent).toContain(message);
  });

  it("shows for a compaction, which Stop ends without an error", async () => {
    let fail!: (e: unknown) => void;
    let onRetry!: (retry: AiRetry) => void;
    ipc.compact.mockImplementationOnce((_id, _context, _instructions, listen: typeof onRetry) => {
      onRetry = listen;
      return new Promise((_, reject) => (fail = reject));
    });
    const host = mount({});
    let done: Promise<boolean> | undefined;
    act(() => void (done = compactConversation("home")));
    act(() => onRetry(overloaded));
    expect(shown(host)).toContain("Overloaded (HTTP 529)");
    act(() => host.querySelector<HTMLButtonElement>("[aria-label=Stop]")!.click());
    expect(ipc.stop).toHaveBeenCalledWith("c1");
    await act(async () => {
      fail({ code: "cancelled", detail: "compaction was stopped" });
      expect(await done).toBe(false);
    });
    expect(getSlot("home").compacting).toBe(false);
    expect(document.body.textContent).not.toContain("cancelled");
  });
});

describe("a request that failed", () => {
  const failed = (cause: AiErrorCause, status: number | null = null): HTMLDivElement =>
    mount({ outcome: { reason: "error", status, message: "Their words.", cause, contextStart: null } });

  it("keeps the status, the provider's words and Retry, whatever the cause", () => {
    const texts: [AiErrorCause, number | null, string][] = [
      ["access", 401, "The provider refused the API key or sign-in (HTTP 401)"],
      ["unknown_model", 404, "The provider doesn’t offer this model (HTTP 404)"],
      ["context_too_long", 400, "The conversation no longer fits the model’s context window (HTTP 400)"],
      ["quota", 429, "The account’s quota is used up (HTTP 429)"],
      ["rate_limit", 429, "The provider’s rate limit was reached (HTTP 429)"],
      ["provider", 529, "The provider is having trouble (HTTP 529)"],
      ["network", null, "The connection to the provider failed"],
      ["other", 422, "The provider returned an error (HTTP 422)"],
      ["other", null, "The request failed"],
    ];
    for (const [cause, status, text] of texts) {
      const host = failed(cause, status);
      expect(host.textContent).toContain(`${text}Their words.`);
      expect(button(host, "Retry")).toBeDefined();
      act(() => unmount?.());
      unmount = null;
    }
  });

  it("opens the provider in Settings after a refused key", () => {
    const host = failed("access", 401);
    act(() => button(host, "Open Settings → AI")!.click());
    expect(useApp.getState()).toMatchObject({
      settingsOpen: true,
      settingsTab: "ai",
      settingsSection: { provider: "p1" },
    });
  });

  it("opens the model menu when another model may work", () => {
    const host = failed("unknown_model", 404);
    act(() => button(host, "Choose Model")!.click());
    expect(document.querySelector("[role=menu]")?.textContent).toContain("Mock");
    expect(useAi.getState().modelMenu).toBeNull();
  });

  const side = (cause: AiErrorCause, contextStart: string | null = null) => ({
    ...newSideQuestion(1, "c1", "why?", "why?"),
    phase: "error" as const,
    error: { status: null, message: "Their words.", cause, contextStart },
  });

  it("offers a side question of a running turn only what helps it", () => {
    for (const [cause, label] of [
      ["context_too_long", "Compact and Retry"],
      ["unknown_model", "Choose Model"],
    ] as const) {
      const host = mount({ turn: newTurn(), side: side(cause) });
      expect(button(host, "Retry")).toBeDefined();
      expect(button(host, label)).toBeUndefined();
      act(() => useAi.setState((s) => ({ slots: { home: { ...s.slots.home, turn: null } } })));
      expect(button(host, label)).toBeDefined();
      act(() => unmount?.());
      unmount = null;
    }
    // The turn of a window that was reloaded.
    let host = mount({ remoteRunning: true, side: side("context_too_long") });
    expect(button(host, "Compact and Retry")).toBeUndefined();
    act(() => unmount?.());
    host = mount({ turn: newTurn(), side: side("access") });
    act(() => button(host, "Open Settings → AI")!.click());
    expect(useApp.getState()).toMatchObject({ settingsOpen: true, settingsTab: "ai", settingsSection: null });
  });

  it("compacts a conversation that is too long, then asks again where the conversation is by then", async () => {
    let compacted!: (entry: typeof summary) => void;
    ipc.compact.mockReturnValueOnce(new Promise((resolve) => (compacted = resolve)));
    const host = failed("context_too_long", 400);
    act(() => button(host, "Compact and Retry")!.click());
    expect(getSlot("home").compacting).toBe(true);
    expect(ipc.retry).not.toHaveBeenCalled();
    // Another conversation is in the tab when the summary comes.
    act(() =>
      useAi.setState((s) => ({ slots: { home: { ...s.slots.home, conversationId: "c2" }, moved: s.slots.home } })),
    );
    await act(async () => compacted(summary));
    expect(ipc.retry).toHaveBeenCalledExactlyOnceWith("c1", expect.anything(), expect.anything());
    expect(getSlot("moved").turn).not.toBeNull();
    expect(getSlot("home").turn).toBeNull();
  });

  it("does not ask again when the compaction fails", async () => {
    ipc.compact.mockRejectedValueOnce({ code: "cancelled", detail: "compaction was stopped" });
    const host = failed("context_too_long", 400);
    await act(async () => button(host, "Compact and Retry")!.click());
    expect(ipc.retry).not.toHaveBeenCalled();
    expect(button(host, "Compact and Retry")).toBeDefined();
  });

  it.each([
    ["here", () => compactConversation("home")],
    ["on another device", () => reloadSlot("home")],
  ])("only offers to ask again once the conversation was compacted %s", async (_where, compact) => {
    for (const [cause, says] of [
      ["context_too_long", "The last request still has no answer."],
      ["quota", "The account’s quota is used upTheir words."],
    ] as const) {
      ipc.compact.mockResolvedValueOnce(summary);
      const host = mount({ outcome: { reason: "error", ...side(cause).error }, side: side(cause) });
      await act(async () => void (await compact()));
      expect(host.textContent!.split(says)).toHaveLength(3);
      expect(host.textContent).not.toContain("no longer fits");
      expect(button(host, "Compact and Retry")).toBeUndefined();
      expect(ipc.retry).not.toHaveBeenCalled();
      act(() => button(host, "Retry")!.click());
      expect(ipc.retry).toHaveBeenCalledOnce();
      ipc.retry.mockClear();
      act(() => unmount?.());
      unmount = null;
    }
  });

  it("updates both errors when a turn compacts the conversation", () => {
    const tooLong = { reason: "error" as const, ...side("context_too_long").error };
    const host = mount({ outcome: tooLong });
    act(() => button(host, "Retry")!.click());
    const [, , onEvent] = ipc.retry.mock.calls[0] as unknown as [string, unknown, (ev: AiTurnEvent) => void];
    // A turn's start clears both.
    const errors = { outcome: tooLong, side: side("context_too_long") };
    act(() => useAi.setState((s) => ({ slots: { home: { ...s.slots.home, ...errors } } })));
    act(() => onEvent({ kind: "entry", entry: summary }));
    act(() => useAi.setState((s) => ({ slots: { home: { ...s.slots.home, turn: null } } })));
    expect(host.textContent!.split("The last request still has no answer.")).toHaveLength(3);
    expect(host.textContent).not.toContain("no longer fits");
  });

  it("does not offer to compact a conversation that is only a summary", () => {
    const host = mount({
      entries: [asked, summary],
      conversation: compactedDetail.conversation,
      outcome: { reason: "error", ...side("context_too_long", "s1").error },
      side: side("context_too_long", "s1"),
    });
    expect(host.textContent!.split("no longer fits")).toHaveLength(3);
    expect(button(host, "Retry")).toBeDefined();
    expect(button(host, "Compact and Retry")).toBeUndefined();
  });
});
