import { useEffect, useRef } from "react";
import { api } from "./api";
import type { EventMap } from "./types";

export interface BackendEventOptions {
  enabled?: boolean;
  onSubscribed?: (isActive: () => boolean) => void;
  /** Runs on cleanup only when `onSubscribed` fired for this subscription. */
  onUnsubscribed?: () => void;
}

/** Calls the latest `handler` without re-subscribing when it changes. */
export function useBackendEvent<K extends keyof EventMap>(
  event: K,
  handler: (payload: EventMap[K]) => void,
  options?: BackendEventOptions,
): void {
  const enabled = options?.enabled ?? true;
  const latest = useRef({ handler, onSubscribed: options?.onSubscribed, onUnsubscribed: options?.onUnsubscribed });
  latest.current = { handler, onSubscribed: options?.onSubscribed, onUnsubscribed: options?.onUnsubscribed };

  useEffect(() => {
    if (!enabled) return;
    let active = true;
    let subscribed = false;
    const sub = api.listen(event, (payload) => {
      if (active) latest.current.handler(payload);
    });
    void sub.then(
      () => {
        if (!active) return;
        subscribed = true;
        latest.current.onSubscribed?.(() => active);
      },
      () => {},
    );
    return () => {
      active = false;
      if (subscribed) latest.current.onUnsubscribed?.();
      void sub.then(
        (un) => un(),
        () => {},
      );
    };
  }, [event, enabled]);
}
