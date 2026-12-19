import { useEffect, useMemo } from "react";
import { create } from "zustand";
import { useVaultData } from "@/app/data";
import { prefsSaved, useApp } from "@/app/store";
import { api } from "@/ipc/api";
import {
  isSerialHost,
  isSshHost,
  type AnyHostView,
  type HostView,
  type ListedTelnetHost,
  type ProxyMode,
  type ProxyView,
} from "@/ipc/types";

export const PROBE_INTERVAL_MS = 60_000;
/** The list is ordered, so the top comes first. */
export const PROBE_LIMIT = 200;

const NONE: Record<string, boolean> = {};

/**
 * Kept outside the page, which unmounts whenever a terminal tab shows: going back to Home shows the
 * dots it had while the next probe runs, as switching groups does. Keyed by `probeTarget`.
 */
export const useProbeStatus = create<{ online: Record<string, boolean> }>(() => ({ online: NONE }));

/** The backend stops walking a jump chain this deep. */
const MAX_JUMP_DEPTH = 8;

/** A serial host has nothing to probe: its port opens for one program at a time. */
type NetworkHostView = HostView | ListedTelnetHost;
const isNetworkHost = (h: AnyHostView): h is NetworkHostView => !isSerialHost(h);

type Route = (h: NetworkHostView) => string;

/**
 * The proxy a probe of each host goes through, as the backend picks it: the first hop's, with any
 * edit to that proxy counting as another route.
 */
function routes(sshHosts: readonly HostView[], proxies: readonly ProxyView[], defaultProxyId: string | null): Route {
  const hostById = new Map(sshHosts.map((h) => [h.id, h]));
  const proxyById = new Map(proxies.map((p) => [p.id, p]));
  const proxyOf = (mode: ProxyMode, id: string | null) => {
    const chosen = mode === "proxy" ? id : mode === "device_default" ? defaultProxyId : null;
    if (chosen === null) return "";
    const proxy = proxyById.get(chosen);
    return proxy ? `${proxy.id}@${proxy.updated_at}` : "missing";
  };
  return (h) => {
    if (!isSshHost(h)) return proxyOf(h.proxy_mode, h.proxy_id);
    let hop = h;
    const seen = new Set<string>();
    for (let next = h.jump_host_id; next !== null && !seen.has(next) && seen.size < MAX_JUMP_DEPTH;) {
      seen.add(next);
      const jump = hostById.get(next);
      if (!jump) break;
      hop = jump;
      next = jump.jump_host_id;
    }
    return proxyOf(hop.proxy_mode, hop.proxy_id);
  };
}

function currentRoutes(): Route {
  const { hosts, proxies } = useVaultData.getState();
  return routes(hosts, proxies, useApp.getState().prefs.default_proxy_id);
}

/** A host's id with what its probe reaches: a result for another address, port or route isn't its own. */
function probeTarget(h: NetworkHostView, route: Route): string {
  return [h.id, h.address, h.port, route(h)].join("\n");
}

const idOf = (target: string) => target.slice(0, target.indexOf("\n"));

function clearProbeStatus() {
  if (useProbeStatus.getState().online !== NONE) useProbeStatus.setState({ online: NONE });
}

// The page unmounts behind the lock screen and while Settings turns probing off from a terminal tab;
// neither kind of dot comes back.
useApp.subscribe((s, prev) => {
  const locked = prev.phase === "unlocked" && s.phase !== "unlocked";
  if (locked || (prev.prefs.host_probe && !s.prefs.host_probe)) clearProbeStatus();
});

/** `paused` stops probing but keeps the dots, for Dashboard mode, which probes first hops itself. */
export function useHostProbe(hosts: readonly AnyHostView[], enabled: boolean, paused = false): Record<string, boolean> {
  const online = useProbeStatus((st) => st.online);
  const sshHosts = useVaultData((st) => st.hosts);
  const telnetHosts = useVaultData((st) => st.telnetHosts);
  const proxies = useVaultData((st) => st.proxies);
  const defaultProxyId = useApp((st) => st.prefs.default_proxy_id);
  const route = useMemo(() => routes(sshHosts, proxies, defaultProxyId), [sshHosts, proxies, defaultProxyId]);
  const probeKey = useMemo(
    () =>
      hosts
        .filter(isNetworkHost)
        .slice(0, PROBE_LIMIT)
        .map((h) => probeTarget(h, route))
        .sort()
        .join("\t"),
    [hosts, route],
  );
  const running = enabled && !paused && !!probeKey;

  useEffect(() => {
    if (!running) return;
    const targets = new Map(probeKey.split("\t").map((target) => [idOf(target), target]));
    const ids = [...targets.keys()];
    let cancelled = false;
    let inFlight = false;
    let timer: number | undefined;

    const schedule = () => {
      window.clearTimeout(timer);
      timer = undefined;
      if (cancelled || document.visibilityState === "hidden") return;
      timer = window.setTimeout(() => {
        timer = undefined;
        void run();
      }, PROBE_INTERVAL_MS);
    };

    const run = async () => {
      if (cancelled || inFlight || document.visibilityState === "hidden") return;
      inFlight = true;
      window.clearTimeout(timer);
      timer = undefined;
      try {
        // The backend reads the device default proxy from disk: a probe sent before a new default is
        // saved would go the old way and be kept as the new route's.
        await prefsSaved();
        if (cancelled) return;
        const results = await api.hosts_probe(ids);
        if (cancelled) return;
        // The list may be one group: hosts outside it keep their dots until they leave the vault or
        // change what a probe reaches.
        const { hosts: sshHosts, telnetHosts } = useVaultData.getState();
        const route = currentRoutes();
        const existing = new Set<string>(targets.values());
        for (const h of sshHosts) existing.add(probeTarget(h, route));
        for (const h of telnetHosts) existing.add(probeTarget(h, route));
        const next: Record<string, boolean> = {};
        for (const [target, up] of Object.entries(useProbeStatus.getState().online)) {
          if (existing.has(target)) next[target] = up;
        }
        for (const r of results) {
          const target = targets.get(r.id);
          if (target !== undefined) next[target] = r.online;
        }
        useProbeStatus.setState({ online: next });
      } catch {
        /* probing is best effort */
      } finally {
        inFlight = false;
        schedule();
      }
    };

    const onVisibility = () => {
      if (document.visibilityState === "hidden") {
        window.clearTimeout(timer);
        timer = undefined;
      } else {
        void run();
      }
    };

    if (document.visibilityState !== "hidden") void run();
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, [probeKey, running]);

  // Hosts outside the list, in another group or matched by a typed address, keep their dots too.
  return useMemo(() => {
    if (!enabled || online === NONE) return NONE;
    const shown: Record<string, boolean> = {};
    for (const list of [sshHosts, telnetHosts, hosts.filter(isNetworkHost)]) {
      for (const h of list) {
        const up = online[probeTarget(h, route)];
        if (up !== undefined) shown[h.id] = up;
      }
    }
    return shown;
  }, [hosts, sshHosts, telnetHosts, route, online, enabled]);
}
