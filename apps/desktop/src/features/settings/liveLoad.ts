import { useEffect, type DependencyList, type RefObject } from "react";

/**
 * Runs `load` after mounting and again when `deps` change. `liveRef` is false once the component unmounts, so a load
 * that finishes after that leaves the state alone.
 */
export function useLiveLoad(liveRef: RefObject<boolean>, load: () => Promise<void>, deps: DependencyList) {
  useEffect(() => {
    liveRef.current = true;
    void load();
    return () => {
      liveRef.current = false;
    };
    // The caller names what `load` reads.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, deps);
}
