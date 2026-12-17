import type { PointerEvent as ReactPointerEvent } from "react";
import {
  boxDrag,
  place,
  placesOf,
  rowsOf,
  useListPointer,
  type Box,
  type BoxSite,
  type Drag,
  type DragFor,
  type ListPointer,
  type Place,
  type Point,
} from "@/lib/listPointer";

const GHOST_ROWS = 5;
const GHOST_CARDS = 3;
const STACK_STEP = 6;

export type Layout = "rows" | "grid";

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
export interface PointerSite extends BoxSite {
  layout(): Layout;
  canMove(): boolean;
  pick(id: string): void;
  drop(moving: string[], before: string | null): void;
  classes: { line: string; ghost: string; count: string };
}

/** The hosts a press on one of them moves, with a copy of them under the pointer and a line where they go. */
class MoveDrag implements Drag {
  private moving: string[] = [];
  private before: string | null = null;
  private line: HTMLElement | null = null;
  private ghost: HTMLElement | null = null;
  private dimmed: HTMLElement[] = [];
  private readonly selection: string[];
  private readonly grab: Point;

  constructor(
    private site: () => PointerSite,
    private pressed: HTMLElement,
    e: ReactPointerEvent<HTMLElement>,
  ) {
    this.selection = site().selected();
    const r = pressed.getBoundingClientRect();
    this.grab = { x: e.clientX - r.left, y: e.clientY - r.top };
  }

  start(list: HTMLElement) {
    const site = this.site();
    const id = this.pressed.dataset.id!;
    const selected = new Set(this.selection);
    if (selected.has(id)) {
      this.moving = site.ids().filter((x) => selected.has(x));
    } else {
      this.moving = [id];
      site.pick(id);
    }
    const moving = new Set(this.moving);
    for (const el of rowsOf(list, site.ids())) {
      if (!moving.has(el.dataset.id!)) continue;
      el.dataset.dragging = "";
      this.dimmed.push(el);
    }
    this.ghost = this.makeGhost();
    this.line = document.createElement("div");
    this.line.className = site.classes.line;
    this.line.setAttribute("aria-hidden", "true");
    this.line.hidden = true;
    list.appendChild(this.line);
  }

  private makeGhost(): HTMLElement {
    const { classes } = this.site();
    const layout = this.site().layout();
    const ghost = document.createElement("div");
    ghost.className = classes.ghost;
    ghost.dataset.stack = layout;
    ghost.setAttribute("aria-hidden", "true");
    const r = this.pressed.getBoundingClientRect();
    ghost.style.width = `${r.width}px`;
    if (layout === "grid") ghost.style.height = `${r.height}px`;
    const els = [this.pressed, ...this.dimmed.filter((el) => el !== this.pressed)].slice(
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
    if (this.moving.length > 1) {
      const badge = document.createElement("span");
      badge.className = classes.count;
      badge.textContent = String(this.moving.length);
      ghost.appendChild(badge);
    }
    document.body.appendChild(ghost);
    return ghost;
  }

  update(list: HTMLElement, at: Point, client: Point) {
    if (this.ghost) this.ghost.style.transform = `translate(${client.x - this.grab.x}px, ${client.y - this.grab.y}px)`;
    const site = this.site();
    const layout = site.layout();
    const moving = new Set(this.moving);
    const places = placesOf(
      list,
      rowsOf(list, site.ids()).filter((el) => !moving.has(el.dataset.id!)),
    );
    this.before = dropBefore(places, at.x, at.y, layout);
    const first = places.length > 0 ? list.querySelector(`[data-id="${CSS.escape(places[0].id)}"]`) : null;
    const gap = first?.parentElement ? parseFloat(getComputedStyle(first.parentElement).columnGap) || 0 : 0;
    const line = dropLine(places, this.before, at.y, layout, gap);
    if (this.line) {
      this.line.hidden = !line;
      if (line) place(this.line, line);
    }
  }

  drop() {
    this.site().drop(this.moving, this.before);
  }

  cancel() {}

  end() {
    this.line?.remove();
    this.ghost?.remove();
    for (const el of this.dimmed) delete el.dataset.dragging;
  }
}

/** A press beside the hosts draws a box; one on a host moves it, with the hosts selected with it. */
const hostDrag: DragFor<PointerSite> = (e, list, site) => {
  const option = (e.target as Element).closest<HTMLElement>('[role="option"][data-id]');
  if (!option) return boxDrag(e, list, site);
  const modified = e.shiftKey || e.altKey || e.ctrlKey || e.metaKey;
  if (modified || !site().canMove() || !site().ids().includes(option.dataset.id!)) return null;
  return new MoveDrag(site, option, e);
};

export function useHostPointer(site: PointerSite): ListPointer<PointerSite> {
  return useListPointer(site, hostDrag);
}
