import { useEffect, useMemo } from "react";
import { create } from "zustand";
import { useVaultData } from "@/app/data";
import { useApp } from "@/app/store";
import { api } from "@/ipc/api";
import type { AnyHostView } from "@/ipc/types";

export const PROBE_INTERVAL_MS = 60_000;
/** The list is ordered, so the top comes first. */
export const PROBE_LIMIT = 200;

const NONE: Record<string, boolean> = {};

/**
 * Kept outside the page, which unmounts whenever a terminal tab shows: going back to Home shows the
 * dots it had while the next probe runs, as switching groups does. Keyed by `probeTarget`.
 */
export const useProbeStatus = create<{ online: Record<string, boolean> }>(() => ({ online: NONE }));

/** A host's id with what its probe reaches: a result for another address, port or route isn't its own. */
function probeTarget(h: AnyHostView): string {
  const jump = "jump_host_id" in h ? (h.jump_host_id ?? "") : "";
  return [h.id, h.address, h.port, jump, h.proxy_mode, h.proxy_id ?? ""].join("\n");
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
  const probeKey = useMemo(() => hosts.slice(0, PROBE_LIMIT).map(probeTarget).sort().join("\t"), [hosts]);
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
        const results = await api.hosts_probe(ids);
        if (cancelled) return;
        // The list may be one group: hosts outside it keep their dots until they leave the vault or
        // change what a probe reaches.
        const { hosts: sshHosts, telnetHosts } = useVaultData.getState();
        const existing = new Set<string>(targets.values());
        for (const h of sshHosts) existing.add(probeTarget(h));
        for (const h of telnetHosts) existing.add(probeTarget(h));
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
    for (const list of [sshHosts, telnetHosts, hosts]) {
      for (const h of list) {
        const up = online[probeTarget(h)];
        if (up !== undefined) shown[h.id] = up;
      }
    }
    return shown;
  }, [hosts, sshHosts, telnetHosts, online, enabled]);
}
