import type { PointerEvent, RefObject } from "react";
import s from "./PanelResizer.module.css";

/** The left edge of a panel on the right of its container, which drags to resize the panel. */
export function PanelResizer({
  panel,
  label,
  fit,
  onDrag,
  onEnd,
  onReset,
}: {
  panel: RefObject<HTMLElement | null>;
  label: string;
  /** The width the panel takes when dragged to `width` in a container `room` pixels wide. */
  fit(width: number, room: number): number;
  onDrag(width: number): void;
  /** Called once the drag ends, with the width it left the panel. */
  onEnd(width: number): void;
  onReset(): void;
}) {
  const onPointerDown = (e: PointerEvent<HTMLDivElement>) => {
    const el = panel.current;
    if (e.button !== 0 || !el) return;
    e.preventDefault();
    const handle = e.currentTarget;
    const startX = e.clientX;
    const startWidth = el.getBoundingClientRect().width;
    const room = el.parentElement?.clientWidth ?? Infinity;
    let width = fit(startWidth, room);
    handle.setPointerCapture(e.pointerId);
    document.documentElement.classList.add(s.resizing);
    const move = (ev: globalThis.PointerEvent) => {
      width = fit(startWidth + (startX - ev.clientX), room);
      onDrag(width);
    };
    const end = () => {
      handle.removeEventListener("pointermove", move);
      handle.removeEventListener("pointerup", end);
      handle.removeEventListener("pointercancel", end);
      document.documentElement.classList.remove(s.resizing);
      onEnd(width);
    };
    handle.addEventListener("pointermove", move);
    handle.addEventListener("pointerup", end);
    handle.addEventListener("pointercancel", end);
  };

  return (
    <div
      className={s.resize}
      role="separator"
      aria-orientation="vertical"
      aria-label={label}
      title={label}
      onPointerDown={onPointerDown}
      onDoubleClick={onReset}
    />
  );
}
