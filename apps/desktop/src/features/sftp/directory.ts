import { useApp } from "@/app/store";
import { api, toAppError } from "@/ipc/api";
import type { AppError, FileEntry } from "@/ipc/types";
import { onUploadDone } from "@/session/transfers";
import { parentPath } from "./paths";

const UPLOAD_BATCH_MS = 100;

interface Listing {
  loading(value: boolean): void;
  /** `previous` is the folder shown before, which equals `dir` when the same folder reloads. */
  listed(dir: string, entries: FileEntry[], previous: string | null): void;
  error(value: AppError | null): void;
}

export function browseDirectory(sessionId: string, view: Listing) {
  let cwd: string | null = null;
  // Retry belongs to the last folder the user asked for, even if the previous folder refreshes.
  let requested: string | null = null;
  let pending: { background: boolean } | null = null;
  let retryOnUnlock = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const dirty = new Set<string>();

  function interrupt() {
    clearTimeout(timer);
    timer = undefined;
    // If navigation fails, the old folder still needs the refresh it lost.
    if (pending?.background && cwd) dirty.add(cwd);
    pending = null;
  }

  function scheduleRefresh(batch = false) {
    if (pending || !cwd || !dirty.has(cwd) || useApp.getState().phase !== "unlocked") return;
    if (!batch) void read(cwd, true);
    else timer ??= setTimeout(() => void read(cwd, true), UPLOAD_BATCH_MS);
  }

  function changed(dir: string, batch = false) {
    if (dir !== cwd && dir !== requested) return;
    dirty.add(dir);
    scheduleRefresh(batch);
  }

  async function read(path: string | null, background = false) {
    interrupt();
    const request = { background };
    pending = request;
    retryOnUnlock = false;
    view.loading(true);
    if (!background) {
      requested = path;
      view.error(null);
    }
    try {
      const dir = path ?? (await api.sftp_home(sessionId));
      if (pending !== request) return;
      if (!background) requested = dir;
      // An upload that finishes after the listing starts may be missing from its result.
      dirty.delete(dir);
      const list = await api.sftp_list(sessionId, dir);
      if (pending !== request) return;
      view.listed(dir, list, cwd);
      cwd = dir;
      if (requested === dir) view.error(null);
    } catch (e) {
      if (pending !== request) return;
      const error = toAppError(e);
      if (!background || requested === cwd) {
        view.error(error);
        retryOnUnlock = error.code === "locked";
      }
    } finally {
      if (pending === request) {
        pending = null;
        view.loading(false);
        for (const dir of dirty) if (dir !== cwd) dirty.delete(dir);
        scheduleRefresh();
      }
    }
  }

  const offUpload = onUploadDone((sid, path) => {
    if (sid === sessionId) changed(parentPath(path), true);
  });
  const offLock = useApp.subscribe((state, prev) => {
    if (state.phase === prev.phase) return;
    if (state.phase !== "unlocked") {
      if (pending && !pending.background) retryOnUnlock = true;
      interrupt();
    } else if (retryOnUnlock) void read(requested);
    else scheduleRefresh();
  });
  void read(null);

  return {
    open: (path: string) => void read(path),
    refresh: () => void read(cwd),
    retry: () => void read(requested),
    changed,
    dispose() {
      interrupt();
      offLock();
      offUpload();
    },
  };
}
