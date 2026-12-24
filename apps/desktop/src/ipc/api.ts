import type { Channel } from "@tauri-apps/api/core";
import type { commands } from "./bindings";
import type { AppError, ErrorCode, EventMap, TermFrame } from "./types";

export type FrameHandler = (frame: Uint8Array) => void;
export type Unlisten = () => void;

type Commands = typeof commands;

type SnakeCase<S extends string, Done extends string = ""> = S extends `${infer C}${infer Rest}`
  ? SnakeCase<Rest, `${Done}${C extends Lowercase<C> ? C : `_${Lowercase<C>}`}`>
  : Done;

type Param<P> = P extends Channel<infer T> ? ([T] extends [TermFrame] ? FrameHandler : (message: T) => void) : P;

type Resolves<R> = R extends Promise<infer T> ? Promise<[T] extends [null] ? void : T> : never;

type Method<F> = F extends (...args: infer A) => infer R
  ? (...args: { [I in keyof A]: Param<A[I]> }) => Resolves<R>
  : never;

export type HatobaApi = { [K in keyof Commands as SnakeCase<K & string>]: Method<Commands[K]> } & {
  listen<K extends keyof EventMap>(event: K, handler: (payload: EventMap[K]) => void): Promise<Unlisten>;
};

export function isTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export function isAppError(e: unknown): e is AppError {
  return typeof e === "object" && e !== null && "code" in e && "detail" in e;
}

/** The fields `fields` leaves out are null, as in every error Rust sends. */
export function appError(
  code: ErrorCode,
  detail: string,
  fields: Partial<Omit<AppError, "code" | "detail">> = {},
): AppError {
  return {
    code,
    detail,
    retry_at: null,
    field: null,
    ssh_kind: null,
    host: null,
    port: null,
    key_kind: null,
    permission: null,
    cf_code: null,
    http_status: null,
    ai_cause: null,
    attempts_left: null,
    ...fields,
  };
}

export function toAppError(e: unknown): AppError {
  if (isAppError(e)) return e;
  return appError("internal", e instanceof Error ? e.message : String(e));
}

/**
 * Commands whose last call wins. The backend runs them off the main thread, where two calls can
 * finish in either order, so each call starts only once the previous call has settled. None is
 * dropped: most take a partial patch, and a dropped call would lose its fields.
 */
const IN_CALL_ORDER = {
  settings_save: true,
  prefs_save: true,
  ai_settings_save: true,
  hosts_arrange: true,
  hosts_set_favorite: true,
  host_set_show_stats: true,
  dashboard_set_shown: true,
  command_history_add: true,
  host_save: true,
  telnet_host_save: true,
  serial_host_save: true,
  serial_host_set_port: true,
  group_save: true,
  forward_save: true,
  proxy_save: true,
  key_rename: true,
  sync_set_auto: true,
  pin_set_persist: true,
  window_zoom: true,
} satisfies Partial<Record<keyof HatobaApi, true>>;

/** Runs each call after the previous one has settled; every caller gets its own result or error. */
export function serialQueue(): <T>(call: () => Promise<T>) => Promise<T> {
  let tail: Promise<unknown> = Promise.resolve();
  return (call) => {
    const result = tail.then(call);
    tail = result.catch(() => undefined);
    return result;
  };
}

const queues = new Map<string, ReturnType<typeof serialQueue>>();

function queueFor(command: string): ReturnType<typeof serialQueue> | null {
  if (!Object.hasOwn(IN_CALL_ORDER, command)) return null;
  let queue = queues.get(command);
  if (!queue) {
    queue = serialQueue();
    queues.set(command, queue);
  }
  return queue;
}

let impl: Promise<HatobaApi> | null = null;

/** Cached promise so concurrent first calls share one backend instance. */
function load(): Promise<HatobaApi> {
  if (isTauri()) {
    impl ??= import("./tauri").then((m) => m.createTauriApi());
    return impl;
  }
  // Keep the browser mock and its built-in skill markdowns out of desktop production builds.
  if (import.meta.env.DEV || import.meta.env.MODE === "demo") {
    impl ??= import("./mock").then((m) => m.createMockApi());
    return impl;
  }
  throw appError("internal", "Tauri IPC is unavailable outside the desktop app; use dev or demo mode in a browser.");
}

/** Calls are forwarded lazily so the Tauri or mock implementation is chosen at runtime. */
export const api: HatobaApi = new Proxy({} as HatobaApi, {
  get(_target, prop: string) {
    return (...args: unknown[]) => {
      const call = async () => {
        const backend = await load();
        const fn = (backend as unknown as Record<string, (...a: unknown[]) => Promise<unknown>>)[prop];
        if (typeof fn !== "function") throw toAppError(new Error(`unknown command ${prop}`));
        try {
          return await fn.apply(backend, args);
        } catch (e) {
          throw toAppError(e);
        }
      };
      const queue = queueFor(prop);
      return queue ? queue(call) : call();
    };
  },
});
