import { useEffect } from "react";
import { create } from "zustand";
import { translate, useT, type Locale } from "@/i18n";
import { api } from "@/ipc/api";
import type { AppMenuAction, AppMenuEntry, AppMenuInput, StandardMenuItem } from "@/ipc/types";
import { useBackendEvent } from "@/ipc/useBackendEvent";
import { matchShortcut, matchZoom, type ShortcutAction, type ZoomAction } from "./shortcuts";
import { useSidebarShown } from "./sidebarLayout";
import { useApp } from "./store";
import { useOfferedUpdate, useUpdate } from "./update";

/** The menu items that do what a shortcut does. */
export const COMMANDS: Partial<Record<AppMenuAction, ShortcutAction>> = {
  settings: "settings",
  lock: "lock",
  new_tab: "newTab",
  new_local: "newLocal",
  close_tab: "closeTab",
  sidebar: "sidebar",
  ai_panel: "aiPanel",
  back: "back",
  forward: "forward",
  next_tab: "nextTab",
  prev_tab: "prevTab",
};

export const ZOOMS: Partial<Record<AppMenuAction, ZoomAction>> = {
  zoom_in: "in",
  zoom_out: "out",
  zoom_reset: "reset",
};

export interface MenuBarState {
  unlocked: boolean;
  /** The hosts page is showing, which has no session to close. */
  onHome: boolean;
  back: boolean;
  forward: boolean;
  /** The version a check found, which the update item installs. */
  update: string | null;
  installing: boolean;
  sidebarShown: boolean;
  aiOpen: boolean;
}

const SEPARATOR: AppMenuEntry = { kind: "separator" };

/**
 * The menus Apple's guidelines give a Mac app, in their order, with Hatoba's items where the
 * guidelines put their kind. Hatoba's items have the keys the page takes, shown on the right.
 */
export function menuBar(locale: Locale, st: MenuBarState): AppMenuInput {
  const t = (key: Parameters<typeof translate>[1], params?: Parameters<typeof translate>[2]) =>
    translate(locale, key, params);
  const action = (action: AppMenuAction, label: string, enabled = st.unlocked): AppMenuEntry => ({
    kind: "action",
    action,
    label,
    enabled,
  });
  const standard = (item: StandardMenuItem, label: string): AppMenuEntry => ({ kind: "standard", item, label });
  return {
    submenus: [
      {
        // macOS shows the app's name here whatever the title.
        title: "Hatoba",
        role: null,
        entries: [
          action("about", t("appMenu.about")),
          SEPARATOR,
          action("settings", t("sidebar.settings")),
          st.update
            ? action("update", t("tray.update", { version: st.update }), st.unlocked && !st.installing)
            : action("check_updates", t("settings.about.check"), st.unlocked && !st.installing),
          action("lock", t("sidebar.lock")),
          SEPARATOR,
          standard("services", t("appMenu.services")),
          SEPARATOR,
          standard("hide", t("appMenu.hide")),
          standard("hide_others", t("appMenu.hideOthers")),
          standard("show_all", t("appMenu.showAll")),
          SEPARATOR,
          standard("quit", t("tray.quit")),
        ],
      },
      {
        title: t("appMenu.file"),
        role: null,
        entries: [
          action("new_tab", t("tabs.hosts")),
          action("new_local", t("appMenu.newLocal")),
          SEPARATOR,
          action("close_tab", t("tabs.close"), st.unlocked && !st.onHome),
          action("close_window", t("appMenu.closeWindow"), true),
        ],
      },
      {
        // The page's fields and the terminal get ⌘C, ⌘V and the rest through these.
        title: t("appMenu.edit"),
        role: null,
        entries: [
          standard("undo", t("appMenu.undo")),
          standard("redo", t("appMenu.redo")),
          SEPARATOR,
          standard("cut", t("edit.cut")),
          standard("copy", t("edit.copy")),
          standard("paste", t("edit.paste")),
          standard("select_all", t("edit.selectAll")),
        ],
      },
      {
        title: t("appMenu.view"),
        role: null,
        entries: [
          action("sidebar", t(st.sidebarShown ? "sidebar.hide" : "sidebar.show")),
          action("ai_panel", t(st.aiOpen ? "ai.hide" : "ai.show")),
          SEPARATOR,
          action("zoom_in", t("appMenu.zoomIn")),
          action("zoom_out", t("appMenu.zoomOut")),
          action("zoom_reset", t("appMenu.actualSize")),
          SEPARATOR,
          standard("fullscreen", t("appMenu.fullscreen")),
        ],
      },
      {
        title: t("appMenu.go"),
        role: null,
        entries: [
          action("back", t("nav.back"), st.unlocked && st.back),
          action("forward", t("nav.forward"), st.unlocked && st.forward),
        ],
      },
      {
        title: t("appMenu.window"),
        role: "window",
        entries: [
          standard("minimize", t("appMenu.minimize")),
          standard("maximize", t("appMenu.zoom")),
          SEPARATOR,
          action("prev_tab", t("appMenu.prevSession")),
          action("next_tab", t("appMenu.nextSession")),
        ],
      },
      {
        title: t("appMenu.help"),
        role: "help",
        entries: [action("report", t("settings.about.report"), true)],
      },
    ],
  };
}

