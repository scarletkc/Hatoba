import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Page } from "./store";

// The store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const focus = vi.hoisted(() => vi.fn());
vi.mock("@/session/session", () => ({ getSession: (id: string) => ({ focus: () => focus(id) }) }));

const { useApp } = await import("./store");
const { useTabs } = await import("./tabs");
const { useHistory, canGoBack, canGoForward, goBack, goForward, prune, record } = await import("./history");
type Entry = import("./history").Entry;

const hosts: Page = { kind: "hosts", group: null };
const page = (p: Page) => ({ kind: "page", page: p }) as Entry;
const session = (id: string) => ({ kind: "session", id }) as Entry;

/** Recording waits for the end of the current task's synchronous changes. */
const settle = () => new Promise<void>((resolve) => setTimeout(resolve, 0));

const open = (title: string) => useTabs.getState().openSession({ hostId: `h-${title}`, target: null }, title);
const show = (p: Page) => {
  useApp.getState().navigate(p);
  useTabs.getState().activate("home");
};
const view = () => {
  const { page: p } = useApp.getState();
  return { page: p, active: useTabs.getState().active };
};
const trail = () => {
  const { entries, index } = useHistory.getState();
  return { entries, index };
};

beforeEach(async () => {
  useTabs.setState({ tabs: [], active: "home" });
  useApp.setState({ page: hosts });
  await settle();
  useHistory.setState({ entries: [page(hosts)], index: 0, away: false });
  focus.mockClear();
});

describe("record", () => {
  it("adds a view that differs from the current entry and drops the ones ahead", () => {
    const t = { entries: [page(hosts), page({ kind: "keys" }), page({ kind: "sync" })], index: 0 };
    expect(record(t, page({ kind: "forwards", hostId: null }))).toEqual({
      entries: [page(hosts), page({ kind: "forwards", hostId: null })],
      index: 1,
    });
  });

  it("keeps the trail as it is for the view it is on, compared by what the page shows", () => {
    const t = { entries: [page({ kind: "hosts", group: "g1" })], index: 0 };
    expect(record(t, page({ kind: "hosts", group: "g1" }))).toBe(t);
    expect(record(t, page({ kind: "hosts", group: "g2" })).index).toBe(1);
  });

  it("keeps the latest 50", () => {
    let t = { entries: [] as Entry[], index: -1 };
    for (let i = 0; i < 60; i++) t = record(t, session(`s${i}`));
    expect(t.entries).toHaveLength(50);
    expect(t.entries[0]).toEqual(session("s10"));
    expect(t.index).toBe(49);
  });
});

describe("prune", () => {
  const entries = [page(hosts), session("a"), page({ kind: "keys" }), session("b"), page({ kind: "keys" })];
  const live = new Set(["a"]);

  it("keeps the index on its entry when one before it goes", () => {
    const t = prune({ entries: [page(hosts), session("b"), session("a")], index: 2 }, live);
    expect(t).toEqual({ entries: [page(hosts), session("a")], index: 1 });
  });

  it("moves the index to the entry before a removed one, merging the neighbours left alike", () => {
    expect(prune({ entries, index: 3 }, live)).toEqual({
      entries: [page(hosts), session("a"), page({ kind: "keys" })],
      index: 2,
    });
    expect(prune({ entries, index: 4 }, live).index).toBe(2);
  });

  it("keeps the index when entries after it go", () => {
    expect(prune({ entries, index: 1 }, live).index).toBe(1);
  });

  it("takes the first entry left when nothing before the index is", () => {
    expect(prune({ entries: [session("b"), page(hosts)], index: 0 }, live)).toEqual({
      entries: [page(hosts)],
      index: 0,
    });
    expect(prune({ entries: [session("b")], index: 0 }, live)).toEqual({ entries: [], index: -1 });
  });
});

