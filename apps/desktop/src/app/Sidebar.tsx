import { useEffect, useRef, useState, type PointerEvent as ReactPointerEvent, type RefObject } from "react";
import { Icon, Tooltip } from "@hatoba/ui";
import { formatRelative, useT } from "@/i18n";
import type { SyncStatus } from "@/ipc/types";
import { cx } from "@/lib/cx";
import { AppButtons } from "./AppButtons";
import { SessionList } from "./SessionList";
import { AiActivity } from "./sessionParts";
import {
  SIDEBAR_DEFAULT_WIDTH,
  closeSidebarOverlay,
  edgeDrag,
  holdPeek,
  keepPeek,
  leavePeek,
  saveSidebar,
  useSidebar,
  useSidebarMode,
  widestFitting,
  type EdgeCursor,
} from "./sidebarLayout";
import { useApp, type Page } from "./store";
import { swallowClick } from "./tabDrag";
import { useTabs } from "./tabs";
import st from "./Sidebar.module.css";

type Key = "hosts" | "forwards" | "keys" | "snippets" | "sync";

function pageKey(page: Page): Key {
  switch (page.kind) {
    case "hosts":
    case "host-edit":
    case "telnet-edit":
    case "serial-edit":
      return "hosts";
    case "keys":
      return "keys";
    case "forwards":
      return "forwards";
    case "snippets":
      return "snippets";
    case "sync":
      return "sync";
  }
}

/**
 * Inline it is a column of the window's grid, on the window's surface: a background of its own would
 * lay a second translucent layer over Mica. Over the content it is opaque.
 */
export function Sidebar({ onNewTab }: { onNewTab: () => void }) {
  const t = useT();
  const mode = useSidebarMode();
  const page = useApp((st) => st.page);
  const sync = useApp((st) => st.sync);
  const onPages = useTabs((st) => st.active === "home");
  const [contentBelow, setContentBelow] = useState(false);
  const root = useRef<HTMLElement>(null);
  const current = pageKey(page);
  const status = syncFooterView(t, sync);
  useOverlayDismiss(root, mode === "overlay");

  const open = (key: Key, target: Page) => {
    // In front of a session, its own page's row goes back to the page as it was left, editor and group included.
    if (onPages || key !== current) useApp.getState().navigate(target);
    useTabs.getState().activate("home");
    if (mode === "overlay") focusOutOfSidebar();
    closeSidebarOverlay();
  };
  const selected = (key: Key) => onPages && current === key;

  const pageRow = (key: Key, icon: string, label: string, target: Page) => (
    // eslint-disable-next-line no-restricted-syntax -- a row of the list of pages
    <button
      type="button"
      className={cx(st.row, selected(key) && st.selected)}
      aria-current={selected(key) ? "page" : undefined}
      title={label}
      onClick={() => open(key, target)}
    >
      <Icon name={icon} className={st.icon} />
      <span className={st.label}>{label}</span>
      {current === key && <AiActivity slotId="home" />}
    </button>
  );

  return (
    <nav
      ref={root}
      // The window and the title row carry data-sidebar too, with the mode.
      data-sidebar-panel=""
      className={cx(st.sidebar, mode === "overlay" ? st.overlay : st.inline)}
      aria-label="Hatoba"
      onPointerEnter={holdPeek}
      onPointerLeave={leavePeek}
      onPointerDownCapture={keepPeek}
    >
      <div className={st.pages}>
        {pageRow("hosts", "hard-drives", t("hosts.title"), { kind: "hosts", group: null })}
        {pageRow("forwards", "arrows-left-right", t("sidebar.forwards"), { kind: "forwards", hostId: null })}
        {pageRow("keys", "key", t("sidebar.keys"), { kind: "keys" })}
        {pageRow("snippets", "brackets-curly", t("snippets.title"), { kind: "snippets" })}
      </div>
      <SessionList onNewTab={onNewTab} onContentBelow={setContentBelow} />
      <div className={cx(st.foot, contentBelow && st.footLifted)}>
        <Tooltip label={`${status.title}\n${status.sub}`}>
          {/* eslint-disable-next-line no-restricted-syntax -- a row like the pages above it */}
          <button
            type="button"
            className={cx(st.sync, selected("sync") && st.selected)}
            aria-label={t("sidebar.sync")}
            aria-current={selected("sync") ? "page" : undefined}
            onClick={() => open("sync", { kind: "sync" })}
          >
            <Icon name={status.icon} spin={status.spin} className={st.icon} color={status.color} />
            <span className={st.label}>{t("sidebar.sync")}</span>
            {current === "sync" && <AiActivity slotId="home" />}
          </button>
        </Tooltip>
        <AppButtons />
      </div>
      {mode === "inline" && (
        <div
          className={st.resize}
          role="separator"
          aria-orientation="vertical"
          aria-label={t("sidebar.resize")}
          title={t("sidebar.resize")}
          onPointerDown={(e) => dragEdge(e, root.current)}
          onDoubleClick={() => saveSidebar({ sidebar_width: SIDEBAR_DEFAULT_WIDTH })}
        />
      )}
    </nav>
  );
}

