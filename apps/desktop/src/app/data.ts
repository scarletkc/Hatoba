import { useMemo } from "react";
import { create } from "zustand";
import { api } from "@/ipc/api";
import type {
  AnyHostView,
  GroupView,
  HostView,
  KeyView,
  ProxyView,
  SerialHostView,
  SnippetView,
  TagCount,
  TelnetHostView,
} from "@/ipc/types";
import { useApp } from "./store";

/** Contains no secrets, only the DTOs the backend chooses to expose. */
interface VaultData {
  loaded: boolean;
  hosts: HostView[];
  /** Listed with the SSH hosts but kept apart from what only SSH hosts have. */
  telnetHosts: TelnetHostView[];
  serialHosts: SerialHostView[];
  groups: GroupView[];
  tags: TagCount[];
  keys: KeyView[];
  proxies: ProxyView[];
  snippets: SnippetView[];
  reload(): Promise<void>;
  reloadHosts(): Promise<void>;
  clear(): void;
}

/** Bumped by every full reload and clear, so a read already in flight is dropped. */
let generation = 0;
/** The full reload under way, which a reload asked for meanwhile follows with one more read. */
let reading: Promise<void> | null = null;
let again = false;

export function deepEqual(a: unknown, b: unknown): boolean {
  if (a === b) return true;
  if (a == null || b == null || typeof a !== "object" || typeof b !== "object") return false;
  if (Array.isArray(a)) {
    if (!Array.isArray(b) || a.length !== b.length) return false;
    for (let i = 0; i < a.length; i++) if (!deepEqual(a[i], b[i])) return false;
    return true;
  }
  if (Array.isArray(b)) return false;
  const ao = a as Record<string, unknown>;
  const bo = b as Record<string, unknown>;
  const keys = Object.keys(ao);
  if (keys.length !== Object.keys(bo).length) return false;
  for (let i = 0; i < keys.length; i++) {
    const k = keys[i];
    if (!Object.prototype.hasOwnProperty.call(bo, k) || !deepEqual(ao[k], bo[k])) return false;
  }
  return true;
}

/** Keeps the previous object of an item that has not changed, so rows of it do not render again. */
export function reuseByKey<T>(prev: T[], next: T[], keyOf: (item: T) => string): T[] {
  if (prev.length === 0) return next.length === 0 ? prev : next;
  const old = new Map(prev.map((x) => [keyOf(x), x]));
  let same = prev.length === next.length;
  const merged = next.map((x, i) => {
    const before = old.get(keyOf(x));
    if (before && deepEqual(before, x)) {
      if (prev[i] !== before) same = false;
      return before;
    }
    same = false;
    return x;
  });
  return same ? prev : merged;
}

function reuse<T extends { id: string }>(prev: T[], next: T[]): T[] {
  return reuseByKey(prev, next, (x) => x.id);
}

function reuseTags(prev: TagCount[], next: TagCount[]): TagCount[] {
  if (prev.length !== next.length) return next;
  for (let i = 0; i < prev.length; i++) {
    if (prev[i].name !== next[i].name || prev[i].count !== next[i].count) return next;
  }
  return prev;
}

export const useVaultData = create<VaultData>((set, get) => {
  async function read() {
    do {
      again = false;
      const started = ++generation;
      const {
        hosts,
        telnet_hosts: telnetHosts,
        serial_hosts: serialHosts,
        groups,
        tags,
        keys,
        proxies,
        snippets,
      } = await api.workspace_snapshot();
      // Cleared meanwhile: drop it, and read again only if a reload asked since.
      if (started !== generation) continue;
      const prev = get();
      set({
        loaded: true,
        hosts: reuse(prev.hosts, hosts),
        telnetHosts: reuse(prev.telnetHosts, telnetHosts),
        serialHosts: reuse(prev.serialHosts, serialHosts),
        groups: reuse(
          prev.groups,
          [...groups].sort((a, b) => a.sort - b.sort || a.name.localeCompare(b.name)),
        ),
        tags: reuseTags(prev.tags, tags),
        keys: reuse(prev.keys, keys),
        proxies: reuse(prev.proxies, proxies),
        snippets: reuse(prev.snippets, snippets),
      });
    } while (again);
  }

  return {
    loaded: false,
    hosts: [],
    telnetHosts: [],
    serialHosts: [],
    groups: [],
    tags: [],
    keys: [],
    proxies: [],
    snippets: [],
    reload: () => {
      // A change during a read may be missing from it: read once more when it ends.
      if (reading) {
        again = true;
        return reading;
      }
      reading = read().finally(() => {
        reading = null;
      });
      return reading;
    },
    reloadHosts: async () => {
      const started = generation;
      const [hosts, telnetHosts, serialHosts] = await Promise.all([
        api.hosts_list(),
        api.telnet_hosts_list(),
        api.serial_hosts_list(),
      ]);
      if (started !== generation) return;
      const prev = get();
      set({
        hosts: reuse(prev.hosts, hosts),
        telnetHosts: reuse(prev.telnetHosts, telnetHosts),
        serialHosts: reuse(prev.serialHosts, serialHosts),
      });
    },
    clear: () => {
      generation++;
      again = false;
      set({
        loaded: false,
        hosts: [],
        telnetHosts: [],
        serialHosts: [],
        groups: [],
        tags: [],
        keys: [],
        proxies: [],
        snippets: [],
      });
    },
  };
});

// Like the command history, the saved commands leave memory when the vault locks; unlocking reads them again. The
// sessions behind the lock screen still use the rest.
useApp.subscribe((st, prev) => {
  if (prev.phase !== "unlocked" || st.phase === "unlocked") return;
  generation++;
  useVaultData.setState({ snippets: [] });
});

export function hostById(id: string | null | undefined): HostView | undefined {
  return id ? useVaultData.getState().hosts.find((h) => h.id === id) : undefined;
}

export function telnetHostById(id: string | null | undefined): TelnetHostView | undefined {
  return id ? useVaultData.getState().telnetHosts.find((h) => h.id === id) : undefined;
}

export function serialHostById(id: string | null | undefined): SerialHostView | undefined {
  return id ? useVaultData.getState().serialHosts.find((h) => h.id === id) : undefined;
}

type HostLists = Pick<VaultData, "hosts" | "telnetHosts" | "serialHosts">;

/** The saved hosts of every kind. */
export function listHosts(st: HostLists = useVaultData.getState()): AnyHostView[] {
  return [...st.hosts, ...st.telnetHosts, ...st.serialHosts];
}

export function useAllHosts(): AnyHostView[] {
  const hosts = useVaultData((st) => st.hosts);
  const telnetHosts = useVaultData((st) => st.telnetHosts);
  const serialHosts = useVaultData((st) => st.serialHosts);
  return useMemo(() => listHosts({ hosts, telnetHosts, serialHosts }), [hosts, telnetHosts, serialHosts]);
}
