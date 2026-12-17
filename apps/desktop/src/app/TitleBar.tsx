import { useLayoutEffect, useRef, type KeyboardEvent, type ReactNode, type RefObject } from "react";
import { Icon, Menu } from "@hatoba/ui";
import { AiPanelButton } from "@/features/ai/AiPanelButton";
import { useT } from "@/i18n";
import { cx } from "@/lib/cx";
import { motion } from "@/lib/motion";
import { getSession } from "@/session/session";
import { AppButtons } from "./AppButtons";
import { AiActivity, TabOsIcon, useLocalMenu } from "./sessionParts";
import { useTabDrag } from "./tabDrag";
import { useTabs } from "./tabs";
import { WindowControls } from "./WindowChrome";
import s from "./TitleBar.module.css";

export function TitlebarDrag({ className, children }: { className?: string; children?: ReactNode }) {
  return (
    <div className={className} data-tauri-drag-region>
      {children}
    </div>
  );
}

/** The label, with a hidden copy at the selected weight that keeps the tab's width. */
function TabLabel({ text }: { text: string }) {
  return (
    <span className={s.tabLabel} data-label={text}>
      <span>{text}</span>
    </span>
  );
}

/**
 * A session's tab opens out from nothing as it is added, pushing the buttons after it along. Played
 * from script, not a CSS animation: React moves a tab's element when the tabs are reordered, and
 * that would play a CSS animation again.
 */
function useOpenNewTabs(list: RefObject<HTMLDivElement | null>, tabs: { id: string }[]) {
  const known = useRef<Set<string> | null>(null);
  useLayoutEffect(() => {
    const ids = tabs.map((tab) => tab.id);
    const before = known.current;
    known.current = new Set(ids);
    // The tabs there when the bar first shows are not new.
    if (!before || !list.current) return;
    const { duration, easing } = motion("--motion-base");
    if (!duration) return;
    for (const id of ids) {
      if (before.has(id)) continue;
      const el = list.current.querySelector<HTMLElement>(`[data-tab-id="${CSS.escape(id)}"]`);
      el?.animate?.(
        [
          { maxWidth: "0px", opacity: 0 },
          { maxWidth: "200px", opacity: 1 },
        ],
        { duration, easing },
      );
    }
  }, [list, tabs]);
}


export function TabBar({ onNewTab, onCloseTab }: { onNewTab: () => void; onCloseTab: (id: string) => void }) {
  const t = useT();
  const { tabs, active, activate } = useTabs();
  const local = useLocalMenu(onNewTab);
  const drag = useTabDrag(tabs);
  const list = useRef<HTMLDivElement>(null);
  useOpenNewTabs(list, tabs);

  const onTabKey = (e: KeyboardEvent) => {
    if (e.key !== "ArrowRight" && e.key !== "ArrowLeft") return;
    e.preventDefault();
    const ids = ["home", ...tabs.map((tab) => tab.id)];
    const i = ids.indexOf(active);
    const next = ids[(i + (e.key === "ArrowRight" ? 1 : ids.length - 1)) % ids.length];
    activate(next);
    // After the tab's terminal took the focus as it showed. The tabs are in the order of `ids`.
    requestAnimationFrame(() =>
      list.current?.querySelectorAll<HTMLElement>(':scope > [role="tab"]')[ids.indexOf(next)]?.focus(),
    );
  };

  return (
    <div className={s.tabbar} data-tauri-drag-region>
      <div ref={list} className={s.tabs} role="tablist" onKeyDown={onTabKey}>
        <button
          type="button"
          role="tab"
          aria-selected={active === "home"}
          aria-label={t("tabs.home")}
          title={t("tabs.home")}
          tabIndex={active === "home" ? 0 : -1}
          className={cx(s.tab, s.homeTab, active === "home" && s.tabActive)}
          // A press leaves the focus where it is, as with browser tabs; a session tab gives it to its terminal.
          onMouseDown={(e) => e.preventDefault()}
          onClick={() => activate("home")}
        >
          <Icon name="house" className={s.tabIcon} />
          <AiActivity slotId="home" />
        </button>
        {tabs.length > 0 && <span className={s.sep} />}
        {tabs.map((tab) => (
          <button
            key={tab.id}
            type="button"
            role="tab"
            data-tab-id={tab.id}
            aria-selected={active === tab.id}
            tabIndex={active === tab.id ? 0 : -1}
            className={cx(s.tab, active === tab.id && s.tabActive)}
            onPointerDown={(e) => drag.down(e, tab.id)}
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => {
              activate(tab.id);
              // Typing goes to the terminal, even after a click on the tab already selected or Enter on it.
              getSession(tab.id)?.focus();
            }}
            onAuxClick={(e) => {
              if (e.button === 1) onCloseTab(tab.id);
            }}
            title={tab.title}
          >
            <TabOsIcon hostId={tab.hostId} local={!!tab.local} telnet={!!tab.telnet} status={tab.status} />
            <TabLabel text={tab.title} />
            <AiActivity slotId={tab.id} />
            <span
              role="button"
              tabIndex={-1}
              aria-label={t("tabs.close")}
              title={t("tabs.close")}
              className={s.tabClose}
              onClick={(e) => {
                e.stopPropagation();
                onCloseTab(tab.id);
              }}
            >
              <Icon name="x" />
            </span>
          </button>
        ))}
      </div>
      <button
        type="button"
        className={s.newTab}
        title={t("tabs.newTab")}
        aria-label={t("tabs.newTab")}
        onClick={onNewTab}
      >
        <Icon name="plus" />
      </button>
      <button
        type="button"
        className={cx(s.newTab, s.newTabMenu)}
        title={t("tabs.newMenu")}
        aria-label={t("tabs.newMenu")}
        aria-haspopup="menu"
        aria-expanded={!!local.menu.anchor}
        onClick={(e) => local.open(e.currentTarget)}
      >
        <Icon name="caret-down" size={12} />
      </button>
      {local.menu.anchor && (
        <Menu anchor={local.menu.anchor} entries={local.entries} onClose={local.menu.close} minWidth={220} />
      )}
      <div className={s.drag} data-tauri-drag-region />
      <AppButtons />
      <AiPanelButton className={s.aiButton} activeClassName={s.aiButtonOn} dotClassName={s.aiDot} />
      <WindowControls />
    </div>
  );
}