/**
 * Where the user is, for Close Session, Back and Forward. The workspace fills it in, so that the
 * lock screen's code doesn't take in the sessions' and the history's.
 */
export const useMenuBarPlace = create(() => ({ onHome: true, back: false, forward: false }));

/** The menu item that a key of Hatoba's stands for, if any. */
export function keyAction(e: KeyboardEvent): AppMenuAction | null {
  const command = matchShortcut(e, "macos", true);
  const zoom = matchZoom(e, "macos");
  const found =
    Object.entries(COMMANDS).find(([, c]) => c === command) ?? Object.entries(ZOOMS).find(([, z]) => z === zoom);
  return (found?.[0] as AppMenuAction | undefined) ?? null;
}

let lastKey: { action: AppMenuAction; at: number } | null = null;

/** How long after the page ran a key's action the menu item with that key is taken for an echo. */
const ECHO_MS = 500;

/** Hatoba's items in the macOS menu bar, in the interface's language. */
export function useMenuBar() {
  const locale = useT().locale;
  const platform = useApp((st) => st.info.platform);
  const unlocked = useApp((st) => st.phase === "unlocked");
  const update = useOfferedUpdate()?.version ?? null;
  const installing = useUpdate((st) => st.install !== null);
  const sidebarShown = useSidebarShown();
  const aiOpen = useApp((st) => st.prefs.ai_panel_open);
  const { onHome, back, forward } = useMenuBarPlace();
  useEffect(() => {
    if (platform !== "macos") return;
    const state = { unlocked, onHome, back, forward, update, installing, sidebarShown, aiOpen };
    api.app_menu_set(menuBar(locale, state)).catch(() => {});
  }, [platform, locale, unlocked, onHome, back, forward, update, installing, sidebarShown, aiOpen]);

  // macOS gives the menu only the keys the page leaves, and the page takes these. Should a key
  // reach both anyway, the item doesn't run a second time.
  useEffect(() => {
    if (platform !== "macos") return;
    const onKey = (e: KeyboardEvent) => {
      const action = keyAction(e);
      if (action) lastKey = { action, at: performance.now() };
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [platform]);

  // The backend has already brought the window back.
  useBackendEvent("app-menu://action", ({ action }) => {
    if (lastKey?.action === action && performance.now() - lastKey.at < ECHO_MS) return;
    void import("./menuActions")
      .then(({ runAppMenuAction }) => runAppMenuAction(action))
      .catch((e: unknown) => console.error("menu action failed", e));
  });
}
