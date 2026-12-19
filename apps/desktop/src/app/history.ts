import { create } from "zustand";
import { getSession } from "@/session/session";
import { useApp, type Page } from "./store";
import { useTabs } from "./tabs";

/** The pages Back and Forward go between. An editor isn't one: it belongs to the view it opened from. */
export type HistoryPage = Extract<Page, { kind: "hosts" | "forwards" | "keys" | "snippets" | "sync" }>;

export type Entry = { kind: "page"; page: HistoryPage } | { kind: "session"; id: string };

export interface Trail {
  entries: Entry[];
  index: number;
}

const LIMIT = 50;

export function entryOf(page: Page, active: string): Entry | null {
  if (active !== "home") return { kind: "session", id: active };
  if (page.kind === "host-edit" || page.kind === "telnet-edit" || page.kind === "serial-edit") return null;
  return { kind: "page", page };
}

/** navigate() makes a new page object each time, so pages compare by what they show. */
export function sameEntry(a: Entry, b: Entry): boolean {
  if (a.kind === "session") return b.kind === "session" && a.id === b.id;
  if (b.kind === "session") return false;
  const p = a.page;
  const q = b.page;
  if (p.kind === "hosts") return q.kind === "hosts" && p.group === q.group;
  if (p.kind === "forwards") return q.kind === "forwards" && p.hostId === q.hostId;
  return p.kind === q.kind;
}

/** As a browser does: a new view drops the ones ahead of it. */
export function record(trail: Trail, entry: Entry): Trail {
  const at = trail.entries[trail.index];
  if (at && sameEntry(at, entry)) return trail;
  const entries = [...trail.entries.slice(0, trail.index + 1), entry].slice(-LIMIT);
  return { entries, index: entries.length - 1 };
}

/**
 * Drops the entries of sessions that have closed, then merges the neighbours that this leaves alike.
 * The index stays on its entry, or moves to the nearest one left before it.
 */
export function prune(trail: Trail, live: ReadonlySet<string>): Trail {
  if (trail.entries.every((e) => e.kind !== "session" || live.has(e.id))) return trail;
  const entries: Entry[] = [];
  let index = -1;
  trail.entries.forEach((entry, i) => {
    const kept = entry.kind !== "session" || live.has(entry.id);
    const last = entries[entries.length - 1];
    if (kept && !(last && sameEntry(last, entry))) entries.push(entry);
    if (i === trail.index) index = entries.length - 1;
  });
  return { entries, index: entries.length > 0 ? Math.max(index, 0) : -1 };
}

interface HistoryState extends Trail {
  /** On an editor: Back returns to the entry it opened from, which the index still points at. */
  away: boolean;
}

export const useHistory = create<HistoryState>(() => ({ entries: [], index: -1, away: false }));

export const canGoBack = (st: HistoryState) => st.index > 0 || (st.away && st.index >= 0);
export const canGoForward = (st: HistoryState) => st.index < st.entries.length - 1;

function sync() {
  pending = false;
  const { page } = useApp.getState();
  const { tabs, active } = useTabs.getState();
  const before = useHistory.getState();
  let trail = prune(before, new Set(tabs.map((tab) => tab.id)));
  const entry = entryOf(page, active);
  if (entry) trail = record(trail, entry);
  const away = !entry;
  if (trail.entries !== before.entries || trail.index !== before.index || away !== before.away)
    useHistory.setState({ entries: trail.entries, index: trail.index, away });
}

// Going to a page sets the page and the active tab one after the other, in either order. Recording once
// both have changed keeps the view between them out of the history.
let pending = false;

function schedule() {
  if (pending) return;
  pending = true;
  queueMicrotask(() => {
    if (pending) sync();
  });
}

useApp.subscribe((st, prev) => {
  if (st.page !== prev.page) schedule();
});
useTabs.subscribe((st, prev) => {
  if (st.active !== prev.active || st.tabs !== prev.tabs) schedule();
});
sync();

function go(index: number) {
  const entry = useHistory.getState().entries[index];
  if (!entry) return;
  // Moved first, so the view it shows is already the current entry when the change is recorded.
  useHistory.setState({ index, away: false });
  if (entry.kind === "page") {
    useApp.getState().navigate(entry.page);
    useTabs.getState().activate("home");
  } else {
    useTabs.getState().activate(entry.id);
    getSession(entry.id)?.focus();
  }
}

export function goBack() {
  sync();
  const st = useHistory.getState();
  if (st.away) go(st.index);
  else if (st.index > 0) go(st.index - 1);
}

export function goForward() {
  sync();
  const st = useHistory.getState();
  if (canGoForward(st)) go(st.index + 1);
}
