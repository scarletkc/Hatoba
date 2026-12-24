import { useLayoutEffect, useRef, useState, type KeyboardEvent, type MouseEvent, type RefObject } from "react";
import { Icon, IconButton, Menu, Tooltip, type MenuEntry } from "@hatoba/ui";
import { useT } from "@/i18n";
import { cx } from "@/lib/cx";
import { motion } from "@/lib/motion";
import { closeSessionTab } from "@/session/connect";
import { getSession } from "@/session/session";
import { AiActivity, TabOsIcon, useLocalMenu } from "./sessionParts";
import { closeSidebarOverlay } from "./sidebarLayout";
import { useTabDrag } from "./tabDrag";
import { useTabs, type SessionTab } from "./tabs";
import s from "./SessionList.module.css";

/** The sessions that share a title, numbered from the second on in the order they opened. */
export function sameTitleNumbers(tabs: { id: string; title: string }[], opened: Map<string, number>) {
  const byTitle = new Map<string, string[]>();
  for (const tab of tabs) byTitle.set(tab.title, [...(byTitle.get(tab.title) ?? []), tab.id]);
  const numbers = new Map<string, number>();
  for (const ids of byTitle.values()) {
    if (ids.length < 2) continue;
    ids.sort((a, b) => (opened.get(a) ?? 0) - (opened.get(b) ?? 0));
    for (let i = 1; i < ids.length; i++) numbers.set(ids[i], i + 1);
  }
  return numbers;
}

// Kept across mounts, as the sidebar unmounts while it is folded away: moving a session doesn't renumber it.
const openedAt = new Map<string, number>();
let openedCount = 0;

export function openOrder(tabs: SessionTab[]): Map<string, number> {
  for (const tab of tabs) if (!openedAt.has(tab.id)) openedAt.set(tab.id, openedCount++);
  for (const id of openedAt.keys()) if (!tabs.some((tab) => tab.id === id)) openedAt.delete(id);
  return openedAt;
}

const rowOf = (list: HTMLElement | null, id: string) =>
  list?.querySelector<HTMLElement>(`[data-tab-id="${CSS.escape(id)}"]`) ?? null;

/**
 * A new session's row opens out from nothing. Played from script, not a CSS animation: React moves a
 * row's element when the sessions are reordered, and that would play a CSS animation again.
 */
function useOpenNewRows(list: RefObject<HTMLDivElement | null>, tabs: SessionTab[]) {
  const known = useRef<Set<string> | null>(null);
  useLayoutEffect(() => {
    const ids = tabs.map((tab) => tab.id);
    const before = known.current;
    known.current = new Set(ids);
    // The sessions there when the list first shows are not new.
    if (!before || !list.current) return;
    const { duration, easing } = motion("--motion-base");
    if (!duration) return;
    for (const id of ids) {
      if (before.has(id)) continue;
      const el = rowOf(list.current, id);
      if (!el) continue;
      const height = `${el.offsetHeight}px`;
      const opening = el.animate?.(
        [
          { height: "0px", opacity: 0 },
          { height, opacity: 1 },
        ],
        { duration, easing },
      );
      // Scrolled to while it was still short, so once more at its full height.
      void opening?.finished.then(
        () => useTabs.getState().active === id && el.scrollIntoView?.({ block: "nearest" }),
        () => {},
      );
    }
  }, [list, tabs]);
}

/** Whether the list has more below what it shows, so the foot under it lifts off it with a line. */
function useContentBelow(
  scroller: RefObject<HTMLDivElement | null>,
  empty: boolean,
  onChange: (below: boolean) => void,
) {
  useLayoutEffect(() => {
    const el = scroller.current;
    if (!el) return;
    // A pixel of slack: at some interface zooms the bottom is a fraction short of the end.
    const check = () => onChange(el.scrollHeight - el.scrollTop - el.clientHeight > 1);
    check();
    el.addEventListener("scroll", check, { passive: true });
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(check);
    observer?.observe(el);
    if (el.firstElementChild) observer?.observe(el.firstElementChild);
    return () => {
      el.removeEventListener("scroll", check);
      observer?.disconnect();
    };
  }, [scroller, empty, onChange]);
}

