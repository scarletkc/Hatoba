import { useState } from "react";
import { focusOwner, Icon, Menu, Tooltip, useMenu, type MenuEntry, type MenuRow } from "@hatoba/ui";
import { useT } from "@/i18n";
import { api } from "@/ipc/api";
import type { AppMenuAction } from "@/ipc/types";
import { appEditEntries } from "./appMenuEdit";
import { canGoBack, canGoForward, useHistory } from "./history";
import { runAppMenuAction } from "./menuActions";
import { useSidebarShown } from "./sidebarLayout";
import { useApp } from "./store";
import { useTabs } from "./tabs";
import { useOfferedUpdate, useUpdate } from "./update";
import s from "./TitleBar.module.css";

const SEPARATOR: MenuRow = { kind: "separator" };

/**
 * Windows and Linux: the menu bar's menus, as Windows lays out a standard one, behind one button
 * in the title row, as the apps that draw their own title bar do. macOS has the menu bar itself.
 */
export function AppMenuButton() {
  const t = useT();
  const platform = useApp((st) => st.info.platform);
  const aiOpen = useApp((st) => st.prefs.ai_panel_open);
  const sidebarShown = useSidebarShown();
  const onHome = useTabs((st) => st.active === "home");
  const back = useHistory(canGoBack);
  const forward = useHistory(canGoForward);
  const offered = useOfferedUpdate();
  // installUpdate does nothing while a check runs.
  const busy = useUpdate((st) => st.install !== null || st.checking);
  const menu = useMenu();
  // Read as the menu opens, from what had the focus: the menu takes it while open.
  const [edit, setEdit] = useState<MenuRow[]>([]);
  const item = (action: AppMenuAction, label: string, shortcut?: string, disabled?: boolean): MenuRow => ({
    label,
    shortcut,
    disabled,
    onSelect: () => runAppMenuAction(action),
  });
  const entries: MenuEntry[] = [
    {
      kind: "submenu",
      label: t("appMenu.file"),
      entries: [
        item("new_tab", t("tabs.hosts"), "Ctrl+Shift+T"),
        item("new_local", t("appMenu.newLocal"), "Ctrl+Shift+`"),
        SEPARATOR,
        item("close_tab", t("tabs.close"), "Ctrl+Shift+W", onHome),
        SEPARATOR,
        item("settings", t("sidebar.settings"), "Ctrl+,"),
        item("lock", t("sidebar.lock"), "Ctrl+Shift+L"),
        SEPARATOR,
        // Windows names it Exit, without its key, which would only close the window here.
        { label: t(platform === "windows" ? "appMenu.exit" : "tray.quit"), onSelect: () => void api.app_quit() },
      ],
    },
    { kind: "submenu", label: t("appMenu.edit"), entries: edit },
    {
      kind: "submenu",
      label: t("appMenu.view"),
      entries: [
        item("sidebar", t(sidebarShown ? "sidebar.hide" : "sidebar.show"), "Ctrl+Shift+S"),
        item("ai_panel", t(aiOpen ? "ai.hide" : "ai.show"), "Ctrl+Shift+A"),
        SEPARATOR,
        item("zoom_in", t("appMenu.zoomIn"), "Ctrl+="),
        item("zoom_out", t("appMenu.zoomOut"), "Ctrl+-"),
        item("zoom_reset", t("appMenu.actualSize"), "Ctrl+0"),
      ],
    },
    {
      kind: "submenu",
      label: t("appMenu.go"),
      entries: [
        item("back", t("nav.back"), "Alt+←", !back),
        item("forward", t("nav.forward"), "Alt+→", !forward),
        SEPARATOR,
        item("next_tab", t("appMenu.nextSession"), "Ctrl+Tab"),
        item("prev_tab", t("appMenu.prevSession"), "Ctrl+Shift+Tab"),
      ],
    },
    {
      kind: "submenu",
      label: t("appMenu.help"),
      badge: offered !== null,
      entries: [
        offered
          ? item("update", t("tray.update", { version: offered.version }), undefined, busy)
          : item("check_updates", t("settings.about.check"), undefined, busy),
        item("report", t("settings.about.report")),
        SEPARATOR,
        item("about", t("appMenu.about")),
      ],
    },
  ];
  return (
    <>
      <Tooltip label={t(offered ? "appMenu.buttonUpdate" : "appMenu.button")}>
        <button
          type="button"
          className={s.navButton}
          aria-haspopup="menu"
          aria-expanded={menu.anchor !== null}
          // The menu hands the focus back to the terminal or the field it came from.
          onMouseDown={(e) => e.preventDefault()}
          onClick={(e) => {
            setEdit(appEditEntries(focusOwner(document.activeElement), t, platform));
            menu.openBelow(e.currentTarget);
          }}
        >
          <Icon name="list" size={18} />
          {offered && <span className={s.updateDot} />}
        </button>
      </Tooltip>
      {menu.anchor && <Menu anchor={menu.anchor} entries={entries} onClose={menu.close} />}
    </>
  );
}
