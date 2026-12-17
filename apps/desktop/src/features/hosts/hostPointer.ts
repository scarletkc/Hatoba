import {
  useEffect,
  useLayoutEffect,
  useState,
  type MouseEvent as ReactMouseEvent,
  type PointerEvent as ReactPointerEvent,
} from "react";
import { followPress, swallowClick } from "@/app/tabDrag";

const DRAG_THRESHOLD = 4;
const EDGE = 40;
const MAX_SCROLL = 18;
const GHOST_ROWS = 5;
const GHOST_CARDS = 3;
const STACK_STEP = 6;

export interface Box {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

export interface Place extends Box {
  id: string;
}

export type Layout = "rows" | "grid";

export type BoxMode = "replace" | "add" | "toggle";

export function hostsInBox(places: Place[], box: Box): string[] {
  return places
    .filter((p) => p.left < box.right && p.right > box.left && p.top < box.bottom && p.bottom > box.top)
    .map((p) => p.id);
}

export function clipBox(box: Box, within: Box): Box | null {
  const left = Math.max(box.left, within.left);
  const top = Math.max(box.top, within.top);
  const right = Math.min(box.right, within.right);
  const bottom = Math.min(box.bottom, within.bottom);
  return right > left && bottom > top ? { left, top, right, bottom } : null;
}

export function boxSelection(start: string[], inBox: string[], mode: BoxMode): string[] {
  if (mode === "replace") return inBox;
  const boxed = new Set(inBox);
  const kept = start.filter((id) => !boxed.has(id));
  if (mode === "add") return [...kept, ...inBox];
  const had = new Set(start);
  return [...kept, ...inBox.filter((id) => !had.has(id))];
}

export function dropBefore(places: Place[], x: number, y: number, layout: Layout): string | null {
  const next = places.find((p) =>
    layout === "rows" ? (p.top + p.bottom) / 2 > y : p.top > y || (p.bottom >= y && (p.left + p.right) / 2 > x),
  );
  return next?.id ?? null;
}

export function dropLine(places: Place[], before: string | null, y: number, layout: Layout, gap: number): Box | null {
  if (places.length === 0) return null;
  const i = before === null ? places.length : places.findIndex((p) => p.id === before);
  if (i < 0) return null;
  const next = places[i] as Place | undefined;
  const prev = places[i - 1] as Place | undefined;
  if (layout === "rows") {
    const at = next ? next.top : prev!.bottom;
    const { left, right } = next ?? prev!;
    return { left, right, top: at - 1, bottom: at + 1 };
  }
  const endOfRow = !next || (prev !== undefined && prev.top !== next.top && y < next.top);
  const card = endOfRow ? prev! : next;
  const at = endOfRow ? card.right + gap / 2 : card.left - gap / 2;
  return { left: at - 1, right: at + 1, top: card.top, bottom: card.bottom };
}

/** Each is read at the time, so it can change between presses. */
export interface PointerSite {
  list(): HTMLElement | null;
  layout(): Layout;
  hostIds(): string[];
  selected(): string[];
  canMove(): boolean;
  mac(): boolean;
  boxSelect(ids: string[]): void;
  pick(id: string): void;
  drop(moving: string[], before: string | null): void;
  classes: { box: string; line: string; ghost: string; count: string };
}

interface Press {
  pointerId: number;
  kind: "box" | "move";
  origin: { x: number; y: number };
  client: { x: number; y: number };
  started: boolean;
  el: HTMLElement | null;
  mode: BoxMode;
  start: string[];
  shown: string[];
  moving: string[];
  before: string | null;
  grab: { x: number; y: number };
  overlays: HTMLElement[];
  ghost: HTMLElement | null;
  dimmed: HTMLElement[];
  frame: number;
}

function contentPoint(list: HTMLElement, x: number, y: number): { x: number; y: number } {
  const r = list.getBoundingClientRect();
  return { x: x - r.left - list.clientLeft + list.scrollLeft, y: y - r.top - list.clientTop + list.scrollTop };
}

function shownPart(list: HTMLElement): Box {
  const head = Array.from(list.children).find((el) => getComputedStyle(el).position === "sticky");
  const covered = head ? head.getBoundingClientRect().bottom - list.getBoundingClientRect().top - list.clientTop : 0;
  return {
    left: list.scrollLeft,
    top: list.scrollTop + Math.max(0, covered),
    right: list.scrollLeft + list.clientWidth,
    bottom: list.scrollTop + list.clientHeight,
  };
}

/**
 * The click that the release of a press ended with Escape makes must not act either: beside the hosts it would select
 * none. A press that begins first means the release was missed, outside the window.
 */
function swallowRelease(pointerId: number) {
  const done = () => {
    window.removeEventListener("pointerup", up, true);
    window.removeEventListener("pointerdown", done, true);
  };
  const up = (e: PointerEvent) => {
    if (e.pointerId !== pointerId) return;
    done();
    swallowClick();
  };
  window.addEventListener("pointerup", up, true);
  window.addEventListener("pointerdown", done, true);
}

function place(el: HTMLElement, box: Box) {
  el.style.left = `${box.left}px`;
  el.style.top = `${box.top}px`;
  el.style.width = `${box.right - box.left}px`;
  el.style.height = `${box.bottom - box.top}px`;
}

/** A press on a list, not on a control in it, leaves the keys to the list rather than selecting text. */
export function focusListOnPress(e: ReactMouseEvent, list: HTMLElement | null) {
  if (e.button !== 0 || (e.target as Element).closest("button, a, input, textarea, select")) return;
  e.preventDefault();
  list?.focus({ preventScroll: true });
}

/** Both take no part in HTML drag and drop, which Tauri's file drop takes over on Windows. */
export class HostPointer {
  private press: Press | null = null;
  private unfollow: (() => void) | null = null;

