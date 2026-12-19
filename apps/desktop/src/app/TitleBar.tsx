import type { MouseEvent, PointerEvent } from "react";
import { Icon, Tooltip } from "@hatoba/ui";
import { AiPanelButton } from "@/features/ai/AiPanelButton";
import { useT } from "@/i18n";
import { shortcutLabel } from "@/lib/platform";
import { AppMenuButton } from "./AppMenu";
import { canGoBack, canGoForward, goBack, goForward, useHistory } from "./history";
import { openOrder, sameTitleNumbers } from "./SessionList";
import { leavePeek, peekFromToggle, toggleSidebar, useSidebarMode, useSidebarShown } from "./sidebarLayout";
import { useApp } from "./store";
import { useTabs } from "./tabs";
import { UpdateButton } from "./UpdateButton";
import { WindowControls } from "./WindowChrome";
import s from "./TitleBar.module.css";

// A press leaves the focus where it is, in the terminal or a page's field.
const keepFocus = (e: MouseEvent) => e.preventDefault();

// A tap would show the peek just before it toggles.
const peekOnHover = (e: PointerEvent) => {
  if (e.pointerType === "mouse") peekFromToggle();
};

/** Tauri drags the window only from an element that has data-tauri-drag-region itself, not from its children. */
export function TitleBar() {
  const t = useT();
  const platform = useApp((st) => st.info.platform);
  const sidebar = useSidebarMode();
  const shown = useSidebarShown();
  const back = useHistory(canGoBack);
  const forward = useHistory(canGoForward);
  return (
    <div className={s.bar} data-sidebar={sidebar} data-tauri-drag-region>
      <div className={s.nav} data-tauri-drag-region>
        {/* macOS has the menu bar. */}
        {platform !== "macos" && <AppMenuButton />}
        {/* Not over the sidebar, which peeks out from under the toggle while it is hidden. */}
        <Tooltip
          label={t(shown ? "sidebar.hide" : "sidebar.show")}
          shortcut={shortcutLabel(platform, "Ctrl+Shift+S", "⌃⌘S")}
          disabled={sidebar !== "inline"}
        >
          <button
            type="button"
            className={s.navButton}
            aria-expanded={shown}
            // The overlay closes on a press outside it, but not on this one, which closes it itself.
            data-sidebar-toggle
            onMouseDown={keepFocus}
            onPointerEnter={peekOnHover}
            onPointerLeave={leavePeek}
            onClick={toggleSidebar}
          >
            <Icon name="sidebar-simple" size={18} />
          </button>
        </Tooltip>
        <Tooltip label={t("nav.back")} shortcut={shortcutLabel(platform, "Alt+←", "⌘[")}>
          <button type="button" className={s.navButton} disabled={!back} onMouseDown={keepFocus} onClick={goBack}>
            <Icon name="arrow-left" size={18} />
          </button>
        </Tooltip>
        <Tooltip label={t("nav.forward")} shortcut={shortcutLabel(platform, "Alt+→", "⌘]")}>
          <button type="button" className={s.navButton} disabled={!forward} onMouseDown={keepFocus} onClick={goForward}>
            <Icon name="arrow-right" size={18} />
          </button>
        </Tooltip>
      </div>
      <ViewTitle />
      <UpdateButton />
      <AiPanelButton className={s.aiButton} activeClassName={s.aiButtonOn} dotClassName={s.aiDot} />
      <WindowControls />
    </div>
  );
}

/**
 * The session on show, with the number its row has when sessions share a title. A page has a heading of
 * its own, which the title row would only repeat.
 */
function ViewTitle() {
  const session = useTabs((st) => st.tabs.find((tab) => tab.id === st.active));
  const number = useTabs((st) => (session ? sameTitleNumbers(st.tabs, openOrder(st.tabs)).get(session.id) : undefined));
  return (
    <div className={s.title} data-tauri-drag-region>
      {session?.title}
      {number && <span className={s.number}> {number}</span>}
    </div>
  );
}
