import { useApp } from "@/app/store";
import { api, toAppError } from "@/ipc/api";
import type { AppError, FileEntry, FileStat } from "@/ipc/types";
import { onUploadDone } from "@/session/transfers";
import { parentPath } from "./paths";

const UPLOAD_BATCH_MS = 100;
const POLL_MS = 3000;
const MIN_SPIN_MS = 500;

type ReadKind = "open" | "refresh" | "retry" | "background" | "auto";

interface Listing {
  loading(value: boolean): void;
  refreshing(value: boolean): void;
  retrying(value: boolean): void;
  /** `previous` is the folder shown before, which equals `dir` when the same folder reloads. */
  listed(dir: string, entries: FileEntry[], previous: string | null): void;
  error(value: AppError | null): void;
}

interface Options {
  active?: boolean;
  editing?: boolean;
}

function createSpinner(onChange: (value: boolean) => void) {
  let active = false;
  let shown = false;
  let startedAt = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;

  return {
    start() {
      clearTimeout(timer);
      timer = undefined;
      active = true;
      shown = true;
      startedAt = Date.now();
      onChange(true);
    },
    stop() {
      if (!active) return;
      active = false;
      const remaining = MIN_SPIN_MS - (Date.now() - startedAt);
      if (remaining <= 0) {
        shown = false;
        onChange(false);
      } else {
        clearTimeout(timer);
        timer = setTimeout(() => {
          timer = undefined;
          shown = false;
          onChange(false);
        }, remaining);
      }
    },
    reset() {
      clearTimeout(timer);
      timer = undefined;
      active = false;
      if (shown) {
        shown = false;
        onChange(false);
      }
    },
    dispose() {
      clearTimeout(timer);
      timer = undefined;
      active = false;
      shown = false;
    },
  };
}

function windowHasFocus(): boolean {
  return document.hasFocus() && document.visibilityState !== "hidden";
}

