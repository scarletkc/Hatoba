import type { PointerEvent as ReactPointerEvent } from "react";
import { Carry, type BoxSite, type Drag, type Point } from "@/lib/listPointer";

const GHOST_OFFSET = 14;

/** On a row or a button a drag can move files into: the folder's path. */
export const DROP = "data-drop";

/** Each is read at the time, so it can change between presses. */
export interface FileSite extends BoxSite {
  /** The folder the list shows. */
  folder(): string | null;
  /** Where its drop targets are. Another session's panel can be in view too, with folders on another server. */
  panel(): HTMLElement | null;
  move(paths: string[], into: string): void;
}

/** Whether `paths` can go into `into`: not into one of them or a folder inside it, nor where they already are. */
export function canMoveInto(paths: string[], into: string, folder: string | null): boolean {
  return into !== folder && paths.every((p) => into !== p && !into.startsWith(`${p}/`));
}

/**
 * The files a press on one of them moves, with the rows selected with it: copies of them follow the pointer, and the
 * folder under it, a row or one in the path bar, takes them when they are let go.
 */
export class FileDrag implements Drag {
  private target: HTMLElement | null = null;
  /** Kept apart from the marked folder, which `end` clears before `drop`. */
  private into: string | null = null;
  private readonly carry: Carry;

  constructor(
    private readonly site: () => FileSite,
    pressed: HTMLElement,
    e: ReactPointerEvent<HTMLElement>,
  ) {
    // Below and right of the pointer, as in Explorer, so the folder under it shows that it takes them.
    this.carry = new Carry(site, pressed, e, { x: -GHOST_OFFSET, y: -GHOST_OFFSET });
  }

  start(list: HTMLElement) {
    this.carry.start(list, (path) => this.site().select([path], path));
  }

  update(_list: HTMLElement, _at: Point, client: Point) {
    this.carry.follow(client);
    // The list holds the pointer, so nothing under it sees it: a target is found where the pointer is.
    const hit = document.elementFromPoint(client.x, client.y)?.closest<HTMLElement>(`[${DROP}]`) ?? null;
    const el = hit && this.site().panel()?.contains(hit) ? hit : null;
    const into = el?.getAttribute(DROP) ?? null;
    const ok = el !== null && into !== null && canMoveInto(this.carry.ids, into, this.site().folder());
    this.into = ok ? into : null;
    this.mark(ok ? el : null);
  }

  private mark(target: HTMLElement | null) {
    if (target === this.target) return;
    if (this.target) delete this.target.dataset.dropTarget;
    if (target) target.dataset.dropTarget = "";
    this.target = target;
  }

  drop() {
    if (this.into !== null) this.site().move(this.carry.ids, this.into);
  }

  cancel() {}

  end() {
    this.carry.end();
    this.mark(null);
  }
}
