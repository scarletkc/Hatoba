import { api, appError, toAppError } from "@/ipc/api";
import { applyZoom } from "@/lib/zoom";
import { applyPrefs, DEFAULT_PREFS, useApp } from "./store";
import { useVaultData } from "./data";
import { onboarding, workspace } from "./parts";

export async function boot() {
  const root = document.documentElement;
  try {
    const info = await api.app_info();
    root.dataset.platform = info.platform;
    if (info.mica) root.dataset.material = "mica";
    useApp.setState({ info });
    if (info.platform === "linux") useApp.setState({ floating: await api.window_floating().catch(() => false) });

    const prefs = { ...DEFAULT_PREFS, ...(await api.prefs_get()) };
    useApp.setState({ prefs });
    applyPrefs(prefs);
    // The window opened at this zoom already; this learns what the screen allowed, and keeps the
    // preference as it is for a larger screen.
    const zoom = await api.window_zoom(prefs.ui_zoom).catch(() => null);
    if (zoom) {
      useApp.setState({ zoom });
      applyZoom(zoom.zoom);
    }

    const vault = await useApp.getState().refreshVault();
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
  await useVaultData.getState().reload();
  try {
    useApp.getState().setSync(await api.sync_status());
  } catch {
    /* sync status is optional */
  }
  await code;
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
