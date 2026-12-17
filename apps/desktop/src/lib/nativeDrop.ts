import { useEffect, useRef, useState, type RefObject } from "react";
import { useApp } from "@/app/store";
import { isTauri } from "@/ipc/api";
import { isDropInside } from "@/lib/dropPoint";

/**
 * In the desktop app the webview takes file drops itself (`onDragDropEvent`) and gives only their paths, with positions
 * that `dropPoint.ts` converts. Returns whether files are dragged over `panel`, which the caller also sets for the
 * browser's own drag and drop.
 */
export function useNativeFileDrop(
  panel: RefObject<HTMLElement | null>,
  enabled: boolean,
  onPaths: (paths: string[]) => void,
) {
  const [dragging, setDragging] = useState(false);
  const latest = useRef(onPaths);
  useEffect(() => {
    latest.current = onPaths;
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
            if (inside(payload.position) && payload.paths.length > 0) latest.current(payload.paths);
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

  return [dragging, setDragging] as const;
}
