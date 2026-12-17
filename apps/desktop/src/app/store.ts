import { create } from "zustand";
import { api } from "@/ipc/api";
import type {
  AppInfo,
  LocalPrefs,
  QuickTarget,
  SyncStatus,
  VaultLockedEvent,
  VaultStatus,
  ZoomView,
} from "@/ipc/types";
import { detectLocale, setLocale, type Locale } from "@/i18n";
import type { HostDraft } from "@/lib/hostDraft";
import { setWindowTheme } from "@/lib/native";
import { applyZoom } from "@/lib/zoom";

export type Page =
  | { kind: "hosts"; group: string | null }
  | {
      kind: "host-edit";
      hostId: string | null;
      groupId: string | null;
      back: string | null;
      prefill?: QuickTarget;
      draft?: HostDraft;
    }
  | {
      kind: "telnet-edit";
      hostId: string | null;
      groupId: string | null;
      back: string | null;
      draft?: HostDraft;
    }
  | { kind: "keys" }
  | { kind: "sync" }
  | { kind: "forwards"; hostId: string | null };

export type Phase = "boot" | "onboarding" | "locked" | "unlocked";

export type SettingsTab = "general" | "appearance" | "terminal" | "proxies" | "security" | "ai" | "about";
export type SettingsSection = "memory";

export const DEFAULT_PREFS: LocalPrefs = {
  language: "system",
  appearance: "system",
  density: "regular",
  ui_zoom: 100,
  host_probe: true,
  auto_update_check: true,
  ai_permission_mode: "manual",
  ai_bypass_confirmed: false,
  ai_notifications: true,
  ai_panel_open: false,
  ai_panel_width: 380,
  sidebar_width: 200,
  sidebar_collapsed: false,
  default_proxy_id: null,
  app_proxy_id: null,
  auto_lock_minutes: 15,
  lock_on_sleep: true,
  lock_disconnects_sessions: false,
  clipboard_clear_secs: 90,
  hosts_view: "list",
  hosts_sort: "recent",
  hosts_stats: false,
  dashboard_hidden_columns: [],
  dashboard_interval_secs: 3,
  dashboard_cpu_alert: 90,
  dashboard_mem_alert: 90,
  dashboard_disk_alert: 90,
  close_action: "ask",
  local_shell: null,
  sftp_editor: null,
};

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
      // An in-flight prefs_save carried pre-deletion values and may overwrite disk after the backend
      // cleared them; re-persist the reconciled prefs if that save succeeds, without rolling back.
      const prev = lastPrefsSave;
      const mine = prefsSeq;
      void prev.then(
        () => {
          if (mine !== prefsSeq) return;
          void api.prefs_save(get().prefs).catch(() => {});
        },
        () => {},
      );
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
      if (zoom.zoom !== get().prefs.ui_zoom) await get().setPrefs({ ...get().prefs, ui_zoom: zoom.zoom });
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
  lock: async () => {
    await api.vault_lock();
    set({ phase: "locked", lockReason: "manual", settingsOpen: false });
  },
}));

export function resolveLocale(prefs: LocalPrefs): Locale {
  return prefs.language === "system" ? detectLocale() : prefs.language;
}

const darkQuery =
  typeof window !== "undefined" && typeof window.matchMedia === "function"
    ? window.matchMedia("(prefers-color-scheme: dark)")
    : null;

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
  setLocale(resolveLocale(prefs));
}

darkQuery?.addEventListener("change", () => applyPrefs(useApp.getState().prefs));

export function isDarkTheme(): boolean {
  return document.documentElement.dataset.theme === "dark";
}
