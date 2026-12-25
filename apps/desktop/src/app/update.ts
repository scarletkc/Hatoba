import { useEffect } from "react";
import { create } from "zustand";
import { formatBytes, useT, type MessageKey, type Params } from "@/i18n";
import { api, toAppError } from "@/ipc/api";
import type { AppError, AppInfo, AvailableUpdate, LocalPrefs, UpdateCheck, UpdateProgress } from "@/ipc/types";
import { settleForUpdate, stopAsking } from "@/session/quit";
import { useApp } from "./store";

const RECHECK_MS = 24 * 60 * 60 * 1000;
/** How often the automatic check looks at the clock, so a failed check is tried again this soon. */
const TICK_MS = 60 * 60 * 1000;

export type Install = UpdateProgress | { kind: "starting" };

interface UpdateState {
  checking: boolean;
  /** The last check that succeeded. A later failure keeps it, so the title row's Update button stays. */
  result: UpdateCheck | null;
  checkedAt: number | null;
  error: AppError | null;
  /** A download for later counts too. */
  install: Install | null;
  /**
   * The install the user started. The update dialog shows it until they cancel it or close its error.
   * Once `handedOver`, the backend installs it whatever happens here, even when it has to download it again.
   */
  asked: { version: string; error: AppError | null; handedOver?: boolean } | null;
  /** The version that is downloaded and installs when the user quits. */
  waiting: string | null;
  /** A call while a check is running joins that check. */
  check(): Promise<void>;
  /** Installs the newest release. `version` is what the dialog names until a check has found it. */
  installUpdate(version: string): Promise<void>;
  /** A download goes on, for the next try. */
  cancelInstall(): void;
  /**
   * Downloads the release a check found, unless the user installs updates by hand. Nobody asked for
   * this download, so a failure only leaves the button to install it; the next check tries again.
   */
  downloadForQuit(): Promise<void>;
}

/** Whether Hatoba downloads a newer release by itself and installs it when the user quits. */
export function installsOnQuit({ info, prefs }: { info: AppInfo; prefs: LocalPrefs }): boolean {
  return info.installs_on_quit && prefs.auto_update_check && prefs.auto_update_install;
}

let running: Promise<void> | null = null;
let downloading: Promise<void> | null = null;
/** Counts what the user starts and cancels, so an install that was called off stops before the installer. */
let attempts = 0;

/** A call while a download runs joins it. */
function download(version: string): Promise<void> {
  downloading ??= (async () => {
    useUpdate.setState({ install: { kind: "starting" } });
    try {
      await api.update_download((install) => useUpdate.setState({ install }));
      useUpdate.setState({ waiting: version });
    } finally {
      useUpdate.setState({ install: null });
      downloading = null;
    }
  })();
  return downloading;
}

export const useUpdate = create<UpdateState>((set, get) => ({
  checking: false,
  result: null,
  checkedAt: null,
  error: null,
  install: null,
  asked: null,
  waiting: null,
  check: () => {
    running ??= (async () => {
      set({ checking: true, error: null });
      try {
        // The backend may have dropped a download that this answer replaces, so it's asked again.
        set({ result: await api.update_check(), checkedAt: Date.now(), waiting: null });
      } catch (e) {
        set({ error: toAppError(e) });
      } finally {
        set({ checking: false });
        running = null;
      }
      if (!get().error) void get().downloadForQuit();
    })();
    return running;
  },
  installUpdate: async (version) => {
    const { asked, checking, result } = get();
    if (asked && !asked.error) return;
    const attempt = ++attempts;
    const calledOff = () => attempt !== attempts;
    set({ asked: { version, error: null } });
    try {
      // Soon after a launch the first check may still run, or have failed.
      if (checking || !result?.update) await get().check();
      if (calledOff()) return;
      const update = get().result?.update;
      if (!update) {
        const { error } = get();
        if (error) throw error;
        // The release was withdrawn.
        set({ asked: null });
        return useApp.getState().openSettings(true, "about");
      }
      version = update.version;
      set({ asked: { version, error: null } });
      await download(version);
      if (calledOff()) return;
      // Only now, since files are still edited while the release downloads.
      const settled = await settleForUpdate();
      if (calledOff()) return;
      if (!settled) return set({ asked: null });
      set({ asked: { version, error: null, handedOver: true }, install: { kind: "installing" } });
      try {
        await api.update_install((install) => set({ install }));
      } finally {
        set({ install: null });
      }
      set({ asked: null });
    } catch (e) {
      if (calledOff()) console.warn("update not downloaded", e);
      else set({ asked: { version, error: toAppError(e) } });
    }
  },
  cancelInstall: () => {
    if (get().asked?.handedOver) return;
    attempts++;
    set({ asked: null });
  },
  downloadForQuit: async () => {
    const { result, checking, install, waiting } = get();
    const version = result?.update?.version;
    // A check that is running may find a newer release, and downloads what it finds.
    if (!version || version === waiting || checking || install || !installsOnQuit(useApp.getState())) return;
    await download(version).catch((e: unknown) => console.warn("update not downloaded", e));
  },
}));

