/** Kept apart from the panel, which loads on demand, for the layout that makes room for it. */
export const PANEL_DEFAULT_WIDTH = 380;
export const PANEL_MIN = 300;
export const PANEL_MAX = 900;
/** The page or terminal beside the panel keeps at least this much. */
export const CONTENT_MIN = 480;

export const clampWidth = (w: number) => Math.round(Math.min(PANEL_MAX, Math.max(PANEL_MIN, w)));

/** As AiPanel.module.css lays it out in a content area `content` px wide: its min-width wins over its max-width. */
export function aiPanelWidth(content: number, pref: number): number {
  return Math.max(Math.min(PANEL_MIN, content), Math.min(clampWidth(pref || PANEL_DEFAULT_WIDTH), content - CONTENT_MIN));
}
