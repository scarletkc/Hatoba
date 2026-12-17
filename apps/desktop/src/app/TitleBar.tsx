import type { MouseEvent, PointerEvent } from "react";
import { Icon } from "@hatoba/ui";
import { AiPanelButton } from "@/features/ai/AiPanelButton";
import { useT } from "@/i18n";
import { shortcutLabel } from "@/lib/platform";
import { canGoBack, canGoForward, goBack, goForward, useHistory } from "./history";
import { leavePeek, peekFromToggle, toggleSidebar, useSidebar, useSidebarMode } from "./sidebarLayout";
import { useApp } from "./store";
import { useTabs } from "./tabs";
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
  // A peek is only a preview: the toggle still shows the sidebar for good.
  const peek = useSidebar((st) => st.peek);
  const shown = sidebar !== "hidden" && !peek;
  const back = useHistory(canGoBack);
  const forward = useHistory(canGoForward);
  const hint = (label: string, win: string, mac: string) => `${label} (${shortcutLabel(platform, win, mac)})`;
  const sidebarLabel = hint(t(shown ? "sidebar.hide" : "sidebar.show"), "Ctrl+Shift+S", "⌃⌘S");
  const backLabel = hint(t("nav.back"), "Alt+←", "⌘[");
  const forwardLabel = hint(t("nav.forward"), "Alt+→", "⌘]");
  return (
    <div className={s.bar} data-sidebar={sidebar} data-tauri-drag-region>
      <div className={s.nav} data-tauri-drag-region>
        <button
          type="button"
          className={s.navButton}
          title={sidebarLabel}
          aria-label={sidebarLabel}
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
        <button
          type="button"
          className={s.navButton}
          title={backLabel}
          aria-label={backLabel}
          disabled={!back}
          onMouseDown={keepFocus}
          onClick={goBack}
        >
          <Icon name="arrow-left" size={18} />
        </button>
        <button
          type="button"
          className={s.navButton}
          title={forwardLabel}
          aria-label={forwardLabel}
          disabled={!forward}
          onMouseDown={keepFocus}
          onClick={goForward}
        >
          <Icon name="arrow-right" size={18} />
        </button>
      </div>
      <ViewTitle />
      <AiPanelButton className={s.aiButton} activeClassName={s.aiButtonOn} dotClassName={s.aiDot} />
      <WindowControls />
    </div>
  );
}

/** The session or page on show. */
function ViewTitle() {
  const t = useT();
  const session = useTabs((st) =>
    st.active === "home" ? null : (st.tabs.find((tab) => tab.id === st.active)?.title ?? null),
  );
  const page = useApp((st) => st.page.kind);
  let title = session;
  if (title === null) {
    switch (page) {
      case "hosts":
      case "host-edit":
      case "telnet-edit":
        title = t("hosts.title");
        break;
      case "forwards":
        title = t("sidebar.forwards");
        break;
      case "keys":
        title = t("sidebar.keys");
        break;
      case "sync":
        title = t("sidebar.sync");
        break;
    }
  }
  return (
    <div className={s.title} data-tauri-drag-region>
      {title}
    </div>
  );
}