/**
 * Installs the release a check found, or tries `version` again after its install failed, once the user
 * confirms what that ends. For a copy that a package manager installed, About says how to update it.
 */
export async function offerInstall(version = useUpdate.getState().result?.update?.version) {
  const app = useApp.getState();
  if (app.phase !== "unlocked" || !version) return;
  if (app.info.package_manager) return app.openSettings(true, "about");
  // The tray and the macOS menu bar are in reach while the dialog is open.
  if (useUpdate.getState().asked) return;
  // Also while Hatoba asks about quitting, or about hiding the window. The user now wants to update instead.
  stopAsking();
  try {
    const { confirmInstall } = await import("./UpdateDialog");
    if (await confirmInstall(version)) await useUpdate.getState().installUpdate(version);
  } catch (e) {
    console.error("update confirmation failed", e);
  }
}

export function useOfferedUpdate(): AvailableUpdate | null {
  return useUpdate((s) => s.result?.update ?? null);
}

/** What the title row and the menus call the offered update: once it is downloaded, only the restart is left. */
export function useUpdateLabel(): string | null {
  const t = useT();
  const version = useOfferedUpdate()?.version;
  const downloading = useUpdate((s) => s.install !== null && s.install.kind !== "installing");
  const downloaded = useUpdate((s) => s.waiting === version);
  if (!version) return null;
  return t(downloading ? "tray.updateDownloading" : downloaded ? "tray.updateRestart" : "tray.update", { version });
}

/** A download or an install runs, so the menus have nothing to start. */
export function useUpdateRunning(): boolean {
  return useUpdate((s) => s.install !== null);
}

/** A check, a download or an install runs. */
export function useUpdateBusy(): boolean {
  return useUpdate((s) => s.install !== null || s.checking);
}

export function progressText(t: (key: MessageKey, params?: Params) => string, install: Install | null): string {
  if (install?.kind === "installing") return t("settings.about.installing");
  if (install?.kind !== "downloading") return t("settings.about.preparing");
  const done = formatBytes(install.downloaded);
  return install.total
    ? t("settings.about.downloading", { done, total: formatBytes(install.total) })
    : t("settings.about.downloadingSize", { done });
}

let started = false;

/**
 * Checks again 24 hours after the last check that succeeded for as long as Hatoba runs, hidden in the
 * tray too.
 */
export function startAutoCheck() {
  if (started) return;
  started = true;
  autoCheck();
  // Hourly, against the wall clock: a timer does not count the time the computer sleeps.
  setInterval(autoCheck, TICK_MS);
}

function autoCheck() {
  if (!useApp.getState().prefs.auto_update_check) return;
  const { checkedAt, install, asked } = useUpdate.getState();
  // A newer release would replace the one that the user is installing, which can be waiting for an answer.
  if (install || (asked && !asked.error)) return;
  if (checkedAt === null || Date.now() - checkedAt >= RECHECK_MS) void useUpdate.getState().check();
}

export function useAutoUpdateCheck(unlocked: boolean) {
  const onQuit = useApp(installsOnQuit);
  useEffect(() => {
    if (unlocked) startAutoCheck();
  }, [unlocked]);
  // Turned on after a check found a release.
  useEffect(() => {
    if (unlocked && onQuit) void useUpdate.getState().downloadForQuit();
  }, [unlocked, onQuit]);
}
