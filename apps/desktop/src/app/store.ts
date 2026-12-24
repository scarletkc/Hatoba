import { create } from "zustand";
import { api } from "@/ipc/api";
import {
  isSerialHost,
  isSshHost,
  type AnyHostView,
  type AppInfo,
  type LocalPrefs,
  type QuickTarget,
  type SyncStatus,
  type VaultLockedEvent,
  type VaultStatus,
  type ZoomView,
} from "@/ipc/types";
import { detectLocale, setLocale, type Locale } from "@/i18n";
import type { HostDraft } from "@/lib/hostDraft";
import { setWindowTheme } from "@/lib/native";
import { applyZoom } from "@/lib/zoom";
import { DEFAULT_PREFS } from "./defaultPrefs";

interface EditedHost {
  hostId: string | null;
  groupId: string | null;
  back: string | null;
  draft?: HostDraft;
}

export type Page =
  | { kind: "hosts"; group: string | null }
  | ({ kind: "host-edit"; prefill?: QuickTarget } & EditedHost)
  | ({ kind: "telnet-edit" } & EditedHost)
  | ({ kind: "serial-edit" } & EditedHost)
  | { kind: "keys" }
  | { kind: "snippets" }
  | { kind: "sync" }
  | { kind: "forwards"; hostId: string | null };

/** The page that edits a host of its kind. */
export function hostEditPage(host: AnyHostView): "host-edit" | "telnet-edit" | "serial-edit" {
  return isSshHost(host) ? "host-edit" : isSerialHost(host) ? "serial-edit" : "telnet-edit";
}

export type Phase = "boot" | "onboarding" | "locked" | "unlocked";

export type SettingsTab = "general" | "appearance" | "terminal" | "proxies" | "security" | "ai" | "about";
/** `provider`: the ID of the provider whose form opens. */
export type SettingsSection = "memory" | { provider: string };

export { DEFAULT_PREFS };

interface AppState {
  phase: Phase;
  info: AppInfo;
  floating: boolean;
  prefs: LocalPrefs;
  zoom: ZoomView;
  vault: VaultStatus | null;
  lockReason: VaultLockedEvent["reason"] | null;
  sync: SyncStatus | null;
  page: Page;
  settingsOpen: boolean;
  /** The tab the settings window opens on or switches to; null keeps the last one. The window clears it once taken. */
  settingsTab: SettingsTab | null;
  settingsSection: SettingsSection | null;
  searchFocusTick: number;
  searchFocusText: string | null;
  syncTick: number;

  navigate(page: Page): void;
  setPrefs(prefs: LocalPrefs, opts?: { rollback?: boolean }): Promise<void>;
  reconcilePrefs(patch: Partial<LocalPrefs>): void;
  setZoom(percent: number): Promise<ZoomView>;
  refreshVault(): Promise<VaultStatus>;
  setSync(status: SyncStatus): void;
  setPhase(phase: Phase): void;
  openSettings(open: boolean, tab?: SettingsTab, section?: SettingsSection): void;
  focusSearch(text?: string): void;
  refreshSynced(): void;
  lock(): Promise<void>;
}

let vaultReads = 0;
let prefsSeq = 0;
let prefsInFlight = 0;
let committedPrefs: LocalPrefs | null = null;
let reconciledPatch: Partial<LocalPrefs> = {};
let lastPrefsSave: Promise<unknown> = Promise.resolve();
let zoomSeq = 0;
let pendingZoomTarget: number | null = null;

/** Settles once the last prefs save has, whether or not it failed. */
export function prefsSaved(): Promise<void> {
  return lastPrefsSave.then(
    () => {},
    () => {},
  );
}

/** The zoom level currently requested (including an in-flight `window_zoom`), or the applied zoom. */
export function currentZoomTarget(): number {
  return pendingZoomTarget ?? useApp.getState().zoom.zoom;
}

/** Applies a backend-pushed `window://zoom` update and keeps the pending target in sync. */
export function applyExternalZoom(zoom: ZoomView) {
  zoomSeq++;
  pendingZoomTarget = null;
  useApp.setState({ zoom });
  applyZoom(zoom.zoom);
}

