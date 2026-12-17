import {
  useEffect,
  useLayoutEffect,
  useState,
  type MouseEvent as ReactMouseEvent,
  type PointerEvent as ReactPointerEvent,
} from "react";
import { followPress, swallowClick } from "@/app/tabDrag";
import s from "./listPointer.module.css";

const DRAG_THRESHOLD = 4;
const EDGE = 40;
const MAX_SCROLL = 18;
const CONTROLS = "button, a, input, textarea, select, [role='button']";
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

export interface Point {
  x: number;
  y: number;
}

export type BoxMode = "replace" | "add" | "toggle";

export type Layout = "rows" | "grid";

export function inBox(places: Place[], box: Box): string[] {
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

export function boxSelection(start: string[], inside: string[], mode: BoxMode): string[] {
  if (mode === "replace") return inside;
  const boxed = new Set(inside);
  const kept = start.filter((id) => !boxed.has(id));
  if (mode === "add") return [...kept, ...inside];
  const had = new Set(start);
  return [...kept, ...inside.filter((id) => !had.has(id))];
}

export function contentPoint(list: HTMLElement, x: number, y: number): Point {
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

export function place(el: HTMLElement, box: Box) {
  el.style.left = `${box.left}px`;
  el.style.top = `${box.top}px`;
  el.style.width = `${box.right - box.left}px`;
  el.style.height = `${box.bottom - box.top}px`;
}

/** The list's rows with these ids, in the order they show. */
export function rowsOf(list: HTMLElement, ids: string[]): HTMLElement[] {
  const listed = new Set(ids);
  return Array.from(list.querySelectorAll<HTMLElement>('[role="option"][data-id]')).filter((el) =>
    listed.has(el.dataset.id!),
  );
}

/** Measured at each move, as the rows may have been sorted again since the press. */
export function placesOf(list: HTMLElement, rows: HTMLElement[]): Place[] {
  const r = list.getBoundingClientRect();
  const dx = list.scrollLeft - r.left - list.clientLeft;
  const dy = list.scrollTop - r.top - list.clientTop;
  return rows.map((el) => {
    const b = el.getBoundingClientRect();
    return { id: el.dataset.id!, left: b.left + dx, top: b.top + dy, right: b.right + dx, bottom: b.bottom + dy };
  });
}

/**
 * What a press on a row carries once it drags: the selected rows when it is one of them, otherwise the row alone,
 * which then becomes the selection, as in a file manager. They dim in the list, and copies of them follow the pointer
 * with their number when there are several: rows one under another, cards stacked.
 */
export class Carry {
  /** The rows carried, in the list's order. */
  ids: string[] = [];
  private rows: HTMLElement[] = [];
  private ghost: HTMLElement | null = null;
  private readonly selection: string[];
  private readonly grab: Point;

  /** `grab` is where the copies hang from the pointer: by default, the point of the row that was pressed. */
  constructor(
    private readonly site: () => BoxSite,
    private readonly pressed: HTMLElement,
    e: ReactPointerEvent<HTMLElement>,
    grab?: Point,
  ) {
    this.selection = site().selected();
    const r = pressed.getBoundingClientRect();
    this.grab = grab ?? { x: e.clientX - r.left, y: e.clientY - r.top };
  }

  /** `pick` selects the pressed row alone. */
  start(list: HTMLElement, pick: (id: string) => void, layout: Layout = "rows") {
    const site = this.site();
    const id = this.pressed.dataset.id!;
    const selected = new Set(this.selection);
    if (selected.has(id)) {
      this.ids = site.ids().filter((x) => selected.has(x));
    } else {
      this.ids = [id];
      pick(id);
    }
    const carried = new Set(this.ids);
    this.rows = rowsOf(list, site.ids()).filter((el) => carried.has(el.dataset.id!));
    for (const el of this.rows) el.dataset.dragging = "";
    const pressed = this.pressed;
    this.ghost = ghostOf([pressed, ...this.rows.filter((el) => el !== pressed)], this.ids.length, pressed, layout);
  }

  follow(client: Point) {
    if (this.ghost) this.ghost.style.transform = `translate(${client.x - this.grab.x}px, ${client.y - this.grab.y}px)`;
  }

  end() {
    this.ghost?.remove();
    for (const el of this.rows) delete el.dataset.dragging;
  }
}

function ghostOf(rows: HTMLElement[], count: number, pressed: HTMLElement, layout: Layout): HTMLElement {
  const ghost = document.createElement("div");
  ghost.className = s.ghost;
  ghost.dataset.stack = layout;
  ghost.setAttribute("aria-hidden", "true");
  const r = pressed.getBoundingClientRect();
  ghost.style.width = `${r.width}px`;
  if (layout === "grid") ghost.style.height = `${r.height}px`;
  const copies = rows.slice(0, layout === "rows" ? GHOST_ROWS : GHOST_CARDS).map((el, i) => {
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
    badge.className = s.count;
    badge.textContent = String(count);
    ghost.appendChild(badge);
  }
  document.body.appendChild(ghost);
  return ghost;
}

/**
 * The click that the release of a press ended with Escape makes must not act either: beside the rows it would select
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

/** A press on a list, not on a control in it, leaves the keys to the list rather than selecting text. */
export function focusListOnPress(e: ReactMouseEvent, list: HTMLElement | null) {
  if (e.button !== 0 || (e.target as Element).closest("button, a, input, textarea, select")) return;
  e.preventDefault();
  list?.focus({ preventScroll: true });
}

/** A left press with a mouse or pen that isn't on a control: one that can become a drag in a list. */
function canDrag(e: ReactPointerEvent<HTMLElement>): boolean {
  return e.button === 0 && e.pointerType !== "touch" && !(e.target as Element).closest(CONTROLS);
}

/** What a press does once it has moved far enough to be a drag. */
export interface Drag {
  start(list: HTMLElement): void;
  /** At each move of the pointer and scroll of the list: `at` in the list's content, `client` in the window. */
  update(list: HTMLElement, at: Point, client: Point): void;
  drop(): void;
  /** Escape, or the press was lost. */
  cancel(): void;
  /** After every press, started or not: removes what `start` added. */
  end(): void;
}

interface Press {
  pointerId: number;
  client: Point;
  started: boolean;
  drag: Drag;
  frame: number;
}

/**
 * Follows a press on a scrolling list: it becomes a drag once it moves a few pixels, scrolls the list while it is
 * held near its top or bottom, and Escape cancels it. A press that doesn't move stays a click. It takes no part in
 * HTML drag and drop, which Tauri's file drop takes over on Windows.
 */
class ListPress {
  private press: Press | null = null;
  private unfollow: (() => void) | null = null;

  constructor(private list: () => HTMLElement | null) {}

  get pressed(): boolean {
    return this.press !== null;
  }

  begin(e: ReactPointerEvent<HTMLElement>, drag: Drag) {
    this.press = { pointerId: e.pointerId, client: { x: e.clientX, y: e.clientY }, started: false, drag, frame: 0 };
    this.unfollow = followPress({
      move: this.move,
      up: this.up,
      cancel: this.cancel,
      key: this.key,
      scroll: this.scrolled,
    });
  }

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
    const list = this.list();
    if (!list) return false;
    p.started = true;
    p.drag.start(list);
    try {
      list.setPointerCapture(p.pointerId);
    } catch {
      // The pointer is gone; the window's listeners still end the press.
    }
    p.frame = requestAnimationFrame(this.scroll);
    return true;
  }

  private update(p: Press) {
    const list = this.list();
    if (list) p.drag.update(list, contentPoint(list, p.client.x, p.client.y), p.client);
  }

  private scroll = () => {
    const p = this.press;
    const list = this.list();
    if (!p?.started || !list) return;
    const r = list.getBoundingClientRect();
    const y = p.client.y;
    const speed = (into: number) => Math.min(MAX_SCROLL, Math.ceil((into / EDGE) * MAX_SCROLL));
    const dy = y < r.top + EDGE ? -speed(r.top + EDGE - y) : y > r.bottom - EDGE ? speed(y - (r.bottom - EDGE)) : 0;
    if (dy !== 0) {
      const top = list.scrollTop;
      list.scrollTop = top + dy;
      // At once, as a release before the scroll event must act on what now shows.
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
    p.drag.drop();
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
    if (p.started) p.drag.cancel();
  };

  private end(p: Press) {
    this.press = null;
    this.unfollow?.();
    this.unfollow = null;
    cancelAnimationFrame(p.frame);
    p.drag.end();
    try {
      this.list()?.releasePointerCapture(p.pointerId);
    } catch {
      // Already released.
    }
  }
}

/** Each is read at the time, so it can change between presses. */
export interface BoxSite {
  list(): HTMLElement | null;
  /** The `[role="option"][data-id]` rows the box can select. */
  ids(): string[];
  /** In the order picked: the last is the focused row. */
  selected(): string[];
  /** The row Shift selects a range from. */
  anchor(): string | null;
  mac(): boolean;
  select(ids: string[], anchor: string | null): void;
}

/**
 * A box drawn from the press that selects the rows it touches: on its own, with Shift added to the selection, and
 * with Ctrl (⌘ on macOS) switching each row. Its last row becomes the anchor, as after a click, and Escape puts back
 * the selection and the anchor it started from.
 */
export function boxDrag(e: ReactPointerEvent<HTMLElement>, list: HTMLElement, site: () => BoxSite): Drag {
  const origin = contentPoint(list, e.clientX, e.clientY);
  const toggle = site().mac() ? e.metaKey : e.ctrlKey;
  const mode: BoxMode = e.shiftKey ? "add" : toggle ? "toggle" : "replace";
  const start = site().selected();
  const startAnchor = site().anchor();
  let el: HTMLElement | null = null;
  return {
    start(list) {
      el = document.createElement("div");
      el.className = s.box;
      el.setAttribute("aria-hidden", "true");
      list.appendChild(el);
    },
    update(list, at) {
      const shown = shownPart(list);
      // The pointer's corner stays where the list shows, so a row counts only once it has been in view: past the
      // edge, the list scrolls rows into the box rather than selecting rows nobody saw. The press's corner may have
      // scrolled away.
      const to = {
        x: Math.min(Math.max(at.x, shown.left), shown.right),
        y: Math.min(Math.max(at.y, shown.top), shown.bottom),
      };
      const box = {
        left: Math.min(origin.x, to.x),
        top: Math.min(origin.y, to.y),
        right: Math.max(origin.x, to.x),
        bottom: Math.max(origin.y, to.y),
      };
      // Only the part that shows is drawn, so the box never widens the list; the rows it touches still count.
      const drawn = clipBox(box, shown);
      if (el) {
        el.hidden = !drawn;
        if (drawn) place(el, drawn);
      }
      const ids = boxSelection(start, inBox(placesOf(list, rowsOf(list, site().ids())), box), mode);
      const now = site().selected();
      if (ids.length !== now.length || ids.some((id, i) => id !== now[i])) site().select(ids, ids.at(-1) ?? null);
    },
    drop() {},
    cancel() {
      site().select(start, startAnchor);
    },
    end() {
      el?.remove();
    },
  };
}

/** What a press on `list` does: a drag, or null to leave it a click. Read at each press. */
export type DragFor<S> = (e: ReactPointerEvent<HTMLElement>, list: HTMLElement, site: () => S) => Drag | null;

/** Starts a drag from a press on a list, as `dragFor` decides. */
export class ListPointer<S extends { list(): HTMLElement | null }> {
  private readonly press = new ListPress(() => this.site.list());

  constructor(
    private site: S,
    private readonly dragFor: DragFor<S>,
  ) {}

  rendered(site: S) {
    this.site = site;
  }

  down = (e: ReactPointerEvent<HTMLElement>) => {
    if (!canDrag(e) || this.press.pressed) return;
    const list = this.site.list();
    if (!list) return;
    const drag = this.dragFor(e, list, () => this.site);
    if (drag) this.press.begin(e, drag);
  };

  cancel = () => this.press.cancel();
}

/** `dragFor` is the first render's, so it should not change. */
export function useListPointer<S extends { list(): HTMLElement | null }>(site: S, dragFor: DragFor<S>): ListPointer<S> {
  const [pointer] = useState(() => new ListPointer(site, dragFor));
  useLayoutEffect(() => pointer.rendered(site));
  useEffect(() => () => pointer.cancel(), [pointer]);
  return pointer;
}
