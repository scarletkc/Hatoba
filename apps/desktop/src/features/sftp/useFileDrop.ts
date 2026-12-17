import type { RefObject } from "react";
import { useFileDropHandlers } from "@/lib/useFileDrop";

/**
 * In the app the webview hands us native file paths (`lib/nativeDrop.ts`); in a plain browser HTML5
 * events give file names, which is enough for the mock backend.
 */
export function useFileDrop(panel: RefObject<HTMLElement | null>, enabled: boolean, onDrop: (paths: string[]) => void) {
  const { dragging, handlers: html5 } = useFileDropHandlers(panel, enabled, {
    onPaths: onDrop,
    onFiles: (files) => onDrop(files.map((f) => f.name)),
  });
  return { dragging, html5 };
}
