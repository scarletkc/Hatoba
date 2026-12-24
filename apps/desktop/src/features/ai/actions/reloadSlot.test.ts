import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AiConversationDetail, AiConversationView, AiEntryView } from "@/ipc/types";

const backend = vi.hoisted(() => ({
  stops: [] as string[],
  gets: [] as { id: string; resolve: (d: AiConversationDetail) => void; reject: (err: unknown) => void }[],
}));

vi.mock("@/ipc/api", async (importActual) => {
  const actual = await importActual<typeof import("@/ipc/api")>();
  return {
    ...actual,
    api: new Proxy(actual.api, {
      get: (target, prop) =>
        prop === "ai_conversation_get"
          ? (id: string) =>
              new Promise<AiConversationDetail>((resolve, reject) => backend.gets.push({ id, resolve, reject }))
          : prop === "ai_stop"
            ? async (id: string) => void backend.stops.push(id)
            : Reflect.get(target, prop),
    }),
  };
});

const { blankSlot, getSlot, setSlot, useAi } = await import("../store");
const { detachSlot, isReloadingSlot, reloadSlot } = await import("./slots");

const conversation = (id: string, title = "Chat"): AiConversationView => ({
  id,
  title,
  host_id: null,
  quick_target: null,
  local: null,
  origin: null,
  pinned: false,
  context_start: null,
  effort: null,
  created_at: 1000,
  updated_at: 1000,
  last_activity: 1000,
});

const userEntry = (entry_id: string, text: string): AiEntryView => ({
  role: "user",
  entry_id,
  created_at: 1000,
  text,
});

function detail(entries: AiEntryView[], running = true): AiConversationDetail {
  return {
    conversation: conversation("c1"),
    entries,
    file_changes: [],
    running,
  };
}

beforeEach(() => {
  backend.gets.length = 0;
  backend.stops.length = 0;
  useAi.setState({ slots: {}, background: {}, history: null });
  setSlot("home", { ...blankSlot("auto"), conversationId: "c1", remoteRunning: true });
});

describe("a compaction", () => {
  it("is not taken for one an earlier page started", async () => {
    setSlot("home", { ...blankSlot("auto"), conversationId: "c1", compacting: true });
    const reload = reloadSlot("home");
    backend.gets[0].resolve(detail([userEntry("e1", "hello")], true));
    await reload;
    expect(getSlot("home").remoteRunning).toBe(false);
  });

  it("stops with the tab that closes, also in its background", () => {
    setSlot("t1", { ...blankSlot("auto"), conversationId: "c1", compacting: true });
    setSlot("bg-1", { ...blankSlot("auto"), conversationId: "c2", compacting: true });
    useAi.setState({ background: { "bg-1": "t1" } });
    detachSlot("t1");
    expect(backend.stops).toEqual(["c1", "c2"]);
  });
});

describe("reloadSlot", () => {
  it("drops stale out-of-order replies and tracks in-flight state", async () => {
    const first = reloadSlot("home");
    expect(isReloadingSlot("home")).toBe(true);
    const second = reloadSlot("home");
    expect(backend.gets).toHaveLength(2);

    const newest = [userEntry("e1", "first"), userEntry("e2", "second")];
    backend.gets[1].resolve(detail(newest, false));
    await second;
    expect(isReloadingSlot("home")).toBe(false);
    expect(useAi.getState().slots.home?.entries).toEqual(newest);
    expect(useAi.getState().slots.home?.remoteRunning).toBe(false);

    // Older slow reply finishes later: must not roll entries or remoteRunning back.
    backend.gets[0].resolve(detail([userEntry("e1", "first")], true));
    await first;
    expect(useAi.getState().slots.home?.entries).toEqual(newest);
    expect(useAi.getState().slots.home?.remoteRunning).toBe(false);
  });

  it("keeps entries, fileChanges, and conversation references when unchanged", async () => {
    const p1 = reloadSlot("home");
    backend.gets[0].resolve(detail([userEntry("e1", "hello")], true));
    await p1;

    const slotBefore = useAi.getState().slots.home!;
    const p2 = reloadSlot("home");
    backend.gets[1].resolve(detail([userEntry("e1", "hello")], true));
    await p2;

    const slotAfter = useAi.getState().slots.home!;
    expect(slotAfter.conversation).toBe(slotBefore.conversation);
    expect(slotAfter.entries).toBe(slotBefore.entries);
    expect(slotAfter.fileChanges).toBe(slotBefore.fileChanges);
  });
});
