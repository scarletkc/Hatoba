import { useEffect, useRef } from "react";

/** Runs on the user's typing, clicking or scrolling in the window, at most once in `everyMs`. */
export function useActivity(enabled: boolean, everyMs: number, run: () => void) {
  const last = useRef(0);
  const latest = useRef(run);
  useEffect(() => {
    latest.current = run;
  });
  useEffect(() => {
    if (!enabled) return;
    const active = () => {
      const now = Date.now();
      if (now - last.current < everyMs) return;
      last.current = now;
      latest.current();
    };
    window.addEventListener("keydown", active, true);
    window.addEventListener("mousedown", active, true);
    window.addEventListener("wheel", active, { capture: true, passive: true });
    return () => {
      window.removeEventListener("keydown", active, true);
      window.removeEventListener("mousedown", active, true);
      window.removeEventListener("wheel", active, true);
    };
  }, [enabled, everyMs]);
}
