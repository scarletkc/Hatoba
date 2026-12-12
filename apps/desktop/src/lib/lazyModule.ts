import { useEffect, useState, useSyncExternalStore } from "react";

/**
 * Code loaded with a dynamic import, which a component renders once it is there instead of
 * suspending: a suspended mount would show nothing for a frame and drop the focus.
 */
export interface LazyModule<M> {
  /** Shares the import under way. After a failure the next call imports again. */
  load(): Promise<M>;
  /** Starts the import ahead of use. A failure is left to the next `load`. */
  preload(): void;
  current(): M | null;
  subscribe(listener: () => void): () => void;
}

export function lazyModule<M>(importer: () => Promise<M>): LazyModule<M> {
  let loaded: M | null = null;
  let pending: Promise<M> | null = null;
  const listeners = new Set<() => void>();
  const load = () => {
    if (loaded) return Promise.resolve(loaded);
    pending ??= importer().then(
      (module) => {
        loaded = module;
        pending = null;
        listeners.forEach((listener) => listener());
        return module;
      },
      (e: unknown) => {
        pending = null;
        throw e;
      },
    );
    return pending;
  };
  return {
    load,
    preload: () => void load().catch(() => {}),
    current: () => loaded,
    subscribe: (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  };
}

/**
 * Loads the module while `needed`. A failed load waits for `retry`, and is tried again on its own
 * the next time the module is needed.
 */
export function useLazyModule<M>(lazy: LazyModule<M>, needed: boolean) {
  const module = useSyncExternalStore(lazy.subscribe, lazy.current);
  const [failed, setFailed] = useState(false);
  if (failed && !needed) setFailed(false);

  useEffect(() => {
    if (!needed || module || failed) return;
    let live = true;
    lazy.load().catch((e: unknown) => {
      console.error("loading a part of the app failed", e);
      if (live) setFailed(true);
    });
    return () => {
      live = false;
    };
  }, [lazy, needed, module, failed]);

  return { module, failed: failed && needed && !module, retry: () => setFailed(false) };
}
