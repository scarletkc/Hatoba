import type { ITerminalOptions, ITheme } from "@xterm/xterm";
import { create } from "zustand";
import { isDarkTheme, useApp } from "@/app/store";
import { api } from "@/ipc/api";
import type { TerminalSettings } from "@/ipc/types";
import { defaultRightClick, defaultTerminalFont, type Platform } from "@/lib/platform";
import { DEFAULT_SCHEME, schemeFor, type TermMode, type TermScheme } from "./schemes";

export const FONT_SIZE_MIN = 10;
export const FONT_SIZE_MAX = 24;

export function defaultTerminalSettings(platform: Platform): TerminalSettings {
  return {
    font_family: defaultTerminalFont(platform),
    font_size: 13,
    theme: "dark",
    dark_scheme: null,
    light_scheme: null,
    cursor_style: "block",
    scrollback: 10_000,
    right_click: defaultRightClick(platform),
    confirm_multiline_paste: true,
    suggest_commands: true,
  };
}

interface TermSettingsState {
  settings: TerminalSettings;
  appearanceTick: number;
  reload(): Promise<void>;
}

let termEdits = 0;
let termSaving = 0;
let termReloadWaiting = false;
let termReads = 0;

/** Records a local terminal-settings edit so an in-flight read cannot overwrite it. */
export function noteTermEdit() {
  termEdits++;
}

export function beginTermSave() {
  termSaving++;
}

export function endTermSave(failed = false) {
  if (failed) termReloadWaiting = true;
  termSaving = Math.max(0, termSaving - 1);
  if (termSaving === 0 && termReloadWaiting) void useTermSettings.getState().reload();
}

export const useTermSettings = create<TermSettingsState>((set, get) => ({
  settings: defaultTerminalSettings(useApp.getState().info.platform),
  appearanceTick: 0,
  reload: async () => {
    if (termSaving > 0) {
      termReloadWaiting = true;
      return;
    }
    termReloadWaiting = false;
    const edits = termEdits;
    const read = ++termReads;
    try {
      const { terminal } = await api.settings_get();
      if (read !== termReads) return;
      if (edits !== termEdits) {
        if (termSaving > 0) termReloadWaiting = true;
        else void get().reload();
        return;
      }
      const settings = { ...defaultTerminalSettings(useApp.getState().info.platform), ...terminal };
      // A new object with the same settings would set every open terminal's options again.
      if (JSON.stringify(settings) !== JSON.stringify(get().settings)) set({ settings });
    } catch {
      /* locked or unavailable: keep what we have */
    }
  },
}));

export function resolveMode(setting: TerminalSettings["theme"]): TermMode {
  if (setting === "system") return isDarkTheme() ? "dark" : "light";
  return setting;
}

type SchemeSettings = Pick<TerminalSettings, "theme" | "dark_scheme" | "light_scheme">;

export function resolveScheme(settings: SchemeSettings): TermScheme {
  const mode = resolveMode(settings.theme);
  return schemeFor(mode, mode === "dark" ? settings.dark_scheme : settings.light_scheme);
}

function cssVar(name: string, fallback: string): string {
  const v = getComputedStyle(document.documentElement).getPropertyValue(name).trim();
  return v || fallback;
}

/** Hatoba Dark sits on the app's own terminal background. */
export function terminalTheme(scheme: TermScheme): ITheme {
  const background =
    scheme.id === DEFAULT_SCHEME.dark ? cssVar("--term", scheme.colors.background) : scheme.colors.background;
  return { cursorAccent: background, ...scheme.colors, background };
}

export function sameTheme(a: ITheme | undefined, b: ITheme | undefined): boolean {
  if (a === b) return true;
  if (!a || !b) return false;
  const keys = Object.keys(a) as (keyof ITheme)[];
  if (keys.length !== Object.keys(b).length) return false;
  return keys.every((k) => a[k] === b[k]);
}

export function terminalChrome(scheme: TermScheme): { background: string; foreground: string } {
  const th = terminalTheme(scheme);
  return { background: th.background!, foreground: th.foreground! };
}

/**
 * The app's mono stack already ends with the CJK fallbacks (Microsoft YaHei UI, Yu Gothic UI) that
 * wide characters need. xterm needs a concrete string, so `var(--font-mono)` is resolved here.
 */
export function terminalFontFamily(family: string): string {
  const mono = cssVar("--font-mono", "Consolas, monospace");
  const configured = family.trim();
  if (!configured) return mono;
  const head = configured.includes(",") || /^["'].*["']$/.test(configured) ? configured : `"${configured}"`;
  return `${head}, ${mono}`;
}

export function terminalOptions(settings: TerminalSettings): ITerminalOptions {
  const scheme = resolveScheme(settings);
  return {
    fontFamily: terminalFontFamily(settings.font_family),
    fontSize: settings.font_size,
    lineHeight: 1.3,
    cursorStyle: settings.cursor_style,
    cursorBlink: false,
    scrollback: settings.scrollback,
    theme: terminalTheme(scheme),
    minimumContrastRatio: scheme.contrast,
  };
}

export function useTerminalChrome(): { mode: TermMode; background: string; foreground: string } {
  const theme = useTermSettings((s) => s.settings.theme);
  const dark = useTermSettings((s) => s.settings.dark_scheme);
  const light = useTermSettings((s) => s.settings.light_scheme);
  useTermSettings((s) => s.appearanceTick);
  const scheme = resolveScheme({ theme, dark_scheme: dark, light_scheme: light });
  return { mode: scheme.mode, ...terminalChrome(scheme) };
}

let watching = false;

export function watchTerminalAppearance() {
  if (watching || typeof document === "undefined") return;
  watching = true;
  const reload = () => void useTermSettings.getState().reload();
  new MutationObserver(() => useTermSettings.setState((s) => ({ appearanceTick: s.appearanceTick + 1 }))).observe(
    document.documentElement,
    { attributes: true, attributeFilter: ["data-theme"] },
  );
  useApp.subscribe((s, prev) => {
    if ((prev.settingsOpen && !s.settingsOpen) || (prev.phase !== "unlocked" && s.phase === "unlocked")) reload();
  });
  // A pull or a write may have changed the synced terminal settings.
  void api.listen("vault://changed", ({ scope }) => {
    if (scope === "all" && useApp.getState().phase === "unlocked") reload();
  });
  reload();
}
