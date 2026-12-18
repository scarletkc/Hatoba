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
import { DEFAULT_PREFS } from "./defaultPrefs";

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
  setPrefs(prefs: LocalPrefs): Promise<void>;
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
  setPrefs: async (prefs) => {
    set({ prefs });
    applyPrefs(prefs);
    await api.prefs_save(prefs);
  },
  setZoom: async (percent) => {
    const zoom = await api.window_zoom(percent);
    set({ zoom });
    applyZoom(zoom.zoom);
    if (zoom.zoom !== get().prefs.ui_zoom) await get().setPrefs({ ...get().prefs, ui_zoom: zoom.zoom });
    return zoom;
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

const darkQuery = typeof window !== "undefined" ? window.matchMedia("(prefers-color-scheme: dark)") : null;
const reducedMotionQuery = typeof window !== "undefined" ? window.matchMedia("(prefers-reduced-motion: reduce)") : null;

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
