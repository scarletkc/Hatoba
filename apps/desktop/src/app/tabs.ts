import { create } from "zustand";
import type { LocalShellKind, QuickTarget } from "@/ipc/types";

export type TabStatus = "connecting" | "connected" | "failed" | "disconnected";

export interface LocalShell {
  id: string;
  name: string;
  kind: LocalShellKind;
}

export type TelnetSource = { hostId: string } | { hostId: null; address: string; port: number };

export type TabSource =
  | { hostId: string; target: null; local?: undefined; telnet?: undefined }
  | { hostId: null; target: QuickTarget; local?: undefined; telnet?: undefined }
  | { hostId: null; target: null; local: LocalShell; telnet?: undefined }
  | { hostId: null; target: null; local?: undefined; telnet: TelnetSource };

export function tabHostId(tab: TabSource): string | null {
  return tab.hostId ?? tab.telnet?.hostId ?? null;
}

export type SessionTab = TabSource & {
  id: string;
  title: string;
  status: TabStatus;
  sessionId: string | null;
};

type TabPatch = Partial<Pick<SessionTab, "title" | "status" | "sessionId">>;

interface TabsState {
  tabs: SessionTab[];
  active: string;
  connectedOnce: boolean;
  openSession(source: TabSource, title: string): string;
  closeTab(id: string): void;
  activate(id: string): void;
  moveTab(id: string, index: number): void;
  update(id: string, patch: TabPatch): void;
  adoptHost(id: string, hostId: string, title: string): void;
  cycle(direction: 1 | -1): void;
}

let seq = 0;

export const useTabs = create<TabsState>((set, get) => ({
  tabs: [],
  active: "home",
  connectedOnce: false,
  openSession: (source, title) => {
    const id = `tab-${++seq}`;
    set((s) => ({ tabs: [...s.tabs, { ...source, id, title, status: "connecting", sessionId: null }], active: id }));
    return id;
  },
  closeTab: (id) =>
    set((s) => {
      const idx = s.tabs.findIndex((t) => t.id === id);
      const tabs = s.tabs.filter((t) => t.id !== id);
      let active = s.active;
      if (active === id) active = tabs[Math.min(idx, tabs.length - 1)]?.id ?? "home";
      return { tabs, active };
    }),
  activate: (active) => set({ active }),
  moveTab: (id, index) =>
    set((s) => {
      const from = s.tabs.findIndex((t) => t.id === id);
      const to = Math.max(0, Math.min(index, s.tabs.length - 1));
      if (from < 0 || from === to) return s;
      const tabs = s.tabs.filter((t) => t.id !== id);
      tabs.splice(to, 0, s.tabs[from]);
      return { tabs };
    }),
  adoptHost: (id, hostId, title) =>
    set((s) => ({
      tabs: s.tabs.map((t) => (t.id === id && !t.local && !t.telnet ? { ...t, hostId, target: null, title } : t)),
    })),
  update: (id, patch) =>
    set((s) => {
      const i = s.tabs.findIndex((t) => t.id === id);
      if (i < 0) return s;
      const cur = s.tabs[i];
      const changed = (Object.keys(patch) as (keyof TabPatch)[]).some((k) => patch[k] !== cur[k]);
      const connectedOnce = s.connectedOnce || patch.status === "connected";
      if (!changed && connectedOnce === s.connectedOnce) return s;
      const tabs = changed ? s.tabs.map((t, idx) => (idx === i ? { ...t, ...patch } : t)) : s.tabs;
      return { tabs, connectedOnce };
    }),
  cycle: (direction) => {
    const { tabs, active } = get();
    const order = ["home", ...tabs.map((t) => t.id)];
    const i = order.indexOf(active);
    set({ active: order[(i + direction + order.length) % order.length] });
  },
}));
