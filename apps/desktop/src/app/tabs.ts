import { create } from "zustand";
import type { LocalShellKind, QuickTarget } from "@/ipc/types";

export type TabStatus = "connecting" | "connected" | "failed" | "disconnected";

export interface LocalShell {
  id: string;
  name: string;
  kind: LocalShellKind;
}

export type TelnetSource = { hostId: string } | { hostId: null; address: string; port: number };

/** The port is not here: the host has it, as this device's own setting. */
export type SerialSource = { hostId: string };

export type TabSource =
  | { hostId: string; target: null; local?: undefined; telnet?: undefined; serial?: undefined }
  | { hostId: null; target: QuickTarget; local?: undefined; telnet?: undefined; serial?: undefined }
  | { hostId: null; target: null; local: LocalShell; telnet?: undefined; serial?: undefined }
  | { hostId: null; target: null; local?: undefined; telnet: TelnetSource; serial?: undefined }
  | { hostId: null; target: null; local?: undefined; telnet?: undefined; serial: SerialSource };

/** The saved host behind a tab, of any kind; `hostId` alone is an SSH host's. */
export function tabHostId(tab: TabSource): string | null {
  return tab.hostId ?? tab.telnet?.hostId ?? tab.serial?.hostId ?? null;
}

export function isSshTab(tab: TabSource): boolean {
  return !tab.local && !isDeviceTab(tab);
}

/** Over Telnet or a serial port: a command line without files or commands of its own channel. */
export function isDeviceTab(tab: TabSource): boolean {
  return !!tab.telnet || !!tab.serial;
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

// Rust keeps an edited file of a tab from before a reload until its save is settled, and finds its
// session by the tab's id, so no tab of a later page may get that id.
const page = Date.now().toString(36);
let seq = 0;

export const useTabs = create<TabsState>((set, get) => ({
  tabs: [],
  active: "home",
  connectedOnce: false,
  openSession: (source, title) => {
    const id = `tab-${page}-${++seq}`;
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
      tabs: s.tabs.map((t) =>
        t.id === id && !t.local && !t.telnet && !t.serial ? { ...t, hostId, target: null, title } : t,
      ),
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
