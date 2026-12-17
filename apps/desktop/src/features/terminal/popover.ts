import type { RefObject } from "react";
import { useMenuPlace, type MenuAnchor } from "@hatoba/ui";
import { usePopup } from "@/lib/popup";

/** `onClose` gets `true` when closed from the keyboard, so typing can continue in the terminal. */
export function useStatusPopover(
  ref: RefObject<HTMLElement | null>,
  anchor: MenuAnchor,
  onClose: (restoreFocus: boolean) => void,
  trigger: string,
  measure: readonly unknown[],
): { pos: { left: number; top: number; transformOrigin: string }; locked: boolean } {
  const locked = usePopup(ref, onClose, { trigger });
  const pos = useMenuPlace(ref, anchor, measure);
  return { pos, locked };
}
