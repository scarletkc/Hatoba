import type { PointerEvent as ReactPointerEvent } from "react";
import {
  boxDrag,
  Carry,
  place,
  placesOf,
  rowsOf,
  useListPointer,
  type Box,
  type BoxSite,
  type Drag,
  type DragFor,
  type Layout,
  type ListPointer,
  type Place,
  type Point,
} from "@/lib/listPointer";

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
  classes: { line: string };
}

/** The hosts a press on one of them moves, with a copy of them under the pointer and a line where they go. */
class MoveDrag implements Drag {
  private before: string | null = null;
  private line: HTMLElement | null = null;
  private readonly carry: Carry;

  constructor(
    private site: () => PointerSite,
    pressed: HTMLElement,
    e: ReactPointerEvent<HTMLElement>,
  ) {
    this.carry = new Carry(site, pressed, e);
  }

  start(list: HTMLElement) {
    const site = this.site();
    this.carry.start(list, (id) => site.pick(id), site.layout());
    this.line = document.createElement("div");
    this.line.className = site.classes.line;
    this.line.setAttribute("aria-hidden", "true");
    this.line.hidden = true;
    list.appendChild(this.line);
  }

  update(list: HTMLElement, at: Point, client: Point) {
    this.carry.follow(client);
    const site = this.site();
    const layout = site.layout();
    const moving = new Set(this.carry.ids);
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
    this.site().drop(this.carry.ids, this.before);
  }

  cancel() {}

  end() {
    this.line?.remove();
    this.carry.end();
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
