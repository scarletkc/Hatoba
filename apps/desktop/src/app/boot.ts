import { api, appError, toAppError } from "@/ipc/api";
import { applyZoom } from "@/lib/zoom";
import { applyPrefs, DEFAULT_PREFS, useApp } from "./store";
import { useVaultData } from "./data";
import { onboarding, workspace } from "./parts";

export async function boot() {
  const root = document.documentElement;
  try {
    const [info, rawPrefs, vault] = await Promise.all([
      api.app_info().then((info) => {
        root.dataset.platform = info.platform;
        if (info.mica) root.dataset.material = "mica";
        useApp.setState({ info });
        return info;
      }),
      api.prefs_get(),
      useApp.getState().refreshVault(),
    ]);
    const prefs = { ...DEFAULT_PREFS, ...rawPrefs };
    useApp.setState({ prefs });
    applyPrefs(prefs);

    const pending: Promise<unknown>[] = [];
    if (info.platform === "linux") {
      pending.push(
        api
          .window_floating()
          .then((floating) => useApp.setState({ floating }))
          .catch(() => useApp.setState({ floating: false })),
      );
    }
    // The window opened at this zoom already; use what Rust applied on macOS/Windows, and still
    // query on Linux (where a hidden Wayland window has no monitor to clamp against) or when no
    // startup zoom was recorded.
    if (info.zoom && info.platform !== "linux") {
      useApp.setState({ zoom: info.zoom });
      applyZoom(info.zoom.zoom);
    } else {
      pending.push(
        api
          .window_zoom(prefs.ui_zoom)
          .then((zoom) => {
            if (zoom) {
              useApp.setState({ zoom });
              applyZoom(zoom.zoom);
            }
          })
          .catch(() => {}),
      );
    }
    if (pending.length > 0) await Promise.all(pending);

    if (vault.state === "unlocked")
      await enterUnlocked().catch((e: unknown) => {
        if (toAppError(e).code !== "cancelled") throw e;
      });
    else if (vault.state === "uninitialized") {
      // A failure shows in its place, with a retry.
      await onboarding.load().catch(() => {});
      useApp.setState({ phase: "onboarding" });
    } else {
      useApp.setState({ phase: "locked" });
      // Files that a reload left in editing hold back quitting, and only the workspace asks about them.
      void api
        .sftp_edit_list()
        .then((edits) => edits.length > 0 && workspace.preload())
        .catch(() => {});
    }
  } catch (e) {
    console.error("boot failed", e);
    // The store has the prefs read before the failure, or the defaults when their own read failed.
    applyPrefs(useApp.getState().prefs);
    useApp.setState({ phase: "locked" });
  }
}

let locks = 0;
let lockListeners = 0;
let lockListenerGaps = 0;
let unlockRuns = 0;

/** Called for each lock the window hears of, so an unlock still loading doesn't open over it. */
export function noteLocked() {
  locks++;
  unlockRuns++;
}

/**
 * Registers an active `vault://locked` listener. `enterUnlocked` only skips blocking on
 * `vault_status` when at least one listener stays continuously subscribed across the transition.
 */
export function addLockListener() {
  lockListeners++;
}

export function removeLockListener() {
  if (lockListeners > 0) lockListeners--;
  if (lockListeners === 0) lockListenerGaps++;
}

/**
 * Also loads the workspace's code, which an unlock started loading as it began. Throws a
 * `cancelled` error, and leaves the lock screen up, when the vault locked meanwhile.
 */
export async function enterUnlocked() {
  const run = ++unlockRuns;
  const locksBefore = locks;
  const hadLockListener = lockListeners > 0;
  const listenerGapsBefore = lockListenerGaps;
  // A failure shows in its place, with a retry.
  const code = workspace.load().catch(() => {});
  await Promise.all([useVaultData.getState().reload(), code]);
  if (locks !== locksBefore) {
    useApp.setState({ phase: "locked" });
    throw appError("cancelled", "the vault locked while the workspace loaded");
  }
  const continuouslyListening = hadLockListener && lockListeners > 0 && lockListenerGaps === listenerGapsBefore;
  if (!continuouslyListening) {
    // The status covers a lock no listener heard: during boot/reload, before subscribing, or across a gap.
    const vault = await useApp
      .getState()
      .refreshVault()
      .catch(() => null);
    if (locks !== locksBefore || (vault && vault.state !== "unlocked")) {
      useApp.setState({ phase: "locked" });
      throw appError("cancelled", "the vault locked while the workspace loaded");
    }
  } else {
    void useApp
      .getState()
      .refreshVault()
      .then((vault) => {
        // Correct the UI if a lock was missed, without affecting a newer unlock.
        if (run === unlockRuns && locks === locksBefore && vault.state !== "unlocked") {
          useApp.setState({ phase: "locked" });
        }
      })
      .catch(() => {});
  }
  useApp.setState({ phase: "unlocked" });
  // Sync status only populates the sidebar footer and sync page; read it after unlocking so it
  // neither contends with `workspace_snapshot` on the vault lock nor delays the first frame.
  const syncBefore = useApp.getState().sync;
  void api
    .sync_status()
    .then((status) => {
      // Drop the read if a lock, a newer unlock, or a live `sync://status` event happened in flight.
      if (
        run === unlockRuns &&
        locks === locksBefore &&
        useApp.getState().phase === "unlocked" &&
        useApp.getState().sync === syncBefore
      ) {
        useApp.getState().setSync(status);
      }
    })
    .catch(() => {});
}
