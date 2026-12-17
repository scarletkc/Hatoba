import { useEffect, useMemo, useState } from "react";
import { useVaultData } from "@/app/data";
import { useApp } from "@/app/store";
import { api } from "@/ipc/api";
import type { AnyHostView } from "@/ipc/types";

export const PROBE_INTERVAL_MS = 60_000;
/** The list is ordered, so the top comes first. */
export const PROBE_LIMIT = 200;

export function useHostProbe(hosts: readonly AnyHostView[], enabled: boolean, active = true): Record<string, boolean> {
  const unlocked = useApp((st) => st.phase === "unlocked");
  const [probe, setProbe] = useState<Record<string, boolean>>({});
  const probeKey = useMemo(
    () =>
      hosts
        .slice(0, PROBE_LIMIT)
        .map((h) => h.id)
        .sort()
        .join(","),
    [hosts],
  );
  const canProbe = enabled && unlocked;
  const running = canProbe && active && !!probeKey;

  useEffect(() => {
    if (!canProbe) {
      setProbe((prev) => (Object.keys(prev).length === 0 ? prev : {}));
      return;
    }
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
        const { hosts: sshHosts, telnetHosts } = useVaultData.getState();
        const existing = new Set<string>(ids);
        for (const h of sshHosts) existing.add(h.id);
        for (const h of telnetHosts) existing.add(h.id);
        setProbe((prev) => {
          const next: Record<string, boolean> = {};
          for (const [id, online] of Object.entries(prev)) {
            if (existing.has(id)) next[id] = online;
          }
          for (const r of results) {
            if (allowed.has(r.id)) next[r.id] = r.online;
          }
          return next;
        });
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
  }, [probeKey, canProbe, running]);

  return probe;
}