  constructor(private site: PointerSite) {}

  rendered(site: PointerSite) {
    this.site = site;
  }

  down = (e: ReactPointerEvent<HTMLElement>) => {
    if (e.button !== 0 || e.pointerType === "touch" || this.press) return;
    const target = e.target as Element;
    if (target.closest("button, a, input, textarea, select, [role='button']")) return;
    const list = this.site.list();
    if (!list) return;
    const option = target.closest<HTMLElement>('[role="option"][data-id]');
    if (option) {
      const modified = e.shiftKey || e.altKey || e.ctrlKey || e.metaKey;
      if (modified || !this.site.canMove() || !this.site.hostIds().includes(option.dataset.id!)) return;
    }
    const add = this.site.mac() ? e.metaKey : e.ctrlKey;
    const r = option?.getBoundingClientRect();
    this.press = {
      pointerId: e.pointerId,
      kind: option ? "move" : "box",
      origin: contentPoint(list, e.clientX, e.clientY),
      client: { x: e.clientX, y: e.clientY },
      started: false,
      el: option,
      mode: e.shiftKey ? "add" : add ? "toggle" : "replace",
      start: this.site.selected(),
      shown: [],
      moving: [],
      before: null,
      grab: r ? { x: e.clientX - r.left, y: e.clientY - r.top } : { x: 0, y: 0 },
      overlays: [],
      ghost: null,
      dimmed: [],
      frame: 0,
    };
    this.unfollow = followPress({ move: this.move, up: this.up, cancel: this.cancel, key: this.key });
    window.addEventListener("scroll", this.scrolled, true);
  };

  private move = (e: PointerEvent) => {
    const p = this.press;
    if (!p || e.pointerId !== p.pointerId) return;
    if (!p.started) {
      if (Math.hypot(e.clientX - p.client.x, e.clientY - p.client.y) < DRAG_THRESHOLD) return;
      if (!this.start(p)) {
        this.cancel();
        return;
      }
    }
    p.client = { x: e.clientX, y: e.clientY };
    this.update(p);
  };