/** A focused row goes with the sidebar. The toggle, which brings the sidebar back, takes the focus instead. */
export function focusOutOfSidebar() {
  if (document.activeElement?.closest("[data-sidebar-panel]"))
    document.querySelector<HTMLElement>("[data-sidebar-toggle]")?.focus();
}

/** Over the content it closes on Escape or a press anywhere else. */
function useOverlayDismiss(root: RefObject<HTMLElement | null>, overlay: boolean) {
  useEffect(() => {
    if (!overlay) return;
    const onDown = (e: PointerEvent) => {
      const target = e.target instanceof Element ? e.target : null;
      if (!target || root.current?.contains(target)) return;
      // Its menu is outside it, and its toggle in the title row closes it on its own.
      if (target.closest('[role="menu"], [data-sidebar-toggle]')) return;
      closeSidebarOverlay();
    };
    // Before the terminal, which would take Escape for itself; a menu or a dialog in front takes it first.
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      if (document.activeElement?.closest('[role="menu"], [role="dialog"], [role="alertdialog"], [aria-modal="true"]'))
        return;
      // A peek leaves the focus where it was, so Escape still goes there, as to vi in the terminal.
      if (useSidebar.getState().peek && !root.current?.contains(document.activeElement)) return;
      e.preventDefault();
      e.stopPropagation();
      focusOutOfSidebar();
      closeSidebarOverlay();
    };
    window.addEventListener("pointerdown", onDown, true);
    document.addEventListener("keydown", onKey, true);
    return () => {
      window.removeEventListener("pointerdown", onDown, true);
      document.removeEventListener("keydown", onKey, true);
    };
  }, [root, overlay]);
}

const EDGE_CURSOR: Record<EdgeCursor, string | null> = {
  "col-resize": null,
  "e-resize": st.edgeNarrowest,
  "w-resize": st.edgeWidest,
};

/**
 * Past the snap point the sidebar unmounts with this handle in it, and mounts again on the way back, so the
 * drag listens on the window and measures the sidebar and the window once, as it starts.
 */
