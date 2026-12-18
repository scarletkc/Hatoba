import type { RefObject } from "react";
import { useFileDropHandlers, type FileDropCallbacks } from "@/lib/useFileDrop";

export type PanelDrop = FileDropCallbacks;

/**
 * In the browser the WebView's own drag and drop hands over the files. In the desktop app only
 * their paths come (`lib/nativeDrop.ts`); Rust reads those (`ai_read_dropped_files`), and only the
 * paths of the window's last drop.
 */
export function usePanelFileDrop(panel: RefObject<HTMLElement | null>, enabled: boolean, drop: PanelDrop) {
  return useFileDropHandlers(panel, enabled, drop);
}
