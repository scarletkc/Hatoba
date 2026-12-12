import { useMemo } from "react";
import { create } from "zustand";
import { api } from "@/ipc/api";
import type { AnyHostView, GroupView, HostView, KeyView, ProxyView, TagCount, TelnetHostView } from "@/ipc/types";

/** Contains no secrets, only the DTOs the backend chooses to expose. */
interface VaultData {
  loaded: boolean;
  hosts: HostView[];
  /** Listed with the SSH hosts but kept apart from what only SSH hosts have. */
  telnetHosts: TelnetHostView[];
  groups: GroupView[];
  tags: TagCount[];
  keys: KeyView[];
  proxies: ProxyView[];
  reload(): Promise<void>;
  reloadHosts(): Promise<void>;
  clear(): void;
}

/** Bumped by every full reload and clear, so a read already in flight is dropped. */
let generation = 0;
/** The full reload under way, which a reload asked for meanwhile follows with one more read. */
let reading: Promise<void> | null = null;
let again = false;

/** Keeps the previous object of an item that has not changed, so rows of it do not render again. */
function reuse<T extends { id: string }>(prev: T[], next: T[]): T[] {
  const old = new Map(prev.map((x) => [x.id, x]));
  let same = prev.length === next.length;
  const merged = next.map((x, i) => {
    const before = old.get(x.id);
    if (before && JSON.stringify(before) === JSON.stringify(x)) {
      if (prev[i] !== before) same = false;
      return before;
    }
    same = false;
    return x;
  });
  return same ? prev : merged;
}

function reuseTags(prev: TagCount[], next: TagCount[]): TagCount[] {
  return JSON.stringify(prev) === JSON.stringify(next) ? prev : next;
}

export const useVaultData = create<VaultData>((set, get) => {
  async function read() {
    do {
      again = false;
      const started = ++generation;
      const [hosts, telnetHosts, groups, tags, keys, proxies] = await Promise.all([
        api.hosts_list(),
        api.telnet_hosts_list(),
        api.groups_list(),
        api.tags_list(),
        api.keys_list(),
        api.proxies_list(),
      ]);
      // Cleared meanwhile: drop it, and read again only if a reload asked since.
      if (started !== generation) continue;
      const prev = get();
      set({
        loaded: true,
        hosts: reuse(prev.hosts, hosts),
        telnetHosts: reuse(prev.telnetHosts, telnetHosts),
        groups: reuse(
          prev.groups,
          [...groups].sort((a, b) => a.sort - b.sort || a.name.localeCompare(b.name)),
        ),
        tags: reuseTags(prev.tags, tags),
        keys: reuse(prev.keys, keys),
        proxies: reuse(prev.proxies, proxies),
      });
    } while (again);
  }

  return {
    loaded: false,
    hosts: [],
    telnetHosts: [],
    groups: [],
    tags: [],
    keys: [],
    proxies: [],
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
      const [hosts, telnetHosts] = await Promise.all([api.hosts_list(), api.telnet_hosts_list()]);
      if (started !== generation) return;
      const prev = get();
      set({ hosts: reuse(prev.hosts, hosts), telnetHosts: reuse(prev.telnetHosts, telnetHosts) });
    },
    clear: () => {
      generation++;
      again = false;
      set({ loaded: false, hosts: [], telnetHosts: [], groups: [], tags: [], keys: [], proxies: [] });
    },
  };
});

export function hostById(id: string | null | undefined): HostView | undefined {
  return id ? useVaultData.getState().hosts.find((h) => h.id === id) : undefined;
}

export function telnetHostById(id: string | null | undefined): TelnetHostView | undefined {
  return id ? useVaultData.getState().telnetHosts.find((h) => h.id === id) : undefined;
}

export function useAllHosts(): AnyHostView[] {
  const hosts = useVaultData((st) => st.hosts);
  const telnetHosts = useVaultData((st) => st.telnetHosts);
  return useMemo(() => [...hosts, ...telnetHosts], [hosts, telnetHosts]);
}
