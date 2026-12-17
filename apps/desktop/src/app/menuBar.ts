import { useEffect } from "react";
import { translate, useT, type Locale } from "@/i18n";
import { api } from "@/ipc/api";
import type { AppMenuAction, AppMenuEntry, AppMenuInput, StandardMenuItem } from "@/ipc/types";
import { useBackendEvent } from "@/ipc/useBackendEvent";
import { useSidebarShown } from "./sidebarLayout";
import { useApp } from "./store";
import { useOfferedUpdate, useUpdate } from "./update";

export interface MenuBarState {
  unlocked: boolean;
  /** The version a check found, which the update item installs. */
  update: string | null;
  installing: boolean;
  sidebarShown: boolean;
  aiOpen: boolean;
}

const SEPARATOR: AppMenuEntry = { kind: "separator" };

/**
 * macOS's own menus, as Tauri's default menu bar has them, with Hatoba's items added. Only the
 * standard items have shortcuts: the page takes Hatoba's own.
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
          st.update
            ? action("update", t("tray.update", { version: st.update }), st.unlocked && !st.installing)
            : action("check_updates", t("settings.about.check"), st.unlocked && !st.installing),
          SEPARATOR,
          action("settings", t("sidebar.settings")),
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
      { title: t("appMenu.file"), role: null, entries: [standard("close_window", t("appMenu.closeWindow"))] },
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
          standard("fullscreen", t("appMenu.fullscreen")),
        ],
      },
      {
        title: t("appMenu.window"),
        role: "window",
        entries: [standard("minimize", t("appMenu.minimize")), standard("maximize", t("appMenu.zoom"))],
      },
      {
        title: t("appMenu.help"),
        role: "help",
        entries: [action("report", t("settings.about.report"), true)],
      },
    ],
  };
}

/** Hatoba's items in the macOS menu bar, in the interface's language. */
export function useMenuBar() {
  const locale = useT().locale;
  const platform = useApp((st) => st.info.platform);
  const unlocked = useApp((st) => st.phase === "unlocked");
  const update = useOfferedUpdate()?.version ?? null;
  const installing = useUpdate((st) => st.install !== null);
  const sidebarShown = useSidebarShown();
  const aiOpen = useApp((st) => st.prefs.ai_panel_open);
  useEffect(() => {
    if (platform !== "macos") return;
    api.app_menu_set(menuBar(locale, { unlocked, update, installing, sidebarShown, aiOpen })).catch(() => {});
  }, [platform, locale, unlocked, update, installing, sidebarShown, aiOpen]);

  // The backend has already brought the window back.
  useBackendEvent("app-menu://action", ({ action }) => {
    void import("./menuActions")
      .then(({ runAppMenuAction }) => runAppMenuAction(action))
      .catch((e: unknown) => console.error("menu action failed", e));
  });
}
