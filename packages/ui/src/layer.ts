import { useLayoutEffect, type RefObject } from "react";
import { create } from "zustand";

/*
 * What every layer over the app shares: menus, dialogs, toasts and tooltips. Kept apart from the
 * components, so a control can open a layer without importing the module of the overlays, which
 * imports the controls.
 */

// Overlays render into document.body, outside the app that a lock screen hides, so they hide
// themselves while the app is locked (setOverlaysLocked).
export const useLockStore = create<{ locked: boolean }>(() => ({ locked: false }));

export const useOverlaysLocked = () => useLockStore((st) => st.locked);

// Copies still fading out, which go at once when the app locks.
const ghosts = new Set<HTMLElement>();
useLockStore.subscribe(({ locked }) => {
  if (!locked) return;
  for (const ghost of ghosts) ghost.remove();
  ghosts.clear();
});

const LAYER_ROLES = new Set(["dialog", "alertdialog", "menu", "listbox", "status", "tooltip"]);

/**
 * Lets an overlay animate out after React has removed it. Overlays unmount the moment their owner
 * stops rendering them, so a copy of their last frame takes their place, inert, while the styles for
 * `[data-closing]` play, and goes once those animations end. The copy fades from the opacity the
 * overlay had, so one closed before it finished appearing leaves nothing behind. `shown` is false
 * while the overlay renders nothing. Nothing stays behind while the app locks, and nothing is
 * copied where the browser has no animations to play (tests).
 */
export function useExitAnimation(ref: RefObject<HTMLElement | null>, shown = true) {
  useLayoutEffect(() => {
    const node = ref.current;
    if (!shown || !node || typeof node.getAnimations !== "function") return;
    return () => {
      const parent = node.parentNode;
      const next = node.nextSibling;
      const opacity = parent ? getComputedStyle(node).opacity : "0";
      // Development mode also runs this while the element stays, to run the effect twice; by the
      // microtask, React has removed an element that really unmounted.
      queueMicrotask(() => {
        if (node.isConnected || !parent?.isConnected || opacity === "0" || useLockStore.getState().locked) return;
        const ghost = node.cloneNode(true) as HTMLElement;
        ghost.inert = true;
        ghost.setAttribute("aria-hidden", "true");
        ghost.style.pointerEvents = "none";
        ghost.style.opacity = opacity;
        for (const el of [ghost, ...ghost.querySelectorAll("[id]")]) el.removeAttribute("id");
        // No longer a layer: code that looks for the open dialogs, menus or tooltips passes over it.
        for (const el of [ghost, ...ghost.querySelectorAll("[role]")]) {
          if (!LAYER_ROLES.has(el.getAttribute("role") ?? "")) continue;
          el.removeAttribute("role");
          el.removeAttribute("aria-modal");
        }
        ghost.setAttribute("data-closing", "");
        parent.insertBefore(ghost, next?.parentNode === parent ? next : null);
        ghosts.add(ghost);
        const done = () => {
          ghost.remove();
          ghosts.delete(ghost);
        };
        // Not the ones that loop, such as a spinner inside it: they never finish.
        const animations = ghost
          .getAnimations({ subtree: true })
          .filter((a) => Number.isFinite(a.effect?.getComputedTiming().endTime));
        if (!animations.length) done();
        else void Promise.allSettled(animations.map((a) => a.finished)).then(done);
      });
    };
  }, [ref, shown]);
}

/**
 * The part of the viewport that menus and popovers stay inside. While the app paints its own window
 * chrome (`:root[data-floating]`, as Hatoba does on Linux), the viewport also covers the transparent
 * margin around the window surface (`--win-pad`), where clicks pass through to the desktop or start a
 * resize. The margin is `--win-pad-px` window pixels, which the interface zoom (`--ui-zoom`) divides
 * into CSS pixels.
 */
export function windowSurface(): { left: number; top: number; right: number; bottom: number } {
  const root = document.documentElement;
  const css = getComputedStyle(root);
  const zoom = parseFloat(css.getPropertyValue("--ui-zoom")) || 1;
  const pad = root.hasAttribute("data-floating") ? (parseFloat(css.getPropertyValue("--win-pad-px")) || 0) / zoom : 0;
  return { left: pad, top: pad, right: window.innerWidth - pad, bottom: window.innerHeight - pad };
}
