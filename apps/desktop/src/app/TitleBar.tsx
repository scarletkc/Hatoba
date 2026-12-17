import type { MouseEvent } from "react";
import { Icon } from "@hatoba/ui";
import { AiPanelButton } from "@/features/ai/AiPanelButton";
import { useT } from "@/i18n";
import { canGoBack, canGoForward, goBack, goForward, useHistory } from "./history";
import { toggleSidebar, useSidebarMode } from "./sidebarLayout";
import { useApp } from "./store";
import { useTabs } from "./tabs";
import { WindowControls } from "./WindowChrome";
import s from "./TitleBar.module.css";

// A press leaves the focus where it is, in the terminal or a page's field.
const keepFocus = (e: MouseEvent) => e.preventDefault();

/** Tauri drags the window only from an element that has data-tauri-drag-region itself, not from its children. */
export function TitleBar() {
  const t = useT();
  const sidebar = useSidebarMode();
  const back = useHistory(canGoBack);
  const forward = useHistory(canGoForward);
  const sidebarLabel = t(sidebar === "hidden" ? "sidebar.show" : "sidebar.hide");
  return (
    <div className={s.bar} data-sidebar={sidebar} data-tauri-drag-region>
      <div className={s.nav} data-tauri-drag-region>
        <button
          type="button"
          className={s.navButton}
          title={sidebarLabel}
          aria-label={sidebarLabel}
          aria-expanded={sidebar !== "hidden"}
          // The overlay closes on a press outside it, but not on this one, which closes it itself.
          data-sidebar-toggle
          onMouseDown={keepFocus}
          onClick={toggleSidebar}
        >
          <Icon name="sidebar-simple" size={18} />
        </button>
        <button
          type="button"
          className={s.navButton}
          title={t("nav.back")}
          aria-label={t("nav.back")}
          disabled={!back}
          onMouseDown={keepFocus}
          onClick={goBack}
        >
          <Icon name="arrow-left" size={18} />
        </button>
        <button
          type="button"
          className={s.navButton}
          title={t("nav.forward")}
          aria-label={t("nav.forward")}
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