describe("history", () => {
  it("records pages and sessions as they are shown", async () => {
    useApp.getState().navigate({ kind: "keys" });
    await settle();
    const id = open("web");
    await settle();
    expect(trail()).toEqual({ entries: [page(hosts), page({ kind: "keys" }), session(id)], index: 2 });
  });

  it("records once both the page and the active session have changed, in either order", async () => {
    const id = open("web");
    await settle();
    useTabs.getState().activate("home");
    useApp.getState().navigate({ kind: "keys" });
    await settle();
    expect(trail().entries).toEqual([page(hosts), session(id), page({ kind: "keys" })]);
  });

  it("doesn't record the same view twice", async () => {
    useApp.getState().navigate({ kind: "hosts", group: null });
    useApp.setState({ syncTick: 1 });
    await settle();
    expect(trail()).toEqual({ entries: [page(hosts)], index: 0 });
  });

  it("goes back and forward without recording the views it replays", async () => {
    show({ kind: "keys" });
    await settle();
    const id = open("web");
    await settle();

    goBack();
    await settle();
    expect(view()).toEqual({ page: { kind: "keys" }, active: "home" });
    expect(trail().index).toBe(1);
    expect(trail().entries).toHaveLength(3);

    goBack();
    await settle();
    expect(view()).toEqual({ page: hosts, active: "home" });
    expect(canGoBack(useHistory.getState())).toBe(false);

    goForward();
    goForward();
    await settle();
    expect(view().active).toBe(id);
    expect(focus).toHaveBeenCalledWith(id);
    expect(trail().index).toBe(2);
    expect(canGoForward(useHistory.getState())).toBe(false);
  });

  it("drops the views ahead when a new one is shown after going back", async () => {
    show({ kind: "keys" });
    await settle();
    show({ kind: "sync" });
    await settle();
    goBack();
    goBack();
    await settle();
    show({ kind: "forwards", hostId: null });
    await settle();
    expect(trail()).toEqual({ entries: [page(hosts), page({ kind: "forwards", hostId: null })], index: 1 });
  });

  it("drops a closed session's entries and merges what that leaves alike", async () => {
    const id = open("web");
    await settle();
    show(hosts);
    await settle();
    expect(trail().entries).toHaveLength(3);

    useTabs.getState().closeTab(id);
    await settle();
    expect(trail()).toEqual({ entries: [page(hosts)], index: 0 });
    expect(canGoBack(useHistory.getState())).toBe(false);
  });

  it("records the session shown in place of the active one that closed", async () => {
    const a = open("a");
    const b = open("b");
    await settle();
    useTabs.getState().closeTab(b);
    await settle();
    expect(view().active).toBe(a);
    expect(trail()).toEqual({ entries: [page(hosts), session(a)], index: 1 });
  });

  it("counts an editor as part of the page it opened from", async () => {
    show({ kind: "keys" });
    await settle();
    useApp.getState().navigate({ kind: "host-edit", hostId: "h1", groupId: null, back: null });
    await settle();
    expect(trail()).toEqual({ entries: [page(hosts), page({ kind: "keys" })], index: 1 });
    expect(canGoBack(useHistory.getState())).toBe(true);

    goBack();
    await settle();
    expect(view()).toEqual({ page: { kind: "keys" }, active: "home" });
    expect(trail().index).toBe(1);
    expect(useHistory.getState().away).toBe(false);
  });

  it("returns from an editor to the session it opened from", async () => {
    const id = open("web");
    await settle();
    useApp.getState().navigate({ kind: "host-edit", hostId: "h-web", groupId: null, back: null });
    useTabs.getState().activate("home");
    await settle();
    expect(trail().entries).toEqual([page(hosts), session(id)]);

    goBack();
    await settle();
    expect(view().active).toBe(id);
    expect(trail().index).toBe(1);
  });

  it("goes forward from an editor to the entry after the one it opened from", async () => {
    show({ kind: "keys" });
    await settle();
    goBack();
    await settle();
    useApp.getState().navigate({ kind: "host-edit", hostId: null, groupId: null, back: null });
    await settle();
    expect(canGoForward(useHistory.getState())).toBe(true);
    goForward();
    await settle();
    expect(view()).toEqual({ page: { kind: "keys" }, active: "home" });
  });
});
