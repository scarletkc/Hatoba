import { useEffect, useLayoutEffect, useState, type PointerEvent as ReactPointerEvent } from "react";
import { motion } from "@/lib/motion";
import { useTabs, type SessionTab } from "./tabs";

const DRAG_THRESHOLD = 4;
const slideMs = () => motion("--motion-fast").duration;

export interface Slot {
  left: number;
  width: number;
}

/**
 * Edges rather than its middle, so a wide tab held against the end of the strip still passes a narrow
 * last tab.
 */
export function dropIndex(slots: Slot[], from: number, left: number): number {
  const right = left + slots[from].width;
  let index = from;
  slots.forEach((slot, i) => {
    const middle = slot.left + slot.width / 2;
    if (i > from && right > middle) index++;
    if (i < from && left < middle) index--;
  });
  return index;
}

export function shiftOf(i: number, from: number, to: number, step: number): number {
  if (from < i && i <= to) return -step;
  if (to <= i && i < from) return step;
  return 0;
}

interface Drag {
  id: string;
  el: HTMLElement;
  pointerId: number;
  startX: number;
  started: boolean;
  items: HTMLElement[];
  ids: string[];
  slots: Slot[];
  from: number;
  to: number;
  dx: number;
  step: number;
}

function translate(el: HTMLElement, dx: number) {
  el.style.transform = dx ? `translateX(${dx}px)` : "";
}

/**
 * Follows a press over the whole window until the returned function is called; leaving the window cancels it. `key`
 * sees keys before the page does.
 */
export function followPress(on: {
  move: (e: PointerEvent) => void;
  up: (e: PointerEvent) => void;
  cancel: () => void;
  key: (e: KeyboardEvent) => void;
}): () => void {
  window.addEventListener("pointermove", on.move);
  window.addEventListener("pointerup", on.up);
  window.addEventListener("pointercancel", on.cancel);
  window.addEventListener("keydown", on.key, true);
  window.addEventListener("blur", on.cancel);
  return () => {
    window.removeEventListener("pointermove", on.move);
    window.removeEventListener("pointerup", on.up);
    window.removeEventListener("pointercancel", on.cancel);
    window.removeEventListener("keydown", on.key, true);
    window.removeEventListener("blur", on.cancel);
  };
}

/** The click that ends a drag lands on what was dragged, or beside it; it must not act. */
export function swallowClick() {
  const swallow = (e: MouseEvent) => {
    e.stopPropagation();
    e.preventDefault();
  };
  window.addEventListener("click", swallow, { capture: true, once: true });
  window.setTimeout(() => window.removeEventListener("click", swallow, { capture: true }), 0);
}

/**
 * It takes no part in HTML drag and drop, which Tauri's file drop takes over on Windows. As in
 * browsers, pressing a tab brings it to the front, so the drag measures the tabs as they show with it
 * in front.
 */
export class TabDrag {
  private drag: Drag | null = null;
  private unfollow: (() => void) | null = null;
  private landing: { el: HTMLElement; items: HTMLElement[]; left: number } | null = null;
  private slide: { els: HTMLElement[]; timer: number } | null = null;

  down = (e: ReactPointerEvent<HTMLElement>, id: string) => {
    if (e.button !== 0 || this.drag) return;
    const close = (e.target as Element).closest('[role="button"]');
    if (close && e.currentTarget.contains(close)) return;
    useTabs.getState().activate(id);
    this.drag = {
      id,
      el: e.currentTarget,
      pointerId: e.pointerId,
      startX: e.clientX,
      started: false,
      items: [],
      ids: [],
      slots: [],
      from: 0,
      to: 0,
      dx: 0,
      step: 0,
    };
    this.unfollow = followPress({ move: this.move, up: this.up, cancel: this.cancel, key: this.key });
  };

  rendered(tabs: SessionTab[]) {
    const d = this.drag;
    if (d && !tabs.some((t) => t.id === d.id)) this.cancel();
    else if (d?.started && (tabs.length !== d.ids.length || tabs.some((t, i) => t.id !== d.ids[i]))) this.cancel();
    const landing = this.landing;
    if (!landing) return;
    this.landing = null;
    for (const item of landing.items) {
      item.style.transition = "";
      translate(item, 0);
    }
    this.slideHome(landing.el, landing.left - landing.el.getBoundingClientRect().left, []);
  }

