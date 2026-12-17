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
 * dots it had while the next probe runs, as switching groups does.
 */
export const useProbeStatus = create<{ online: Record<string, boolean> }>(() => ({ online: NONE }));

function clearProbeStatus() {
  if (useProbeStatus.getState().online !== NONE) useProbeStatus.setState({ online: NONE });
}

// The page unmounts behind the lock screen; nothing it showed before comes back after unlocking.
useApp.subscribe((s, prev) => {
  if (prev.phase === "unlocked" && s.phase !== "unlocked") clearProbeStatus();
});

/** `paused` stops probing but keeps the dots, for Dashboard mode, which probes first hops itself. */
export function useHostProbe(hosts: readonly AnyHostView[], enabled: boolean, paused = false): Record<string, boolean> {
  const online = useProbeStatus((st) => st.online);
  const probeKey = useMemo(
    () =>
      hosts
        .slice(0, PROBE_LIMIT)
        .map((h) => h.id)
        .sort()
        .join(","),
    [hosts],
  );
  const running = enabled && !paused && !!probeKey;

  useEffect(() => {
    if (!enabled) clearProbeStatus();
  }, [enabled]);

  useEffect(() => {
    if (!running) return;
    const ids = probeKey.split(",");
    const allowed = new Set(ids);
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
        // The list may be one group: hosts outside it keep their dots until they leave the vault.
        const { hosts: sshHosts, telnetHosts } = useVaultData.getState();
        const existing = new Set<string>(ids);
        for (const h of sshHosts) existing.add(h.id);
        for (const h of telnetHosts) existing.add(h.id);
        const next: Record<string, boolean> = {};
        for (const [id, up] of Object.entries(useProbeStatus.getState().online)) {
          if (existing.has(id)) next[id] = up;
        }
        for (const r of results) {
          if (allowed.has(r.id)) next[r.id] = r.online;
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

  return enabled ? online : NONE;
}
