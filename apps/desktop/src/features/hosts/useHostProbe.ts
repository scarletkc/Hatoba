import { useEffect, useMemo, useState } from "react";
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
  const canProbe = enabled && unlocked && !!probeKey;
  const running = canProbe && active;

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
        setProbe((prev) => {
          const next: Record<string, boolean> = {};
          for (const id of ids) {
            if (id in prev) next[id] = prev[id];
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
