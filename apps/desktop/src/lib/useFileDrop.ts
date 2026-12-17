import { useEffect, useRef, useState, type DragEvent, type RefObject } from "react";
import { useApp } from "@/app/store";
import { isTauri } from "@/ipc/api";
import { isDropInside } from "./dropPoint";

export interface FileDropCallbacks {
  onPaths: (paths: string[]) => void;
  onFiles: (files: File[]) => void;
}

/**
 * Shared file-drop hook for panels that accept local files. In the desktop app the webview emits
 * native paths (`onDragDropEvent`, with coordinates converted by `lib/dropPoint.ts`); in a plain
 * browser HTML5 drag events deliver `File` objects instead.
 */
export function useFileDropHandlers(
  panel: RefObject<HTMLElement | null>,
  enabled: boolean,
  callbacks: FileDropCallbacks,
) {
  const [dragging, setDragging] = useState(false);
  const latest = useRef(callbacks);
  useEffect(() => {
    latest.current = callbacks;
  });

  useEffect(() => {
    if (!isTauri() || !enabled) return;
    let cancelled = false;
    let unlisten: (() => void) | undefined;

    const inside = (pos: { x: number; y: number }) => {
      const { info, zoom } = useApp.getState();
      return isDropInside(
        panel.current?.getBoundingClientRect(),
        pos,
        info.platform,
        window.devicePixelRatio,
        zoom.zoom / 100,
      );
    };

    void import("@tauri-apps/api/webview")
      .then(({ getCurrentWebview }) =>
        getCurrentWebview().onDragDropEvent(({ payload }) => {
          if (payload.type === "leave") setDragging(false);
          else if (payload.type === "drop") {
            setDragging(false);
            if (inside(payload.position) && payload.paths.length > 0) latest.current.onPaths(payload.paths);
          } else setDragging(inside(payload.position));
        }),
      )
      .then((un) => {
        if (cancelled) un();
        else unlisten = un;
      })
      .catch(() => {});
    return () => {
      cancelled = true;
      unlisten?.();
      setDragging(false);
    };
  }, [enabled, panel]);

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
