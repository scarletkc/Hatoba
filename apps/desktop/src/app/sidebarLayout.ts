import { useEffect, type RefObject } from "react";
import { create } from "zustand";
import { CONTENT_MIN, PANEL_MIN } from "@/features/ai/panelSize";
import { useApp } from "./store";

export const SIDEBAR_DEFAULT_WIDTH = 200;
export const SIDEBAR_MIN_WIDTH = 180;
export const SIDEBAR_MAX_WIDTH = 320;
/**
 * Past the narrowest width the edge holds still until the pointer is this far from the sidebar's
 * left edge, then the sidebar folds away: half its narrowest width, as in VS Code and NSSplitView.
 */
export const SIDEBAR_SNAP = SIDEBAR_MIN_WIDTH / 2;
/** So the sidebar doesn't come and go at the one width where it just fits. */
const RESTORE_MARGIN = 32;

export const clampSidebarWidth = (w: number) => Math.round(Math.min(SIDEBAR_MAX_WIDTH, Math.max(SIDEBAR_MIN_WIDTH, w)));

/**
 * The room the page or terminal has beside a sidebar `sidebar` px wide, in a window `frame` px wide.
 * The AI panel gives way down to its narrowest before the page goes under its own, so the panel
 * counts at that width: its preferred width would keep a folded sidebar from coming back until the
 * window had room for the panel at full width as well.
 */
function room(frame: number, sidebar: number, aiOpen: boolean): number {
  return frame - sidebar - (aiOpen ? PANEL_MIN : 0);
}

/** Once the sidebar has folded away it needs a little more room to come back. */
export function sidebarFits(frame: number, sidebar: number, aiOpen: boolean, folded: boolean): boolean {
  return room(frame, sidebar, aiOpen) >= CONTENT_MIN + (folded ? RESTORE_MARGIN : 0);
}

/** The widest the sidebar can be dragged while it still fits. */
export function widestFitting(frame: number, aiOpen: boolean): number {
  return Math.max(SIDEBAR_MIN_WIDTH, Math.min(SIDEBAR_MAX_WIDTH, room(frame, 0, aiOpen) - CONTENT_MIN));
}

/** A one-way arrow at either end says which way the edge can still go, as NSSplitView shows. */
export type EdgeCursor = "col-resize" | "e-resize" | "w-resize";

/**
 * The sidebar's width with its edge dragged to `pointer`, grabbed `offset` px right of the edge, for a
 * sidebar whose left edge is at `left`: 0 once it folds away.
 */
export function edgeDrag(
  pointer: number,
  left: number,
  offset: number,
  widest: number,
): { width: number; cursor: EdgeCursor } {
  if (pointer - left < SIDEBAR_SNAP) return { width: 0, cursor: "e-resize" };
  const width = Math.round(pointer - left - offset);
  if (width <= SIDEBAR_MIN_WIDTH) return { width: SIDEBAR_MIN_WIDTH, cursor: "e-resize" };
  if (width >= widest) return { width: widest, cursor: "w-resize" };
  return { width, cursor: "col-resize" };
}

interface SidebarState {
  /** While the edge is dragged: the width shown, 0 once past the snap point. */
  dragWidth: number | null;
  /** The window has no room for it beside the content, so it is folded away; the prefs don't change. */
  narrow: boolean;
  /** Shown over the content while narrow, from the toggle. */
  overlay: boolean;
}

export const useSidebar = create<SidebarState>(() => ({ dragWidth: null, narrow: false, overlay: false }));

export type SidebarMode = "inline" | "overlay" | "hidden";

export function useSidebarMode(): SidebarMode {
  const collapsed = useApp((st) => st.prefs.sidebar_collapsed);
  const dragWidth = useSidebar((st) => st.dragWidth);
  const narrow = useSidebar((st) => st.narrow);
  const overlay = useSidebar((st) => st.overlay);
  if (dragWidth === 0) return "hidden";
  if (dragWidth !== null) return "inline";
  if (narrow) return overlay ? "overlay" : "hidden";
  return collapsed ? "hidden" : "inline";
}

export function useSidebarWidth(): number {
  const pref = useApp((st) => st.prefs.sidebar_width);
  const dragWidth = useSidebar((st) => st.dragWidth);
  return dragWidth || clampSidebarWidth(pref || SIDEBAR_DEFAULT_WIDTH);
}

export function saveSidebar(patch: { sidebar_width?: number; sidebar_collapsed?: boolean }) {
  const app = useApp.getState();
  const next = { ...app.prefs, ...patch };
  if (next.sidebar_width === app.prefs.sidebar_width && next.sidebar_collapsed === app.prefs.sidebar_collapsed) return;
  void app.setPrefs(next).catch(() => {});
}

/** The title row's toggle: over the content while the window is narrow, else in its place. */
export function toggleSidebar() {
  const { narrow, overlay } = useSidebar.getState();
  if (narrow) useSidebar.setState({ overlay: !overlay });
  else saveSidebar({ sidebar_collapsed: !useApp.getState().prefs.sidebar_collapsed });
}

export const closeSidebarOverlay = () => useSidebar.setState({ overlay: false });

/** Folds the sidebar away while `frame` (the window's element) has no room for it, AI panel included. */
export function useSidebarAutoFold(frame: RefObject<HTMLElement | null>) {
  const width = useSidebarWidth();
  const aiOpen = useApp((st) => st.prefs.ai_panel_open);
  useEffect(() => {
    const el = frame.current;
    if (!el) return;
    const check = () => {
      // Dragging is held to widths that fit.
      if (useSidebar.getState().dragWidth !== null) return;
      const { narrow } = useSidebar.getState();
      const fits = sidebarFits(el.clientWidth, width, aiOpen, narrow);
      if (fits === narrow) useSidebar.setState({ narrow: !fits, overlay: false });
    };
    check();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(check);
    observer.observe(el);
    return () => observer.disconnect();
  }, [frame, width, aiOpen]);
}
