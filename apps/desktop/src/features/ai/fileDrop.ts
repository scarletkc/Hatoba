import { useEffect, useRef, type DragEvent, type RefObject } from "react";
import { isTauri } from "@/ipc/api";
import { useNativeFileDrop } from "@/lib/nativeDrop";

export interface PanelDrop {
  onFiles: (files: File[]) => void;
  onPaths: (paths: string[]) => void;
}

/**
 * In the browser the WebView's own drag and drop hands over the files. In the desktop app only their paths come
 * (`lib/nativeDrop.ts`); Rust reads those (`ai_read_dropped_files`), and only the paths of the window's last drop.
 */
export function usePanelFileDrop(panel: RefObject<HTMLElement | null>, enabled: boolean, drop: PanelDrop) {
  const [dragging, setDragging] = useNativeFileDrop(panel, enabled, drop.onPaths);
  const latest = useRef(drop);
  useEffect(() => {
    latest.current = drop;
  });

  const hasFiles = (e: DragEvent) => enabled && !isTauri() && e.dataTransfer.types.includes("Files");
  const handlers = {
    onDragEnter: (e: DragEvent) => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      setDragging(true);
    },
    onDragOver: (e: DragEvent) => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      e.dataTransfer.dropEffect = "copy";
    },
    onDragLeave: (e: DragEvent) => {
      if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setDragging(false);
    },
    onDrop: (e: DragEvent) => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      setDragging(false);
      const files = Array.from(e.dataTransfer.files);
      if (files.length > 0) latest.current.onFiles(files);
    },
  };
  return { dragging, handlers };
}
