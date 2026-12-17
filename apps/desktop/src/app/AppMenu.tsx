import { Icon, Menu, Tooltip, useMenu, type MenuEntry } from "@hatoba/ui";
import { useT } from "@/i18n";
import { api } from "@/ipc/api";
import type { AppMenuAction } from "@/ipc/types";
import { shortcutLabel } from "@/lib/platform";
import { runAppMenuAction } from "./menuActions";
import { useSidebarShown } from "./sidebarLayout";
import { useApp } from "./store";
import { useOfferedUpdate, useUpdate } from "./update";
import s from "./TitleBar.module.css";

/** Windows and Linux: what the macOS menu bar holds of Hatoba's own. */
export function AppMenuButton() {
  const t = useT();
  const platform = useApp((st) => st.info.platform);
  const aiOpen = useApp((st) => st.prefs.ai_panel_open);
  const sidebarShown = useSidebarShown();
  const offered = useOfferedUpdate();
  const installing = useUpdate((st) => st.install !== null);
  const menu = useMenu();
  const item = (action: AppMenuAction, label: string, icon: string, hint?: string, disabled?: boolean): MenuEntry => ({
    label,
    icon,
    hint,
    disabled,
    onSelect: () => runAppMenuAction(action),
  });
  const entries: MenuEntry[] = [
    item("settings", t("sidebar.settings"), "gear-six", shortcutLabel(platform, "Ctrl+,", "⌘,")),
    item("lock", t("sidebar.lock"), "lock-simple", shortcutLabel(platform, "Ctrl+Shift+L", "⌘L")),
    { kind: "separator" },
    item(
      "sidebar",
      t(sidebarShown ? "sidebar.hide" : "sidebar.show"),
      "sidebar-simple",
      shortcutLabel(platform, "Ctrl+Shift+S", "⌃⌘S"),
    ),
    item("ai_panel", t(aiOpen ? "ai.hide" : "ai.show"), "sparkle", shortcutLabel(platform, "Ctrl+Shift+A", "⌘⇧A")),
    { kind: "separator" },
    offered
      ? item("update", t("tray.update", { version: offered.version }), "arrow-circle-up", undefined, installing)
      : item("check_updates", t("settings.about.check"), "arrow-clockwise", undefined, installing),
    item("report", t("settings.about.report"), "bug"),
    item("about", t("appMenu.about"), "info"),
    { kind: "separator" },
    { label: t("tray.quit"), icon: "power", onSelect: () => void api.app_quit() },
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
          onClick={(e) => menu.openBelow(e.currentTarget)}
        >
          <Icon name="list" size={18} />
          {offered && <span className={s.updateDot} />}
        </button>
      </Tooltip>
      {menu.anchor && <Menu anchor={menu.anchor} entries={entries} onClose={menu.close} minWidth={220} />}
    </>
  );
}
