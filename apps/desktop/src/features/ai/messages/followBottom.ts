import {
  useCallback,
  useLayoutEffect,
  useMemo,
  useRef,
  type KeyboardEvent,
  type RefObject,
  type WheelEvent,
} from "react";

const NEAR_BOTTOM = 48;
const UP_KEYS = new Set(["ArrowUp", "PageUp", "Home"]);

const gapBelow = (el: HTMLElement) => el.scrollHeight - el.scrollTop - el.clientHeight;

const isTextField = (target: EventTarget | null) =>
  target instanceof HTMLElement &&
  (target.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName));

function wheelScrollsList(list: HTMLElement, target: EventTarget | null): boolean {
  for (let el = target instanceof Element ? target : null; el && el !== list; el = el.parentElement) {
    if (el.scrollTop > 0 && /auto|scroll/.test(getComputedStyle(el).overflowY)) return false;
  }
  return list.scrollTop > 0;
}

export interface FollowBottom {
  onScroll(): void;
  onWheel(e: WheelEvent): void;
  onKeyDown(e: KeyboardEvent): void;
  stick(): void;
  release(): void;
}

/**
 * Keeps a chat list at its bottom while new content comes in, and lets go the moment the user scrolls
 * up: a wheel turn or a key in its own event, before the next piece of a reply can pull the list back,
 * and any other move up (the scrollbar, a touch) when the list next scrolls or grows, whichever comes
 * first. Only a scroll back down near the bottom follows again. While `live`, content that grows on its
 * own (a diff that loads into an approval card) is followed too; otherwise only what a render adds and
 * changes to the list's own size are, so a block the user opens at the bottom opens downward.
 */
export function useFollowBottom(
  ref: RefObject<HTMLElement | null>,
  live: boolean,
  deps?: readonly unknown[],
): FollowBottom {
  const follow = useRef(true);
  const top = useRef(0);
  const liveNow = useRef(live);

  const toBottom = useCallback(() => {
    const el = ref.current;
    if (!el) return;
    el.scrollTop = el.scrollHeight;
    top.current = el.scrollTop;
  }, [ref]);

  // A move up whose scroll event has not arrived yet lets go here rather than being undone.
  const pin = useCallback(() => {
    const el = ref.current;
    if (!el || !follow.current) return;
    if (el.scrollTop < top.current && gapBelow(el) > 1) follow.current = false;
    else toBottom();
  }, [ref, toBottom]);

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver((entries) => {
      if (liveNow.current || entries.some((e) => e.target === el)) pin();
    });
    observer.observe(el);
    const nodes = new Set<Element>();
    const watch = (node: Node) => {
      if (!(node instanceof Element) || nodes.has(node)) return;
      observer.observe(node);
      nodes.add(node);
    };
    const unwatch = (node: Node) => {
      if (!(node instanceof Element) || !nodes.delete(node)) return;
      observer.unobserve(node);
    };
    for (const child of el.children) watch(child);
    const mutations =
      typeof MutationObserver !== "undefined"
        ? new MutationObserver((records) => {
            for (const r of records) {
              for (const node of r.removedNodes) unwatch(node);
              for (const node of r.addedNodes) watch(node);
            }
          })
        : null;
    mutations?.observe(el, { childList: true });
    return () => {
      mutations?.disconnect();
      observer.disconnect();
    };
  }, [ref, pin]);

  const lastDeps = useRef<readonly unknown[] | undefined>(undefined);
  useLayoutEffect(() => {
    liveNow.current = live;
    if (deps) {
      const prev = lastDeps.current;
      lastDeps.current = deps;
      if (prev && prev.length === deps.length && prev.every((v, i) => Object.is(v, deps[i]))) return;
    }
    pin();
  });

  return useMemo(
    () => ({
      onScroll() {
        const el = ref.current;
        if (!el) return;
        const gap = gapBelow(el);
        if (el.scrollTop < top.current && gap > 1) follow.current = false;
        else if (gap < NEAR_BOTTOM) follow.current = true;
        top.current = el.scrollTop;
      },
      onWheel(e) {
        const el = ref.current;
        if (el && e.deltaY < 0 && !e.ctrlKey && wheelScrollsList(el, e.target)) follow.current = false;
      },
      onKeyDown(e) {
        const el = ref.current;
        if (el && UP_KEYS.has(e.key) && !e.defaultPrevented && !isTextField(e.target) && el.scrollTop > 0)
          follow.current = false;
      },
      stick() {
        follow.current = true;
        toBottom();
      },
      release() {
        follow.current = false;
      },
    }),
    [ref, toBottom],
  );
}