  private start(p: Press): boolean {
    const list = this.site.list();
    if (!list) return false;
    p.started = true;
    p.shown = this.site.hostIds();
    const { classes } = this.site;
    const overlay = (className: string) => {
      const el = document.createElement("div");
      el.className = className;
      el.setAttribute("aria-hidden", "true");
      list.appendChild(el);
      p.overlays.push(el);
      return el;
    };
    if (p.kind === "box") {
      overlay(classes.box);
    } else if (p.el) {
      const id = p.el.dataset.id!;
      const selected = new Set(p.start);
      if (selected.has(id)) {
        p.moving = p.shown.filter((x) => selected.has(x));
      } else {
        p.moving = [id];
        this.site.pick(id);
      }
      const moving = new Set(p.moving);
      for (const el of this.elements(list)) {
        if (!moving.has(el.dataset.id!)) continue;
        el.dataset.dragging = "";
        p.dimmed.push(el);
      }
      p.ghost = this.ghost(p.el, p.dimmed, p.moving.length);
      overlay(classes.line).hidden = true;
    }
    try {
      list.setPointerCapture(p.pointerId);
    } catch {
      // The pointer is gone; the window's listeners still end the press.
    }
    p.frame = requestAnimationFrame(this.scroll);
    return true;
  }

  private elements(list: HTMLElement): HTMLElement[] {
    const ids = new Set(this.site.hostIds());
    return Array.from(list.querySelectorAll<HTMLElement>('[role="option"][data-id]')).filter((el) =>
      ids.has(el.dataset.id!),
    );
  }

  /** Readings may have sorted them again since the press. */
  private places(list: HTMLElement, leaveOut: Set<string>): Place[] {
    const r = list.getBoundingClientRect();
    const dx = list.scrollLeft - r.left - list.clientLeft;
    const dy = list.scrollTop - r.top - list.clientTop;
    return this.elements(list)
      .filter((el) => !leaveOut.has(el.dataset.id!))
      .map((el) => {
        const b = el.getBoundingClientRect();
        return { id: el.dataset.id!, left: b.left + dx, top: b.top + dy, right: b.right + dx, bottom: b.bottom + dy };
      });
  }

  private ghost(pressed: HTMLElement, moving: HTMLElement[], count: number): HTMLElement {
    const { classes } = this.site;
    const layout = this.site.layout();
    const ghost = document.createElement("div");
    ghost.className = classes.ghost;
    ghost.dataset.stack = layout;
    ghost.setAttribute("aria-hidden", "true");
    const r = pressed.getBoundingClientRect();
    ghost.style.width = `${r.width}px`;
    if (layout === "grid") ghost.style.height = `${r.height}px`;
    const els = [pressed, ...moving.filter((el) => el !== pressed)].slice(
      0,
      layout === "rows" ? GHOST_ROWS : GHOST_CARDS,
    );
    const copies = els.map((el, i) => {
      const r = el.getBoundingClientRect();
      const copy = el.cloneNode(true) as HTMLElement;
      copy.removeAttribute("data-id");
      copy.removeAttribute("role");
      delete copy.dataset.dragging;
      copy.style.width = `${r.width}px`;
      copy.style.height = `${r.height}px`;
      if (layout === "grid") copy.style.transform = `translate(${i * STACK_STEP}px, ${i * STACK_STEP}px)`;
      return copy;
    });
    // Cards behind come first, so the pressed one paints over them.
    ghost.append(...(layout === "grid" ? copies.reverse() : copies));
    if (count > 1) {
      const badge = document.createElement("span");
      badge.className = classes.count;
      badge.textContent = String(count);
      ghost.appendChild(badge);
    }
    document.body.appendChild(ghost);
    return ghost;
  }