export function SessionList({
  onNewTab,
  onContentBelow,
}: {
  onNewTab: () => void;
  onContentBelow: (below: boolean) => void;
}) {
  const t = useT();
  const { tabs, active, activate } = useTabs();
  const local = useLocalMenu(onNewTab);
  const [menuFrom, setMenuFrom] = useState<"add" | "empty">("add");
  const drag = useTabDrag(tabs);
  const list = useRef<HTMLDivElement>(null);
  const scroller = useRef<HTMLDivElement>(null);
  const numbers = sameTitleNumbers(tabs, openOrder(tabs));
  const anySelected = tabs.some((tab) => tab.id === active);
  useOpenNewRows(list, tabs);
  useContentBelow(scroller, tabs.length === 0, onContentBelow);

  useLayoutEffect(() => {
    rowOf(list.current, active)?.scrollIntoView?.({ block: "nearest" });
  }, [active]);

  // Over the content, the sidebar closes on whatever is chosen from the menu, as on a row.
  const entries: MenuEntry[] = local.entries.map((entry) =>
    entry.kind === undefined || entry.kind === "item"
      ? {
          ...entry,
          onSelect: () => {
            closeSidebarOverlay();
            entry.onSelect();
          },
        }
      : entry,
  );

  const openMenu = (from: "add" | "empty") => (e: MouseEvent<HTMLElement>) => {
    setMenuFrom(from);
    local.open(e.currentTarget);
  };
  const menuOpen = (from: "add" | "empty") => !!local.menu.anchor && menuFrom === from;

  const onKey = (e: KeyboardEvent) => {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    const row = (e.target as Element).closest<HTMLElement>('[role="tab"]');
    if (!row) return;
    e.preventDefault();
    const ids = tabs.map((tab) => tab.id);
    const i = ids.indexOf(row.dataset.tabId ?? "");
    const next = ids[(i + (e.key === "ArrowDown" ? 1 : ids.length - 1)) % ids.length];
    activate(next);
    // After the session's terminal took the focus as it showed.
    requestAnimationFrame(() => rowOf(list.current, next)?.focus());
  };

  return (
    <div className={s.sessions}>
      <div className={s.header}>
        <span className={s.heading}>{t("sidebar.sessions")}</span>
        <IconButton
          icon="plus"
          label={t("sidebar.newSession")}
          active={menuOpen("add")}
          className={s.add}
          aria-haspopup="menu"
          aria-expanded={menuOpen("add")}
          onClick={openMenu("add")}
        />
      </div>
      <div ref={scroller} className={s.scroller}>
        {tabs.length === 0 ? (
          // eslint-disable-next-line no-restricted-syntax -- a row of the list, in the place of the first session's
          <button
            type="button"
            className={s.empty}
            aria-haspopup="menu"
            aria-expanded={menuOpen("empty")}
            onClick={openMenu("empty")}
          >
            <Icon name="plus" className={s.emptyIcon} />
            <span className={s.title}>{t("sidebar.newSession")}</span>
          </button>
        ) : (
          <div
            ref={list}
            className={s.list}
            role="tablist"
            aria-orientation="vertical"
            aria-label={t("sidebar.sessions")}
            onKeyDown={onKey}
          >
            {tabs.map((tab, i) => {
              const selected = active === tab.id;
              const number = numbers.get(tab.id);
              return (
                // eslint-disable-next-line no-restricted-syntax -- a row of the list, as a tab
                <button
                  key={tab.id}
                  type="button"
                  role="tab"
                  data-tab-id={tab.id}
                  aria-selected={selected}
                  tabIndex={selected || (!anySelected && i === 0) ? 0 : -1}
                  className={cx(s.row, selected && s.selected)}
                  title={tab.title}
                  onPointerDown={(e) => {
                    // A swipe on the list scrolls it; the tap's click still switches.
                    if (e.pointerType !== "touch") drag.down(e, tab.id);
                  }}
                  // The press leaves the focus where it is; the click gives it to the session's terminal.
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={() => {
                    activate(tab.id);
                    // Typing goes to the terminal, even after a click on the session already selected or Enter on it.
                    getSession(tab.id)?.focus();
                    closeSidebarOverlay();
                  }}
                  onAuxClick={(e) => {
                    if (e.button === 1) void closeSessionTab(tab.id);
                  }}
                >
                  <TabOsIcon tab={tab} />
                  <span className={s.label}>
                    <span className={s.title}>{tab.title}</span>
                    {number !== undefined && <span className={s.number}>{number}</span>}
                  </span>
                  <AiActivity slotId={tab.id} />
                  <Tooltip label={t("tabs.close")}>
                    <span
                      role="button"
                      tabIndex={-1}
                      className={s.close}
                      onClick={(e) => {
                        e.stopPropagation();
                        void closeSessionTab(tab.id);
                      }}
                    >
                      <Icon name="x" />
                    </span>
                  </Tooltip>
                </button>
              );
            })}
          </div>
        )}
      </div>
      {local.menu.anchor && (
        <Menu anchor={local.menu.anchor} entries={entries} onClose={local.menu.close} minWidth={220} />
      )}
    </div>
  );
}
