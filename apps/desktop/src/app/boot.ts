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
    } else useApp.setState({ phase: "locked" });
  } catch (e) {
    console.error("boot failed", e);
    applyPrefs(DEFAULT_PREFS);
    useApp.setState({ phase: "locked" });
  }
}

let locks = 0;

/** Called for each lock the window hears of, so an unlock still loading doesn't open over it. */
export function noteLocked() {
  locks++;
}

/**
 * Also loads the workspace's code, which an unlock started loading as it began. Throws a
 * `cancelled` error, and leaves the lock screen up, when the vault locked meanwhile.
 */
export async function enterUnlocked() {
  const locksBefore = locks;
  // A failure shows in its place, with a retry.
  const code = workspace.load().catch(() => {});
  const syncBefore = useApp.getState().sync;
  const sync = api
    .sync_status()
    .then((status) => {
      // A live `sync://status` event that arrived while this call was in flight is newer.
      if (useApp.getState().sync === syncBefore) useApp.getState().setSync(status);
    })
    .catch(() => {});
  await Promise.all([useVaultData.getState().reload(), sync, code]);
  // The status covers a lock no listener heard: after a reload, boot runs before the app listens.
  const vault = await useApp
    .getState()
    .refreshVault()
    .catch(() => null);
  if (locks !== locksBefore || (vault && vault.state !== "unlocked")) {
    useApp.setState({ phase: "locked" });
    throw appError("cancelled", "the vault locked while the workspace loaded");
  }
  useApp.setState({ phase: "unlocked" });
}