  private update(p: Press) {
    const list = this.site.list();
    if (!list) return;
    const at = contentPoint(list, p.client.x, p.client.y);
    if (p.kind === "box") {
      const box = {
        left: Math.min(p.origin.x, at.x),
        top: Math.min(p.origin.y, at.y),
        right: Math.max(p.origin.x, at.x),
        bottom: Math.max(p.origin.y, at.y),
      };
      // Only the part that shows is drawn, so the box never widens the list; the hosts it touches still count.
      const drawn = clipBox(box, shownPart(list));
      const el = p.overlays[0];
      el.hidden = !drawn;
      if (drawn) place(el, drawn);
      const ids = boxSelection(p.start, hostsInBox(this.places(list, new Set()), box), p.mode);
      const now = this.site.selected();
      if (ids.length !== now.length || ids.some((id, i) => id !== now[i])) this.site.boxSelect(ids);
      return;
    }
    if (p.ghost) p.ghost.style.transform = `translate(${p.client.x - p.grab.x}px, ${p.client.y - p.grab.y}px)`;
    const layout = this.site.layout();
    const places = this.places(list, new Set(p.moving));
    p.before = dropBefore(places, at.x, at.y, layout);
    const first = places.length > 0 ? list.querySelector(`[data-id="${CSS.escape(places[0].id)}"]`) : null;
    const gap = first?.parentElement ? parseFloat(getComputedStyle(first.parentElement).columnGap) || 0 : 0;
    const line = dropLine(places, p.before, at.y, layout, gap);
    const el = p.overlays[0];
    el.hidden = !line;
    if (line) place(el, line);
  }

  private scroll = () => {
    const p = this.press;
    const list = this.site.list();
    if (!p?.started || !list) return;
    const r = list.getBoundingClientRect();
    const y = p.client.y;
    const speed = (into: number) => Math.min(MAX_SCROLL, Math.ceil((into / EDGE) * MAX_SCROLL));
    const dy = y < r.top + EDGE ? -speed(r.top + EDGE - y) : y > r.bottom - EDGE ? speed(y - (r.bottom - EDGE)) : 0;
    if (dy !== 0) {
      const top = list.scrollTop;
      list.scrollTop = top + dy;
      // At once, as a release before the scroll event must drop where the line now shows.
      if (list.scrollTop !== top) this.update(p);
    }
    p.frame = requestAnimationFrame(this.scroll);
  };

  private scrolled = () => {
    if (this.press?.started) this.update(this.press);
  };

  private up = (e: PointerEvent) => {
    const p = this.press;
    if (!p || e.pointerId !== p.pointerId) return;
    this.end(p);
    if (!p.started) return;
    swallowClick();
    if (p.kind === "move") this.site.drop(p.moving, p.before);
  };

  private key = (e: KeyboardEvent) => {
    const p = this.press;
    if (e.key !== "Escape" || !p?.started) return;
    e.preventDefault();
    e.stopPropagation();
    this.cancel();
    swallowRelease(p.pointerId);
  };

  cancel = () => {
    const p = this.press;
    if (!p) return;
    this.end(p);
    if (p.started && p.kind === "box") this.site.boxSelect(p.start);
  };

  private end(p: Press) {
    this.press = null;
    this.unfollow?.();
    this.unfollow = null;
    window.removeEventListener("scroll", this.scrolled, true);
    cancelAnimationFrame(p.frame);
    for (const el of p.overlays) el.remove();
    p.ghost?.remove();
    for (const el of p.dimmed) delete el.dataset.dragging;
    try {
      this.site.list()?.releasePointerCapture(p.pointerId);
    } catch {
      // Already released.
    }
  }
}

export function useHostPointer(site: PointerSite): HostPointer {
  const [pointer] = useState(() => new HostPointer(site));
  useLayoutEffect(() => pointer.rendered(site));
  useEffect(() => () => pointer.cancel(), [pointer]);
  return pointer;
}
