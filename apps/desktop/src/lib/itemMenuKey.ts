import type { KeyboardEvent } from "react";
import type { MenuAnchor } from "@hatoba/ui";

/**
 * Shift+F10 and the Menu key on a list that keeps the focus itself: `open` opens the menu of the selected row
 * `id`, a `[role="option"][data-id]`, at the place it is given, once the row is in view. Without one nothing
 * opens. Returns whether it was one of these keys. In a field or on a button in the list they stay the web
 * view's to handle.
 *
 * It acts on the key press rather than on the `contextmenu` event the web view may make of it: that event has
 * the list as its target, as a right-click beside the rows does, or whatever lies under the point the engine
 * picks, and on macOS there is none.
 */
export function openItemMenuByKey(
  e: KeyboardEvent,
  list: HTMLElement | null,
  id: string | null,
  open: (id: string, at: MenuAnchor) => void,
): boolean {
  if (!list || e.target !== list || e.ctrlKey || e.altKey || e.metaKey) return false;
  if (e.key !== "ContextMenu" && !(e.key === "F10" && e.shiftKey)) return false;
  e.preventDefault();
  if (e.repeat) return true;
  swallowContextMenu(e.key);
  if (id === null) return true;
  const row = list.querySelector(`[role="option"][data-id="${CSS.escape(id)}"]`);
  if (row) {
    row.scrollIntoView({ block: "nearest" });
    const { left, top, bottom } = row.getBoundingClientRect();
    open(id, { x: left, y: bottom, above: top });
  }
  return true;
}

/**
 * Until `key` is released: on Windows the web view sends `contextmenu` only then, whatever became of the key
 * press, and to what has the focus by that time.
 */
function swallowContextMenu(key: string) {
  const swallow = (e: Event) => {
    e.preventDefault();
    e.stopImmediatePropagation();
  };
  const done = () => {
    window.removeEventListener("contextmenu", swallow, true);
    window.removeEventListener("keyup", released, true);
    window.removeEventListener("pointerdown", pressed, true);
    window.removeEventListener("blur", done);
  };
  // The event follows the release.
  const released = (e: globalThis.KeyboardEvent) => {
    if (e.key === key) setTimeout(done);
  };
  // A right-click opens a menu of its own; a left click with the key still held leaves its event to come.
  const pressed = (e: PointerEvent) => {
    if (e.button !== 0 || e.ctrlKey || e.pointerType !== "mouse") done();
  };
  window.addEventListener("contextmenu", swallow, true);
  window.addEventListener("keyup", released, true);
  window.addEventListener("pointerdown", pressed, true);
  // The release goes to another window.
  window.addEventListener("blur", done);
}