  private move = (e: PointerEvent) => {
    const d = this.drag;
    if (!d || e.pointerId !== d.pointerId) return;
    const dx = e.clientX - d.startX;
    if (!d.started) {
      if (Math.abs(dx) < DRAG_THRESHOLD) return;
      if (!this.start(d)) {
        this.cancel();
        return;
      }
    }
    const { slots, from } = d;
    const last = slots[slots.length - 1];
    d.dx = Math.min(
      Math.max(dx, slots[0].left - slots[from].left),
      last.left + last.width - slots[from].left - slots[from].width,
    );
    translate(d.el, d.dx);
    const to = dropIndex(slots, from, slots[from].left + d.dx);
    if (to === d.to) return;
    d.to = to;
    d.items.forEach((item, i) => {
      if (i !== from) translate(item, shiftOf(i, from, to, d.step));
    });
  };

  private start(d: Drag): boolean {
    this.endSlide();
    const strip = d.el.parentElement;
    if (!strip) return false;
    d.items = Array.from(strip.querySelectorAll<HTMLElement>(":scope > [data-tab-id]"));
    if (!d.items.includes(d.el)) return false;
    d.ids = d.items.map((item) => item.dataset.tabId!);
    d.slots = d.items.map((item) => {
      const r = item.getBoundingClientRect();
      return { left: r.left, width: r.width };
    });
    d.from = d.to = d.items.indexOf(d.el);
    d.step = d.slots[d.from].width + (parseFloat(getComputedStyle(strip).columnGap) || 0);
    d.started = true;
    d.el.dataset.dragging = "";
    const ms = slideMs();
    for (const item of d.items) if (item !== d.el) item.style.transition = `transform ${ms}ms var(--ease-out)`;
    try {
      d.el.setPointerCapture(d.pointerId);
    } catch {
      // The pointer is gone; the window's listeners still end the drag.
    }
    return true;
  }

  private up = (e: PointerEvent) => {
    const d = this.drag;
    if (!d || e.pointerId !== d.pointerId) return;
    this.stop();
    if (!d.started) return;
    swallowClick();
    const tabs = useTabs.getState().tabs;
    if (d.to !== d.from) useTabs.getState().moveTab(d.id, d.to);
    if (useTabs.getState().tabs === tabs) {
      this.putBack(d);
      return;
    }
    // The tabs stay where they show until the store's order is on screen (`rendered`).
    this.landing = { el: d.el, items: d.items, left: d.slots[d.from].left + d.dx };
  };

  private key = (e: KeyboardEvent) => {
    if (e.key !== "Escape" || !this.drag?.started) return;
    e.preventDefault();
    e.stopPropagation();
    this.cancel();
  };

  cancel = () => {
    const d = this.drag;
    if (!d) return;
    this.stop();
    if (!d.started) return;
    try {
      d.el.releasePointerCapture(d.pointerId);
    } catch {
      // Already released.
    }
    this.putBack(d);
  };

  private stop() {
    this.drag = null;
    this.unfollow?.();
    this.unfollow = null;
  }

  private putBack(d: Drag) {
    const others = d.items.filter((item) => item !== d.el);
    for (const item of others) translate(item, 0);
    this.slideHome(d.el, d.dx, others);
  }

  private slideHome(el: HTMLElement, dx: number, others: HTMLElement[]) {
    el.style.transition = "none";
    translate(el, dx);
    void el.offsetWidth; // Starts the slide from `dx`.
    const ms = slideMs();
    el.style.transition = `transform ${ms}ms var(--ease-out)`;
    translate(el, 0);
    const els = [el, ...others];
    this.slide = { els, timer: window.setTimeout(() => this.endSlide(), ms) };
  }

  private endSlide() {
    if (!this.slide) return;
    window.clearTimeout(this.slide.timer);
    for (const el of this.slide.els) {
      el.style.transition = "";
      translate(el, 0);
      delete el.dataset.dragging;
    }
    this.slide = null;
  }

  dispose() {
    this.cancel();
    this.endSlide();
  }
}

export function useTabDrag(tabs: SessionTab[]): TabDrag {
  const [drag] = useState(() => new TabDrag());
  useLayoutEffect(() => drag.rendered(tabs), [drag, tabs]);
  useEffect(() => () => drag.dispose(), [drag]);
  return drag;
}