function dragEdge(e: ReactPointerEvent<HTMLElement>, sidebar: HTMLElement | null) {
  const frame = sidebar?.parentElement;
  if (e.button !== 0 || !sidebar || !frame) return;
  e.preventDefault();
  const { pointerId } = e;
  const box = sidebar.getBoundingClientRect();
  const offset = e.clientX - box.right;
  const prefs = useApp.getState().prefs;
  const widest = widestFitting(frame.clientWidth, prefs.ai_panel_open);
  const html = document.documentElement;
  let width: number | null = null;
  try {
    e.currentTarget.setPointerCapture(pointerId);
  } catch {
    // The pointer is gone; the window's listeners still end the drag.
  }
  html.classList.add(st.resizing);

  const move = (ev: PointerEvent) => {
    if (ev.pointerId !== pointerId) return;
    const next = edgeDrag(ev.clientX, box.left, offset, widest);
    for (const [cursor, className] of Object.entries(EDGE_CURSOR))
      if (className) html.classList.toggle(className, cursor === next.cursor);
    if (next.width === width) return;
    width = next.width;
    useSidebar.setState({ dragWidth: width });
  };
  const end = (ev: Event) => {
    if ("pointerId" in ev && ev.pointerId !== pointerId) return;
    window.removeEventListener("pointermove", move, true);
    window.removeEventListener("pointerup", end, true);
    window.removeEventListener("pointercancel", end, true);
    window.removeEventListener("blur", end);
    html.classList.remove(st.resizing, st.edgeNarrowest, st.edgeWidest);
    if (width === null) return;
    // The release lands on whatever is under the pointer now that the handle may be gone.
    if (ev.type === "pointerup") swallowClick();
    if (width === 0) saveSidebar({ sidebar_collapsed: true });
    else saveSidebar({ sidebar_width: width, sidebar_collapsed: false });
    useSidebar.setState({ dragWidth: null });
  };
  window.addEventListener("pointermove", move, true);
  window.addEventListener("pointerup", end, true);
  window.addEventListener("pointercancel", end, true);
  window.addEventListener("blur", end);
}

export function syncFooterView(t: ReturnType<typeof useT>, s: SyncStatus | null) {
  if (!s || s.kind === "none")
    return {
      icon: "cloud",
      color: "var(--fg2)",
      title: t("sync.footer.none"),
      sub: t("sync.footer.none_sub"),
      spin: false,
    };
  switch (s.state) {
    case "syncing":
      return {
        icon: "arrows-clockwise",
        color: "var(--accent)",
        title: t("sync.footer.syncing"),
        sub: s.pending > 0 ? t("sync.footer.syncing_sub", { n: s.pending }) : t("sync.footer.syncing_sub_idle"),
        spin: true,
      };
    case "offline":
      return {
        icon: "cloud-slash",
        color: "var(--fg2)",
        title: t("sync.footer.offline"),
        sub: s.pending > 0 ? t("sync.footer.offline_sub", { n: s.pending }) : t("sync.footer.offline_sub_none"),
        spin: false,
      };
    case "auth_failed":
      return {
        icon: "cloud-warning",
        color: "var(--orange)",
        title: t("sync.footer.auth"),
        sub: t("sync.footer.auth_sub"),
        spin: false,
      };
    case "token_failed":
      return {
        icon: "cloud-warning",
        color: "var(--orange)",
        title: t("sync.footer.token"),
        sub: t("sync.footer.token_sub"),
        spin: false,
      };
    case "error":
      return {
        icon: "cloud-warning",
        color: "var(--red)",
        title: t("sync.footer.error"),
        sub: t("sync.footer.error_sub"),
        spin: false,
      };
    case "paused":
      return {
        icon: "cloud-warning",
        color: "var(--orange)",
        title: t(
          s.worker?.update?.kind === "app_required"
            ? "sync.footer.appUpdate"
            : s.self_hosted
              ? "sync.footer.serverUpdate"
              : "sync.footer.workerUpdate",
        ),
        sub: s.pending > 0 ? t("sync.footer.paused_sub", { n: s.pending }) : t("sync.footer.paused_sub_none"),
        spin: false,
      };
    case "off":
      return {
        icon: "cloud",
        color: "var(--fg2)",
        title: t("sync.footer.none"),
        sub: t("sync.footer.none_sub"),
        spin: false,
      };
    default:
      if (s.conflicts > 0)
        return {
          icon: "warning-circle",
          color: "var(--orange)",
          title: t("sync.footer.conflict", { n: s.conflicts }),
          sub: t("sync.footer.conflict_sub"),
          spin: false,
        };
      return {
        icon: "cloud-check",
        color: "var(--green)",
        title: t("sync.footer.synced"),
        sub: t(s.self_hosted ? "sync.footer.synced_sub_server" : "sync.footer.synced_sub", {
          time: s.last_synced_at ? formatRelative(t.locale, s.last_synced_at) : t("time.never"),
        }),
        spin: false,
      };
  }
}
