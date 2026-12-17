import { useEffect, type RefObject } from "react";
import { useExitAnimation, useOverlaysLocked } from "@hatoba/ui";

/**
 * Closes a popup on a press outside it, on Escape, when the window loses focus and when the app
 * locks, and returns whether it is locked. A press on an element matching `trigger` is left to the
 * button, which toggles the popup itself: closing here would make its click reopen it. `onClose`
 * gets `true` when closed from the keyboard. `swallowEscape` keeps that Escape from what is under
 * the popup.
 */
export function usePopup(
  ref: RefObject<HTMLElement | null>,
  onClose: (restoreFocus: boolean) => void,
  { trigger, swallowEscape = false }: { trigger?: string; swallowEscape?: boolean } = {},
): boolean {
  const locked = useOverlaysLocked();
  useExitAnimation(ref, !locked);

  useEffect(() => {
    if (locked) onClose(false);
  }, [locked, onClose]);

  useEffect(() => {
    const onDown = (e: MouseEvent) => {
      const target = e.target as Element;
      if (ref.current && !ref.current.contains(target) && !(trigger && target.closest?.(trigger))) onClose(false);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      if (swallowEscape) e.stopPropagation();
      onClose(true);
    };
    const close = () => onClose(false);
    window.addEventListener("mousedown", onDown, true);
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("blur", close);
    return () => {
      window.removeEventListener("mousedown", onDown, true);
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener("blur", close);
    };
  }, [ref, onClose, trigger, swallowEscape]);

  return locked;
}
