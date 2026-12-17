import { useEffect, useRef, type DragEvent, type RefObject } from "react";
import { isTauri } from "@/ipc/api";
import { useNativeFileDrop } from "./nativeDrop";

export interface FileDropCallbacks {
  onPaths: (paths: string[]) => void;
  onFiles: (files: File[]) => void;
}

/**
 * Shared file-drop hook for panels that accept local files. In the desktop app the webview emits
 * native paths (`lib/nativeDrop.ts`); in a plain browser HTML5 drag events deliver `File` objects.
 */
export function useFileDropHandlers(
  panel: RefObject<HTMLElement | null>,
  enabled: boolean,
  callbacks: FileDropCallbacks,
) {
  const [dragging, setDragging] = useNativeFileDrop(panel, enabled, callbacks.onPaths);
  const latest = useRef(callbacks);
  useEffect(() => {
    latest.current = callbacks;
  });

  const hasFiles = (e: DragEvent) => enabled && !isTauri() && e.dataTransfer.types.includes("Files");
  const handlers = isTauri()
    ? {}
    : {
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
