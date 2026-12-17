import { useEffect, useRef, type DragEvent, type RefObject } from "react";
import { isTauri } from "@/ipc/api";
import { useNativeFileDrop } from "@/lib/nativeDrop";

/** In the browser only the names of the files come, which is enough for the mock backend. */
export function useFileDrop(panel: RefObject<HTMLElement | null>, enabled: boolean, onDrop: (paths: string[]) => void) {
  const [dragging, setDragging] = useNativeFileDrop(panel, enabled, onDrop);
  const latest = useRef(onDrop);
  useEffect(() => {
    latest.current = onDrop;
  });

  const html5 = isTauri()
    ? {}
    : {
        onDragEnter: (e: DragEvent) => {
          if (!enabled || !e.dataTransfer.types.includes("Files")) return;
          e.preventDefault();
          setDragging(true);
        },
        onDragOver: (e: DragEvent) => {
          if (!enabled || !e.dataTransfer.types.includes("Files")) return;
          e.preventDefault();
        },
        onDragLeave: (e: DragEvent) => {
          if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setDragging(false);
        },
        onDrop: (e: DragEvent) => {
          if (!enabled) return;
          e.preventDefault();
          setDragging(false);
          const names = Array.from(e.dataTransfer.files, (f) => f.name);
          if (names.length > 0) latest.current(names);
        },
      };

  return { dragging, html5 };
}