export const useApp = create<AppState>((set, get) => ({
  phase: "boot",
  info: {
    version: "0.0.0",
    platform: "web",
    mica: false,
    local_user: "",
    device_name: "",
    package_manager: null,
    installs_on_quit: false,
    zoom: null,
  },
  floating: false,
  prefs: DEFAULT_PREFS,
  zoom: { zoom: 100, max: 200 },
  vault: null,
  lockReason: null,
  sync: null,
  page: { kind: "hosts", group: null },
  settingsOpen: false,
  settingsTab: null,
  settingsSection: null,
  searchFocusTick: 0,
  searchFocusText: null,
  syncTick: 0,

  navigate: (page) => set({ page }),
  setPrefs: async (prefs, opts) => {
    const rollback = opts?.rollback ?? true;
    if (prefsInFlight === 0) {
      committedPrefs = get().prefs;
      reconciledPatch = {};
    }
    const mine = ++prefsSeq;
    prefsInFlight++;
    set({ prefs });
    applyPrefs(prefs);
    const save = api.prefs_save(prefs);
    lastPrefsSave = save;
    try {
      await save;
      committedPrefs = { ...prefs, ...reconciledPatch };
    } catch (e) {
      if (rollback && mine === prefsSeq && committedPrefs) {
        set({ prefs: committedPrefs });
        applyPrefs(committedPrefs);
      }
      throw e;
    } finally {
      prefsInFlight--;
      if (prefsInFlight === 0) {
        committedPrefs = null;
        reconciledPatch = {};
      }
    }
  },
  reconcilePrefs: (patch) => {
    const next = { ...get().prefs, ...patch };
    set({ prefs: next });
    applyPrefs(next);
    if (prefsInFlight > 0) {
      reconciledPatch = { ...reconciledPatch, ...patch };
      if (committedPrefs) committedPrefs = { ...committedPrefs, ...patch };
      // A prefs_save in flight carried pre-deletion values and may overwrite disk after the backend
      // cleared them. Saves run in call order, so once the last one settles, whether it failed or not,
      // re-persist the reconciled prefs, without rolling back.
      const mine = prefsSeq;
      const persist = () => {
        if (mine !== prefsSeq) return;
        void api.prefs_save(get().prefs).catch(() => {});
      };
      void lastPrefsSave.then(persist, persist);
    }
  },
  setZoom: async (percent) => {
    const mine = ++zoomSeq;
    pendingZoomTarget = percent;
    try {
      const zoom = await api.window_zoom(percent);
      if (mine !== zoomSeq) return get().zoom;
      pendingZoomTarget = null;
      set({ zoom });
      applyZoom(zoom.zoom);
      // The window already shows this zoom, so a failed save keeps it rather than rolling the pref back.
      if (zoom.zoom !== get().prefs.ui_zoom)
        await get().setPrefs({ ...get().prefs, ui_zoom: zoom.zoom }, { rollback: false });
      return zoom;
    } catch (e) {
      if (mine === zoomSeq) pendingZoomTarget = null;
      throw e;
    }
  },
  refreshVault: async () => {
    // Status reads run off the main thread and can finish out of order; keep the latest one asked for.
    const mine = ++vaultReads;
    const vault = await api.vault_status();
    if (mine === vaultReads) set({ vault });
    return vault;
  },
  setSync: (sync) => set({ sync }),
  setPhase: (phase) => set({ phase }),
  openSettings: (settingsOpen, tab, section) =>
    set({ settingsOpen, settingsTab: tab ?? null, settingsSection: section ?? null }),
  focusSearch: (text) => set((s) => ({ searchFocusTick: s.searchFocusTick + 1, searchFocusText: text ?? null })),
  refreshSynced: () => set((s) => ({ syncTick: s.syncTick + 1 })),
  // `vault://locked` shows the lock screen. The command returns seconds later, once the MCP servers stopped,
  // and the user may have unlocked again by then.
  lock: () => api.vault_lock(),
}));

export function resolveLocale(prefs: LocalPrefs): Locale {
  return prefs.language === "system" ? detectLocale() : prefs.language;
}

const hasMatchMedia = typeof window !== "undefined" && typeof window.matchMedia === "function";
const darkQuery = hasMatchMedia ? window.matchMedia("(prefers-color-scheme: dark)") : null;
const reducedMotionQuery = hasMatchMedia ? window.matchMedia("(prefers-reduced-motion: reduce)") : null;

export function applyPrefs(prefs: LocalPrefs) {
  const root = document.documentElement;
  const dark = prefs.appearance === "dark" || (prefs.appearance === "system" && !!darkQuery?.matches);
  const theme = dark ? "dark" : "light";
  if (root.dataset.theme !== theme) {
    // Every color changes at once: controls fading on their own (base.css) would trail the page.
    root.dataset.themeSwitch = "";
    root.dataset.theme = theme;
    void document.body?.offsetHeight;
    delete root.dataset.themeSwitch;
  }
  // Mica follows the window's theme, not the page's: a dark page on a light system would sit on light Mica.
  if (root.dataset.material === "mica") void setWindowTheme(prefs.appearance === "system" ? null : theme);
  root.dataset.density = prefs.density;
  // The styles read this attribute, not the media query, which a setting can't turn off.
  const reduceMotion =
    prefs.reduce_motion === "on" || (prefs.reduce_motion === "system" && !!reducedMotionQuery?.matches);
  if (reduceMotion) root.dataset.motion = "reduce";
  else delete root.dataset.motion;
  setLocale(resolveLocale(prefs));
}

for (const query of [darkQuery, reducedMotionQuery])
  query?.addEventListener("change", () => applyPrefs(useApp.getState().prefs));

export function isDarkTheme(): boolean {
  return document.documentElement.dataset.theme === "dark";
}
