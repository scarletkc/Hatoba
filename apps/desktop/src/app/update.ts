import { useEffect } from "react";
import { create } from "zustand";
import { toast } from "@hatoba/ui";
import { t } from "@/i18n";
import { api, toAppError } from "@/ipc/api";
import { openExternal } from "@/lib/external";
import type { AppError, AppInfo, AvailableUpdate, LocalPrefs, UpdateCheck, UpdateProgress } from "@/ipc/types";
import { useApp } from "./store";

const RECHECK_MS = 24 * 60 * 60 * 1000;
/** How often the automatic check looks at the clock, so a failed check is tried again this soon. */
const TICK_MS = 60 * 60 * 1000;

interface UpdateState {
  checking: boolean;
  /** The last check that succeeded. A later failure keeps it, so the Settings button's dot stays. */
  result: UpdateCheck | null;
  checkedAt: number | null;
  error: AppError | null;
  /** A download for later counts too. */
  install: UpdateProgress | { kind: "starting" } | null;
  installError: AppError | null;
  /** The version that is downloaded and installs when the user quits. */
  waiting: string | null;
  /** A call while a check is running joins that check. */
  check(): Promise<void>;
  installUpdate(): Promise<void>;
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

export const useUpdate = create<UpdateState>((set, get) => ({
  checking: false,
  result: null,
  checkedAt: null,
  error: null,
  install: null,
  installError: null,
  waiting: null,
  check: () => {
    running ??= (async () => {
      set({ checking: true, error: null, installError: null });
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
  installUpdate: async () => {
    if (get().install || get().checking) return;
    set({ install: { kind: "starting" }, installError: null });
    try {
      await api.update_install((install) => set({ install }));
    } catch (e) {
      set({ installError: toAppError(e) });
    } finally {
      set({ install: null });
    }
  },
  downloadForQuit: async () => {
    const { result, checking, install, waiting } = get();
    const version = result?.update?.version;
    // A check that is running may find a newer release, and downloads what it finds.
    if (!version || version === waiting || checking || install || !installsOnQuit(useApp.getState())) return;
    set({ install: { kind: "starting" } });
    try {
      await api.update_download((install) => set({ install }));
      set({ waiting: version });
    } catch (e) {
      console.warn("update not downloaded", e);
    } finally {
      set({ install: null });
    }
  },
}));

/**
 * Settings → About, and there the confirmation to install the release that a check found. For a copy
 * that a package manager installed, About says how to update it.
 */
export function offerInstall() {
  const app = useApp.getState();
  const update = useUpdate.getState().result?.update;
  if (app.phase !== "unlocked" || !update) return;
  app.openSettings(true, "about");
  if (app.info.package_manager) return;
  void import("@/features/settings/AboutPane")
    .then(({ confirmInstall }) => confirmInstall(t, update))
    .catch((e: unknown) => console.error("update confirmation failed", e));
}

export function useOfferedUpdate(): AvailableUpdate | null {
  return useUpdate((s) => s.result?.update ?? null);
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
  const { checkedAt, install } = useUpdate.getState();
  if (install) return;
  if (checkedAt === null || Date.now() - checkedAt >= RECHECK_MS) void useUpdate.getState().check();
}

let announced = false;

/**
 * The first unlock after an upgrade says which version runs, with a link to its release notes, so an
 * update that installed on quit doesn't go unnoticed. The backend answers once per version.
 */
export function announceUpgrade() {
  if (announced) return;
  announced = true;
  api
    .update_take_upgrade()
    .then((upgrade) => {
      if (!upgrade) return;
      toast(t("settings.about.upgraded", { version: upgrade.version }), "success", {
        action: {
          label: t("settings.about.upgradedNotes"),
          icon: "arrow-up-right",
          onClick: () => void openExternal(upgrade.release_url),
        },
      });
    })
    .catch((e: unknown) => console.warn("upgrade not announced", e));
}

export function useAutoUpdateCheck(unlocked: boolean) {
  const onQuit = useApp(installsOnQuit);
  useEffect(() => {
    if (!unlocked) return;
    startAutoCheck();
    announceUpgrade();
  }, [unlocked]);
  // Turned on after a check found a release.
  useEffect(() => {
    if (unlocked && onQuit) void useUpdate.getState().downloadForQuit();
  }, [unlocked, onQuit]);
}