export function browseDirectory(sessionId: string, view: Listing, options: Options = {}) {
  let cwd: string | null = null;
  // Retry belongs to the last folder the user asked for, even if the previous folder refreshes.
  let requested: string | null = null;
  let pending: { kind: ReadKind } | null = null;
  let retryOnUnlock = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let pollTimer: ReturnType<typeof setTimeout> | undefined;
  let statToken = 0;
  let statInFlight = false;
  let lastMtime: { dir: string; value: number } | null = null;
  let isActive = options.active ?? true;
  let isEditing = options.editing ?? false;
  let isFocused = windowHasFocus();
  let deferredAuto = false;
  let disposed = false;
  const dirty = new Set<string>();
  const refreshSpin = createSpinner(view.refreshing);
  const retrySpin = createSpinner(view.retrying);

  function canPoll() {
    return !disposed && isActive && isFocused && cwd !== null && useApp.getState().phase === "unlocked";
  }

  function clearPoll() {
    clearTimeout(pollTimer);
    pollTimer = undefined;
    statToken++;
    statInFlight = false;
  }

  function schedulePoll() {
    if (pollTimer !== undefined || pending || statInFlight || deferredAuto || !canPoll()) return;
    pollTimer = setTimeout(() => void poll(), POLL_MS);
  }

  function interrupt() {
    clearTimeout(timer);
    timer = undefined;
    clearPoll();
    // If navigation fails, the old folder still needs the refresh it lost.
    if (pending?.kind === "background" && cwd) dirty.add(cwd);
    if (pending?.kind === "refresh") refreshSpin.stop();
    if (pending?.kind === "retry") retrySpin.stop();
    pending = null;
  }

  function scheduleRefresh(batch = false) {
    if (pending || !cwd || !dirty.has(cwd) || useApp.getState().phase !== "unlocked") return;
    if (!batch) void read(cwd, "background");
    else timer ??= setTimeout(() => void read(cwd, "background"), UPLOAD_BATCH_MS);
  }

  function changed(dir: string, batch = false) {
    if (dir !== cwd && dir !== requested) return;
    dirty.add(dir);
    scheduleRefresh(batch);
  }

  function triggerAutoRefresh(knownMtime?: number) {
    if (!canPoll()) return;
    if (isEditing) {
      deferredAuto = true;
      return;
    }
    if (pending) return;
    deferredAuto = false;
    void read(cwd, "auto", knownMtime);
  }

  async function poll() {
    pollTimer = undefined;
    if (!canPoll() || pending || statInFlight) return;
    const dir = cwd;
    if (!dir) return;
    const token = ++statToken;
    statInFlight = true;
    let stat: FileStat | null = null;
    try {
      stat = await api.sftp_stat(sessionId, dir);
    } catch {
      // A check that fails leaves the list as it is.
    } finally {
      if (token === statToken) statInFlight = false;
    }
    if (token !== statToken || dir !== cwd || !canPoll()) return;
    if (stat?.modified != null) {
      if (lastMtime === null || lastMtime.dir !== dir || lastMtime.value !== stat.modified) {
        triggerAutoRefresh(stat.modified);
        return;
      }
    }
    schedulePoll();
  }

  async function read(path: string | null, kind: ReadKind = "open", knownMtime?: number) {
    interrupt();
    const foreground = kind === "open" || kind === "refresh" || kind === "retry";
    const request = { kind };
    pending = request;
    retryOnUnlock = false;
    deferredAuto = false;
    let dir: string | null = null;
    let lockedError = false;
    if (kind === "open" || kind === "refresh") retrySpin.reset();
    if (kind === "refresh") refreshSpin.start();
    if (kind === "retry") retrySpin.start();
    if (foreground) {
      view.loading(true);
      requested = path;
      // Keep the error message mounted while retrying so its Retry button stays visible and spins.
      if (kind !== "retry") view.error(null);
    }
    try {
      dir = path ?? (await api.sftp_home(sessionId));
      if (pending !== request) return;
      if (foreground) requested = dir;
      // An upload that finishes after the listing starts may be missing from its result.
      dirty.delete(dir);

      // Start stat before list so the baseline mtime precedes the listing without adding a round-trip.
      const statState: { done: boolean; value: FileStat | null } = {
        done: knownMtime !== undefined,
        value: null,
      };
      if (knownMtime === undefined) {
        const token = ++statToken;
        const target = dir;
        statInFlight = true;
        const onStat = (value: FileStat | null) => {
          statState.value = value;
          statState.done = true;
          if (token !== statToken) return;
          statInFlight = false;
          if (pending === request || target !== cwd || !canPoll()) return;
          if (value?.modified != null) {
            if (lastMtime === null || lastMtime.dir !== target || lastMtime.value !== value.modified) {
              triggerAutoRefresh(value.modified);
              return;
            }
          }
          schedulePoll();
        };
        void api.sftp_stat(sessionId, target).then(onStat, () => onStat(null));
      }

      const list = await api.sftp_list(sessionId, dir);
      if (pending !== request) return;
      if (knownMtime !== undefined) {
        lastMtime = { dir, value: knownMtime };
      } else if (statState.done && statState.value?.modified != null) {
        lastMtime = { dir, value: statState.value.modified };
      } else if (lastMtime?.dir !== dir) {
        lastMtime = null;
      }
      view.listed(dir, list, cwd);
      cwd = dir;
      if (requested === dir) view.error(null);
    } catch (e) {
      if (pending !== request) return;
      clearPoll();
      const error = toAppError(e);
      if (foreground) {
        view.error(error);
        retryOnUnlock = error.code === "locked";
      } else if (error.code === "locked") {
        lockedError = true;
        if (kind === "background" && dir) dirty.add(dir);
        if (kind === "auto") deferredAuto = true;
      }
    } finally {
      if (pending === request) {
        pending = null;
        if (foreground) view.loading(false);
        if (kind === "refresh") refreshSpin.stop();
        if (kind === "retry") retrySpin.stop();
        for (const entry of dirty) if (entry !== cwd) dirty.delete(entry);
        if (!lockedError) {
          scheduleRefresh();
          schedulePoll();
        }
      }
    }
  }

  function updateFocus(next: boolean) {
    if (next === isFocused) return;
    isFocused = next;
    if (!isFocused) {
      deferredAuto = false;
      clearPoll();
    } else if (isActive) {
      triggerAutoRefresh();
      schedulePoll();
    }
  }

  const onFocus = () => updateFocus(windowHasFocus());
  const onBlur = () => updateFocus(false);
  const onVisibility = () => updateFocus(windowHasFocus());
  window.addEventListener("focus", onFocus);
  window.addEventListener("blur", onBlur);
  document.addEventListener("visibilitychange", onVisibility);

  const offUpload = onUploadDone((sid, path) => {
    if (sid === sessionId) changed(parentPath(path), true);
  });
  const offLock = useApp.subscribe((state, prev) => {
    if (state.phase === prev.phase) return;
    if (state.phase !== "unlocked") {
      if (pending && (pending.kind === "open" || pending.kind === "refresh" || pending.kind === "retry")) {
        retryOnUnlock = true;
      }
      if (pending?.kind === "auto") deferredAuto = true;
      interrupt();
    } else if (retryOnUnlock) {
      void read(requested, "open");
    } else if (cwd && dirty.has(cwd)) {
      scheduleRefresh();
    } else if (deferredAuto) {
      triggerAutoRefresh();
      schedulePoll();
    } else {
      schedulePoll();
    }
  });
  void read(null, "open");

  return {
    open: (path: string) => void read(path, "open"),
    refresh: () => void read(cwd, "refresh"),
    retry: () => void read(requested, "retry"),
    changed,
    setActive(next: boolean) {
      if (next === isActive) return;
      isActive = next;
      if (!isActive) {
        deferredAuto = false;
        clearPoll();
      } else if (isFocused) {
        triggerAutoRefresh();
        schedulePoll();
      }
    },
    setEditing(next: boolean) {
      if (next === isEditing) return;
      isEditing = next;
      if (isEditing) return;
      if (deferredAuto && canPoll()) {
        deferredAuto = false;
        triggerAutoRefresh();
      } else {
        if (!isActive || !isFocused) deferredAuto = false;
        schedulePoll();
      }
    },
    dispose() {
      disposed = true;
      interrupt();
      refreshSpin.dispose();
      retrySpin.dispose();
      window.removeEventListener("focus", onFocus);
      window.removeEventListener("blur", onBlur);
      document.removeEventListener("visibilitychange", onVisibility);
      offLock();
      offUpload();
    },
  };
}
