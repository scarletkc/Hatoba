import {
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type ButtonHTMLAttributes,
  type MouseEvent as ReactMouseEvent,
  type ReactElement,
  type ReactNode,
  type RefObject,
} from "react";
import { createPortal } from "react-dom";
import { create } from "zustand";
import { Button, Icon, PopupButton, TextField, controlStyles, type TextFieldProps } from "./controls";
import { cx } from "./cx";
import { isImeEvent } from "./ime";
import { useExitAnimation, useLockStore, useOverlaysLocked, windowSurface } from "./layer";
import { WordBreaks } from "./layout";
import o from "./overlay.module.css";
import { useUiStrings } from "./strings";
import { Tooltip } from "./tooltip";

export { o as overlayStyles };
export { useExitAnimation, useOverlaysLocked, windowSurface };

export function setOverlaysLocked(locked: boolean) {
  if (useLockStore.getState().locked === locked) return;
  useLockStore.setState({ locked });
  if (locked) {
    const pending = useConfirmStore.getState().pending;
    useConfirmStore.setState({ pending: null });
    pending?.resolve(false);
  }
}

type MenuItem = {
  kind?: "item";
  label: string;
  /** A Phosphor name, or an element such as a brand's logo. */
  icon?: string | ReactElement;
  /** The color of a dot before the label, such as a tag's. */
  dot?: string;
  checked?: boolean;
  /** What goes with the label, such as a count or why the item is disabled. Keys go in `shortcut`. */
  hint?: string;
  /** Shows the hint in the code font, for an address, a path, an ID or the like. */
  monoHint?: boolean;
  /** The keys that do the same. */
  shortcut?: string;
  danger?: boolean;
  disabled?: boolean;
  keepOpen?: boolean;
  onSelect: () => void;
};

export type MenuChoice = {
  kind: "choice";
  label: string;
  options: { value: string; label: string }[];
  value: string;
  onChange: (value: string) => void;
};

export type MenuRow = MenuItem | { kind: "separator" } | { kind: "header"; label: string };

/** A row that opens its own rows beside the menu, as a menu bar's menus do. */
export type MenuSubmenu = {
  kind: "submenu";
  label: string;
  icon?: string;
  entries: MenuRow[];
};

export type MenuEntry = MenuRow | MenuChoice | MenuSubmenu;

type Point = { x: number; y: number };

/**
 * How long the pointer may take on its way into an open submenu: other rows it crosses meanwhile
 * keep the submenu as it is.
 */
const GRACE_MS = 300;

/** Whether `p` lies inside the polygon `area`, by counting the edges a ray from it crosses. */
function inside(p: Point, area: Point[]): boolean {
  let hit = false;
  for (let i = 0, j = area.length - 1; i < area.length; j = i++) {
    const a = area[i]!;
    const b = area[j]!;
    if (a.y > p.y !== b.y > p.y && p.x < ((b.x - a.x) * (p.y - a.y)) / (b.y - a.y) + a.x) hit = !hit;
  }
  return hit;
}

const isItem = (e: MenuEntry): e is MenuItem => e.kind === undefined || e.kind === "item";

export interface MenuAnchor {
  x: number;
  y: number;
  alignRight?: boolean;
  above?: number;
  /** The button it opened from. Pressing it again closes the menu through the button's own click. */
  trigger?: HTMLElement;
}

interface MenuPlace {
  left: number;
  top: number;
  transformOrigin: string;
  maxHeight?: number;
}

/**
 * Where a menu opened at `anchor` goes: inside the window, and above the point where it would run off
 * the bottom. It is placed again whenever one of `measure` changes. One that `scrolls` gets a height
 * limit where neither side of its button has room for all of it, so that it doesn't cover the button.
 */
export function useMenuPlace(
  ref: RefObject<HTMLElement | null>,
  anchor: MenuAnchor,
  measure: readonly unknown[] = [],
  scrolls = false,
): MenuPlace {
  // Measured first at the window's left edge, before any paint: at an anchor near the right edge the
  // menu would be squeezed, wrap and measure taller than it ends up, and sit that much too high.
  const [pos, setPos] = useState<MenuPlace>({ left: 0, top: anchor.y, transformOrigin: "left top" });
  const { x, y, alignRight, above } = anchor;
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const b = windowSurface();
    // The limit of an earlier placement would hide how tall it wants to be. Put back, since React writes
    // the style only when the limit changes.
    const limit = el.style.maxHeight;
    el.style.maxHeight = "";
    // Its layout size: the bounding box would take in the opening animation's scale.
    const r = { width: el.offsetWidth, height: el.offsetHeight };
    el.style.maxHeight = limit;
    const left = Math.max(b.left + 8, Math.min(alignRight ? x - r.width : x, b.right - r.width - 8));
    const roomBelow = b.bottom - 8 - y;
    const roomAbove = (above ?? y - 8) - (b.top + 8);
    let flipped = r.height > roomBelow;
    let maxHeight: number | undefined;
    if (scrolls && above !== undefined && r.height > Math.max(roomBelow, roomAbove)) {
      flipped = roomAbove > roomBelow;
      maxHeight = Math.max(roomBelow, roomAbove);
    }
    const top = flipped ? b.top + 8 + Math.max(0, roomAbove - r.height) : y;
    setPos({
      left,
      top,
      transformOrigin: `${alignRight ? "right" : "left"} ${flipped ? "bottom" : "top"}`,
      maxHeight,
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps -- `measure` is the caller's list of size inputs
  }, [ref, x, y, alignRight, above, scrolls, ...measure]);
  return pos;
}

const FOCUS_EVENTS = ["focus", "blur", "focusin", "focusout"];

/** What each open menu took the focus from. */
const lenders = new WeakMap<Element, HTMLElement>();

/**
 * What has the focus as far as the app goes: while a menu borrows the focus, what opened the menu. Keys
 * and dialogs then act as they would without the menu.
 */
export function focusOwner(el: Element | null): Element | null {
  return (el && lenders.get(el)) ?? el;
}

/**
 * A menu only borrows the focus from what opened it, so the focus moves to the menu and back without
 * the events that tell of it. A field that commits or closes when it loses the focus, such as a rename,
 * stays as it was, and the terminal doesn't tell the program in it that it lost the focus.
 */
function focusQuietly(el: HTMLElement) {
  withoutFocusEvents(() => el.focus({ preventScroll: true }));
}

/** Runs `move` without the focus and blur events its focus changes would send. */
export function withoutFocusEvents<T>(move: () => T): T {
  const stop = (e: Event) => e.stopPropagation();
  for (const type of FOCUS_EVENTS) window.addEventListener(type, stop, true);
  try {
    return move();
  } finally {
    for (const type of FOCUS_EVENTS) window.removeEventListener(type, stop, true);
  }
}

export function Menu({
  anchor,
  entries,
  onClose,
  minWidth,
  whileLocked,
}: {
  anchor: MenuAnchor;
  entries: MenuEntry[];
  onClose: () => void;
  minWidth?: number;
  /** Also shows over the lock screen: only for a menu that shows nothing the lock protects. */
  whileLocked?: boolean;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const id = useId();
  // Captured while rendering, before the menu takes the focus.
  const [opener] = useState(() => focusOwner(document.activeElement) as HTMLElement | null);
  const pos = useMenuPlace(ref, anchor, [], true);
  const [focus, setFocus] = useState(-1);
  const items = entries.flatMap((e, i) =>
    e.kind === "separator" || e.kind === "header" || (isItem(e) && e.disabled) ? [] : [i],
  );
  const hasCheck = entries.some((x) => isItem(x) && x.checked !== undefined);
  const hasIcon = entries.some((x) => (isItem(x) || x.kind === "submenu") && x.icon !== undefined);
  const locked = useOverlaysLocked() && !whileLocked;
  const highlighted = entries[focus];

  // The open submenu. It takes the keys once they or the pointer have moved into it.
  const subRef = useRef<HTMLDivElement>(null);
  const [open, setOpen] = useState<number | null>(null);
  const [subActive, setSubActive] = useState(false);
  const [subFocus, setSubFocus] = useState(-1);
  const [subPos, setSubPos] = useState<{ left: number; top: number } | null>(null);
  // While the pointer heads from the open submenu's row into the submenu, the rows it crosses wait,
  // as in the platforms' menus: the area between where it left the row and the submenu's near edge.
  const grace = useRef<{ area: Point[]; timer: ReturnType<typeof setTimeout> } | null>(null);
  const hovered = useRef(-1);
  const opened = open === null ? undefined : entries[open];
  const submenu = opened?.kind === "submenu" ? opened : null;
  const subItems = submenu ? submenu.entries.flatMap((e, i) => (isItem(e) && !e.disabled ? [i] : [])) : [];
  const inSub = submenu !== null && subActive;

  // A choice's highlight is on its current option.
  const activeId = inSub
    ? subFocus >= 0
      ? `${id}-${open}-${subFocus}`
      : undefined
    : highlighted?.kind === "choice"
      ? `${id}-${focus}-${highlighted.options.findIndex((o) => o.value === highlighted.value)}`
      : highlighted && `${id}-${focus}`;

  const endGrace = () => {
    if (grace.current) clearTimeout(grace.current.timer);
    grace.current = null;
  };
  const openSub = (i: number, byKey: boolean) => {
    endGrace();
    const entry = entries[i];
    setFocus(i);
    setOpen(i);
    setSubActive(byKey);
    setSubFocus(byKey && entry?.kind === "submenu" ? entry.entries.findIndex((e) => isItem(e) && !e.disabled) : -1);
  };
  const closeSub = () => {
    endGrace();
    setOpen(null);
    setSubActive(false);
    setSubFocus(-1);
  };
  // The pointer on a row opens its submenu at once, or closes the one open beside another row.
  const pointAt = (i: number) => {
    const next = entries[i]?.kind === "submenu" ? i : null;
    if (next === null) closeSub();
    else if (next !== open) openSub(next, false);
    setFocus(i);
    setSubActive(false);
  };
  const latestPointAt = useRef(pointAt);
  latestPointAt.current = pointAt;
  const hoverRow = (i: number, e: ReactMouseEvent) => {
    hovered.current = i;
    if (grace.current && inside({ x: e.clientX, y: e.clientY }, grace.current.area)) return;
    endGrace();
    pointAt(i);
  };
  const leaveRow = (i: number, e: ReactMouseEvent) => {
    hovered.current = -1;
    const panel = subRef.current?.getBoundingClientRect();
    if (i !== open || !panel) return void setFocus((f) => (f === i ? -1 : f));
    const right = panel.left >= e.clientX;
    const near = right ? panel.left : panel.right;
    const far = right ? panel.right : panel.left;
    endGrace();
    grace.current = {
      // A few pixels behind the pointer, so that the row it moves onto first is inside.
      area: [
        { x: e.clientX + (right ? -5 : 5), y: e.clientY },
        { x: near, y: panel.top },
        { x: far, y: panel.top },
        { x: far, y: panel.bottom },
        { x: near, y: panel.bottom },
      ],
      // A pointer that stops on the way shows what it rests on.
      timer: setTimeout(() => {
        grace.current = null;
        if (hovered.current >= 0) latestPointAt.current(hovered.current);
      }, GRACE_MS),
    };
  };
  useEffect(() => () => endGrace(), []);

  // Beside the menu, on the side with room, its first row level with the row that opened it.
  useLayoutEffect(() => {
    const panel = subRef.current;
    const row = open === null ? null : document.getElementById(`${id}-${open}`);
    const menu = ref.current;
    if (!panel || !row || !menu) {
      setSubPos(null);
      return;
    }
    const r = row.getBoundingClientRect();
    const m = menu.getBoundingClientRect();
    const b = windowSurface();
    const width = panel.offsetWidth;
    const height = panel.offsetHeight;
    const pad = parseFloat(getComputedStyle(panel).paddingTop) || 0;
    const left = m.right + width > b.right - 8 ? Math.max(b.left + 8, m.left - width) : m.right;
    const top = Math.max(b.top + 8, Math.min(r.top - pad, b.bottom - 8 - height));
    setSubPos({ left, top });
  }, [open, id, entries]);

  const giveBack = useCallback(() => {
    if (opener && opener !== document.body) focusQuietly(opener);
  }, [opener]);
  // The focus left for something else: what opened the menu hears it, as it would without the menu.
  const tellOpener = useCallback(
    (to: EventTarget | null) => {
      if (!opener || opener === document.body) return;
      opener.dispatchEvent(new FocusEvent("blur", { relatedTarget: to }));
      opener.dispatchEvent(new FocusEvent("focusout", { bubbles: true, relatedTarget: to }));
    },
    [opener],
  );
  // The focus goes back before an item's action runs, which may move it on or open a dialog that
  // returns it to what had it.
  const close = () => {
    giveBack();
    onClose();
  };
  const select = (item: MenuItem) => {
    if (!item.keepOpen) close();
    item.onSelect();
  };

  useEffect(() => {
    if (locked) onClose();
  }, [locked, onClose]);

  // The focus is on the menu while it is open, so a screen reader reads the highlighted item.
  useEffect(() => {
    if (locked) return;
    const node = ref.current;
    if (!node) return;
    if (opener) lenders.set(node, opener);
    focusQuietly(node);
    return () => {
      // Closed by its owner, or the app locked. Development mode also runs this while the menu stays
      // open, to run the effect twice.
      const appLocked = !whileLocked && useLockStore.getState().locked;
      if (node.isConnected && !appLocked) return;
      // Something else took the focus, and what opened the menu heard of it.
      const at = document.activeElement;
      if (at && at !== document.body && at !== node) return;
      if (!appLocked) giveBack();
      // What opened the menu can't take the focus back, such as a terminal in a tab that was hidden, or the
      // lock screen takes it: it hears that it lost the focus, as it would without the menu.
      if (document.activeElement !== opener) tellOpener(null);
    };
  }, [locked, whileLocked, opener, giveBack, tellOpener]);

  useExitAnimation(ref, !locked);

  // Rebuilt each render with the state it reads; the window listeners stay put and call the latest.
  const handlers = {
    down: (e: MouseEvent) => {
      const target = e.target as Node;
      // The press then moves the focus on from what opened the menu, as it would without the menu.
      if (
        ref.current &&
        !ref.current.contains(target) &&
        !subRef.current?.contains(target) &&
        !anchor.trigger?.contains(target)
      )
        close();
    },
    key: (e: KeyboardEvent) => {
      // The menu takes every key while it is open, as native menus do. Escape would otherwise also
      // close the sheet the menu opened in and drop the form's edits, and Tab would leave the menu.
      e.preventDefault();
      e.stopPropagation();
      const down = e.key === "ArrowDown";
      if (e.key === "Escape") {
        // One level at a time, as native menus close.
        if (submenu) closeSub();
        else close();
      } else if (inSub && (down || e.key === "ArrowUp")) {
        const idx = subItems.indexOf(subFocus);
        const step = idx < 0 ? (down ? 0 : -1) : down ? idx + 1 : idx - 1;
        setSubFocus(subItems[(step + subItems.length) % subItems.length] ?? -1);
      } else if (down || e.key === "ArrowUp") {
        const idx = items.indexOf(focus);
        const step = idx < 0 ? (down ? 0 : -1) : down ? idx + 1 : idx - 1;
        const next = items[(step + items.length) % items.length] ?? -1;
        setFocus(next);
        if (submenu && next !== open) closeSub();
        document.getElementById(`${id}-${next}`)?.scrollIntoView({ block: "nearest" });
      } else if (inSub) {
        if (e.key === "ArrowLeft") closeSub();
        else if (e.key === "Enter") {
          const item = submenu.entries[subFocus];
          if (item && isItem(item) && !item.disabled) select(item);
        }
      } else if (highlighted?.kind === "submenu") {
        if (e.key === "ArrowRight" || e.key === "Enter") openSub(focus, true);
        else if (e.key === "ArrowLeft") closeSub();
      } else if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
        if (highlighted?.kind !== "choice") return;
        const at = highlighted.options.findIndex((o) => o.value === highlighted.value);
        const next = highlighted.options[at + (e.key === "ArrowRight" ? 1 : -1)];
        if (next) highlighted.onChange(next.value);
      } else if (e.key === "Enter") {
        if (!highlighted || !isItem(highlighted)) close();
        else if (!highlighted.disabled) select(highlighted);
      }
    },
    // Another app took the focus. What opened the menu hears that it lost the focus, and has it again
    // when the app comes back, as it would without the menu.
    leave: () => {
      tellOpener(null);
      close();
    },
  };
  const latest = useRef(handlers);
  latest.current = handlers;

  useEffect(() => {
    if (locked) return;
    const onDown = (e: MouseEvent) => latest.current.down(e);
    const onKey = (e: KeyboardEvent) => latest.current.key(e);
    // Text inserted without a key press goes to the caret, which stays in the text field behind the menu.
    const onInput = (e: InputEvent) => {
      if (document.activeElement === ref.current) e.preventDefault();
    };
    const onLeave = () => latest.current.leave();
    window.addEventListener("mousedown", onDown, true);
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("beforeinput", onInput, true);
    window.addEventListener("blur", onLeave);
    return () => {
      window.removeEventListener("mousedown", onDown, true);
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener("beforeinput", onInput, true);
      window.removeEventListener("blur", onLeave);
    };
  }, [locked]);

  const rowEvents = (i: number) => ({
    onMouseEnter: (e: ReactMouseEvent) => hoverRow(i, e),
    onMouseMove: (e: ReactMouseEvent) => {
      if (grace.current) hoverRow(i, e);
    },
    onMouseLeave: (e: ReactMouseEvent) => leaveRow(i, e),
  });

  if (locked) return null;
  const subHasCheck = submenu?.entries.some((x) => isItem(x) && x.checked !== undefined) ?? false;
  const subHasIcon = submenu?.entries.some((x) => isItem(x) && x.icon !== undefined) ?? false;
  const panel = submenu && (
    <div
      ref={subRef}
      id={`${id}-sub`}
      role="menu"
      aria-labelledby={`${id}-${open}`}
      className={cx(o.menu, !subHasCheck && o.menuNoCheck, subHasIcon && o.menuIcons)}
      style={subPos ?? { left: 0, top: 0, visibility: "hidden" }}
      onMouseDown={(e) => e.preventDefault()}
      onMouseEnter={() => {
        endGrace();
        hovered.current = -1;
        setFocus(open ?? -1);
        setSubActive(true);
      }}
    >
      {submenu.entries.map((e, k) => (
        <MenuRowView
          key={k}
          entry={e}
          id={`${id}-${open}-${k}`}
          hasCheck={subHasCheck}
          focused={subFocus === k}
          events={{
            onMouseEnter: () => setSubFocus(k),
            onMouseLeave: () => setSubFocus((f) => (f === k ? -1 : f)),
          }}
          onSelect={select}
        />
      ))}
    </div>
  );
  return createPortal(
    <>
      <div
        ref={ref}
        role="menu"
        tabIndex={-1}
        aria-activedescendant={activeId}
        // The submenu's rows count as the menu's own, so the highlight may point into them.
        aria-owns={submenu ? `${id}-sub` : undefined}
        className={cx(o.menu, o.popIn, !hasCheck && o.menuNoCheck, hasIcon && o.menuIcons)}
        style={{ ...pos, minWidth }}
        // A press on an item leaves the focus on the menu.
        onMouseDown={(e) => e.preventDefault()}
        onBlur={(e) => {
          const to = e.relatedTarget;
          if (!(to instanceof Node) || e.currentTarget.contains(to)) return;
          // Something else took the focus, such as Settings opened with its shortcut, or the menu's
          // button, whose click then closes the menu.
          if (to !== opener) tellOpener(to);
          if (!anchor.trigger?.contains(to)) onClose();
        }}
      >
        {entries.map((e, i) => {
          if (e.kind === "choice")
            return (
              <div
                key={i}
                id={`${id}-${i}`}
                role="group"
                aria-label={e.label}
                className={cx(o.menuChoice, focus === i && o.menuChoiceFocused)}
                {...rowEvents(i)}
              >
                <div className={o.menuChoiceLabel}>{e.label}</div>
                <div className={o.menuChoiceOptions}>
                  {e.options.map((opt, k) => (
                    <button
                      key={opt.value}
                      id={`${id}-${i}-${k}`}
                      type="button"
                      role="menuitemradio"
                      aria-checked={opt.value === e.value}
                      className={cx(o.menuChoiceOption, opt.value === e.value && o.menuChoiceOn)}
                      onClick={() => e.onChange(opt.value)}
                    >
                      <span data-label={opt.label}>{opt.label}</span>
                    </button>
                  ))}
                </div>
              </div>
            );
          if (e.kind === "submenu")
            return (
              <button
                key={i}
                id={`${id}-${i}`}
                type="button"
                role="menuitem"
                aria-haspopup="menu"
                aria-expanded={open === i}
                aria-controls={open === i ? `${id}-sub` : undefined}
                className={cx(o.menuItem, focus === i && !inSub ? o.menuItemFocused : open === i && o.menuItemOpen)}
                {...rowEvents(i)}
                onClick={() => openSub(i, false)}
              >
                {hasCheck && <span className={o.menuCheck} />}
                {e.icon && <Icon name={e.icon} className={o.menuIcon} />}
                <span className={o.menuLabel}>{e.label}</span>
                <Icon name="caret-right" className={o.menuCaret} />
              </button>
            );
          return (
            <MenuRowView
              key={i}
              entry={e}
              id={`${id}-${i}`}
              hasCheck={hasCheck}
              focused={focus === i}
              events={rowEvents(i)}
              onSelect={select}
            />
          );
        })}
      </div>
      {panel}
    </>,
    document.body,
  );
}

/** A plain row, separator or header, in a menu or a submenu. */
function MenuRowView({
  entry: e,
  id,
  hasCheck,
  focused,
  events,
  onSelect,
}: {
  entry: MenuRow;
  id: string;
  hasCheck: boolean;
  focused: boolean;
  events: {
    onMouseEnter: (e: ReactMouseEvent) => void;
    onMouseMove?: (e: ReactMouseEvent) => void;
    onMouseLeave: (e: ReactMouseEvent) => void;
  };
  onSelect: (item: MenuItem) => void;
}) {
  if (e.kind === "separator") return <div role="separator" className={o.menuSeparator} />;
  if (e.kind === "header") return <div className={o.menuHeader}>{e.label}</div>;
  return (
    <button
      id={id}
      type="button"
      role={e.checked === undefined ? "menuitem" : e.keepOpen ? "menuitemcheckbox" : "menuitemradio"}
      aria-checked={e.checked}
      disabled={e.disabled}
      className={cx(o.menuItem, focused && o.menuItemFocused, e.danger && o.menuItemDanger)}
      {...events}
      onClick={() => onSelect(e)}
    >
      {hasCheck && <span className={o.menuCheck}>{e.checked && <Icon name="check" />}</span>}
      {typeof e.icon === "string" ? (
        <Icon name={e.icon} className={o.menuIcon} />
      ) : (
        e.icon && (
          <span className={o.menuLogo} aria-hidden="true">
            {e.icon}
          </span>
        )
      )}
      {e.dot && (
        <span className={o.menuDot} aria-hidden="true">
          <span className={controlStyles.tagDot} style={{ background: e.dot }} />
        </span>
      )}
      <span className={o.menuLabel}>{e.label}</span>
      {e.hint && <span className={cx(o.menuHint, e.monoHint && o.menuHintMono)}>{e.hint}</span>}
      {e.shortcut && <kbd className={o.menuShortcut}>{e.shortcut}</kbd>}
    </button>
  );
}

/**
 * State helper for menus anchored to a button or a right-click position. `openBelow` on the button
 * whose menu is open closes it, so the button toggles its menu.
 */
export function useMenu() {
  const [anchor, setAnchor] = useState<MenuAnchor | null>(null);
  const openAt = useCallback((a: MenuAnchor) => setAnchor(a), []);
  const openBelow = useCallback((el: HTMLElement, alignRight = false) => {
    const r = el.getBoundingClientRect();
    setAnchor((cur) =>
      cur?.trigger === el
        ? null
        : { x: alignRight ? r.right : r.left, y: r.bottom + 4, above: r.top - 4, alignRight, trigger: el },
    );
  }, []);
  const close = useCallback(() => setAnchor(null), []);
  return { anchor, openAt, openBelow, close };
}

/** The actions on a row or a view, opened by a right-click or a menu button, while `menu` is open. */
export function ContextMenu({ menu, entries }: { menu: ReturnType<typeof useMenu>; entries: MenuEntry[] }) {
  return menu.anchor && <Menu anchor={menu.anchor} entries={entries} onClose={menu.close} minWidth={168} />;
}

/** A command in a popover that isn't a `Menu`: it looks as a menu's row does, and the pointer highlights it as one. */
export function PopoverItem({
  icon,
  className,
  children,
  ...rest
}: ButtonHTMLAttributes<HTMLButtonElement> & { icon: string }) {
  return (
    <button type="button" className={cx(o.menuItem, o.popoverItem, className)} {...rest}>
      <Icon name={icon} className={o.menuIcon} />
      {children}
    </button>
  );
}

export interface SelectOption<V> {
  value: V;
  label: string;
  hint?: string;
  /** Shows the hint in the code font, as in a menu. */
  monoHint?: boolean;
  icon?: string;
}

export function PopupSelect<V>({
  value,
  options,
  onChange,
  icon,
  placeholder,
  minWidth,
  disabled,
  ariaLabel,
  showHint = true,
}: {
  value: V;
  options: SelectOption<V>[];
  onChange: (v: V) => void;
  icon?: string;
  placeholder?: string;
  minWidth?: number;
  disabled?: boolean;
  ariaLabel?: string;
  showHint?: boolean;
}) {
  const menu = useMenu();
  const ref = useRef<HTMLButtonElement>(null);
  const selected = options.find((opt) => Object.is(opt.value, value));
  return (
    <>
      <PopupButton
        ref={ref}
        open={!!menu.anchor}
        icon={selected?.icon ?? icon}
        label={selected?.label}
        placeholder={placeholder}
        hint={showHint && selected?.hint}
        monoHint={selected?.monoHint}
        aria-label={ariaLabel}
        disabled={disabled}
        // In a form row, no wider than its cell (--popup-min-cap, layout.module.css).
        style={minWidth ? { minWidth: `min(${minWidth}px, var(--popup-min-cap, ${minWidth}px))` } : undefined}
        onClick={() => ref.current && menu.openBelow(ref.current)}
      />
      {menu.anchor && (
        <Menu
          anchor={menu.anchor}
          onClose={menu.close}
          minWidth={ref.current?.offsetWidth}
          entries={options.map((opt) => ({
            label: opt.label,
            hint: opt.hint,
            monoHint: opt.monoHint,
            checked: Object.is(opt.value, value),
            onSelect: () => onChange(opt.value),
          }))}
        />
      )}
    </>
  );
}

export interface ComboFieldProps extends Omit<TextFieldProps, "value" | "onChange" | "trailing" | "secret"> {
  value: string;
  options: SelectOption<string>[];
  onChange: (value: string) => void;
  /** Names the button that lists the options. */
  listLabel: string;
  /** What the menu says when there are no options. */
  emptyLabel?: string;
  /** Runs before the menu opens, to read options that change. */
  onOpen?: () => Promise<void>;
}

/** A field to type in, whose button lists the usual values. */
export function ComboField({
  value,
  options,
  onChange,
  listLabel,
  emptyLabel,
  onOpen,
  disabled,
  ...field
}: ComboFieldProps) {
  const menu = useMenu();
  const input = useRef<HTMLInputElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  const toggle = async () => {
    if (menu.anchor) return menu.close();
    await onOpen?.();
    const box = input.current?.parentElement?.getBoundingClientRect();
    if (!box || !button.current) return;
    // The menu gives the focus back here, so Enter after a choice sends the form and not the button.
    input.current?.focus();
    menu.openAt({ x: box.left, y: box.bottom + 4, above: box.top - 4, trigger: button.current });
  };
  const entries: MenuEntry[] = options.map((opt) => ({
    label: opt.label,
    hint: opt.hint,
    monoHint: opt.monoHint,
    checked: opt.value === value.trim(),
    onSelect: () => onChange(opt.value),
  }));
  return (
    <>
      <TextField
        {...field}
        ref={input}
        value={value}
        disabled={disabled}
        onChange={(e) => onChange(e.target.value)}
        onKeyDown={(e) => {
          if (e.key !== "ArrowDown" || isImeEvent(e)) return;
          e.preventDefault();
          void toggle();
        }}
        trailing={
          <Tooltip label={listLabel}>
            <button
              ref={button}
              type="button"
              aria-label={listLabel}
              aria-haspopup="menu"
              aria-expanded={!!menu.anchor}
              disabled={disabled}
              className={controlStyles.fieldAdornmentButton}
              onClick={() => void toggle()}
            >
              <Icon name="caret-down" />
            </button>
          </Tooltip>
        }
      />
      {menu.anchor && (
        <Menu
          anchor={menu.anchor}
          onClose={menu.close}
          minWidth={input.current?.parentElement?.offsetWidth}
          entries={
            entries.length > 0 || !emptyLabel ? entries : [{ label: emptyLabel, disabled: true, onSelect: () => {} }]
          }
        />
      )}
    </>
  );
}

/** Monotonic render-order counter so nested modals stack outer-to-inner regardless of effect order. */
let modalSeq = 0;
/** Visible modal sequence numbers sorted ascending; the last entry is the topmost modal for Escape. */
const modalStack: number[] = [];
/** What gets the focus back when a modal closes, and the portal container of the modal it is in. */
interface Opener {
  el: HTMLElement | null;
  modal: HTMLDivElement | undefined;
}
/** Mounted modal portal containers sorted ascending by `seq`, preserving DOM stacking across lock/unlock. */
const modalPortals: { seq: number; el: HTMLDivElement; opener: Opener }[] = [];

function mountModalPortal(seq: number, el: HTMLDivElement, opener: Opener) {
  const existing = modalPortals.findIndex((entry) => entry.el === el);
  if (existing >= 0) {
    if (el.isConnected) return;
    modalPortals.splice(existing, 1);
  }
  const insertAt = modalPortals.findIndex((entry) => entry.seq > seq);
  const above = insertAt < 0 ? null : modalPortals[insertAt].el;
  modalPortals.splice(insertAt < 0 ? modalPortals.length : insertAt, 0, { seq, el, opener });
  // Development mode runs the layout effect again on a container still in its place: moving it would
  // take the focus from the control autoFocus gave it to.
  if (!el.isConnected) document.body.insertBefore(el, above);
}

/**
 * A tab stop before and after a modal's content, so that Tab past either end goes to the other one and not into the
 * page behind it. In between the browser moves the focus: it knows stops of its own, such as a scrolling message.
 */
function FocusGuard({ end, modal }: { end: "start" | "end"; modal: RefObject<HTMLElement | null> }) {
  return (
    <div
      tabIndex={0}
      aria-hidden
      className={o.focusGuard}
      onFocus={(e) => {
        const node = modal.current;
        const stops = [
          ...(node?.querySelectorAll<HTMLElement>("a[href], button, input, select, textarea, summary, [tabindex]") ??
            []),
        ].filter(
          (el) =>
            el.tabIndex >= 0 &&
            !el.matches(":disabled") &&
            (el.checkVisibility?.({ visibilityProperty: true }) ?? true),
        );
        const backwards = end === "start" && node?.contains(e.relatedTarget);
        const stop = stops.at(backwards ? -1 : 0);
        // While a running task disables every control, the modal itself holds the focus.
        if (!stop) node?.setAttribute("tabindex", "-1");
        (stop ?? node)?.focus();
      }}
    />
  );
}

export function Modal({
  children,
  onClose,
  center,
  closeOnBackdrop = true,
  whileLocked,
}: {
  children: ReactNode;
  onClose?: () => void;
  center?: boolean;
  closeOnBackdrop?: boolean;
  /** Also shows over the lock screen: only for a dialog that shows nothing the lock protects. */
  whileLocked?: boolean;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const seqRef = useRef<number | null>(null);
  seqRef.current ??= ++modalSeq;
  const [portalEl] = useState(() => document.createElement("div"));
  // Captured while rendering: before the effect runs, React has already focused a control with
  // autoFocus inside the dialog.
  const [opener] = useState<Opener>(() => {
    const el = focusOwner(document.activeElement) as HTMLElement | null;
    return { el, modal: modalPortals.find((modal) => modal.el.contains(el))?.el };
  });
  // Connect before commit so React's autoFocus on portal children targets a connected element.
  mountModalPortal(seqRef.current, portalEl, opener);
  const locked = useOverlaysLocked() && !whileLocked;
  // Callers often pass a new function on every render. Reading it through a ref keeps the effect
  // from running again and pulling focus back to the first control.
  const closeRef = useRef(onClose);
  closeRef.current = onClose;
  useExitAnimation(ref, !locked);
  // The control autoFocus chose. The lock screen, which can appear with the modal, takes the focus for
  // its password field before the effect below runs.
  const chosen = useRef<HTMLElement | null>(null);
  useLayoutEffect(() => {
    const focused = document.activeElement;
    if (ref.current?.contains(focused)) chosen.current = focused as HTMLElement;
  }, [locked]);
  useLayoutEffect(() => {
    mountModalPortal(seqRef.current!, portalEl, opener);
    return () => {
      const idx = modalPortals.findIndex((entry) => entry.el === portalEl);
      if (idx >= 0) modalPortals.splice(idx, 1);
      // A dialog opened from this one gives the focus back to what opened this one.
      for (const { opener: next } of modalPortals) if (next.modal === portalEl) Object.assign(next, opener);
      // Defer removal by a microtask so useExitAnimation can clone into a connected parent first.
      queueMicrotask(() => {
        if (modalPortals.some((entry) => entry.el === portalEl)) return;
        if (portalEl.childElementCount === 0) {
          portalEl.remove();
          return;
        }
        const observer = new MutationObserver(() => {
          if (portalEl.childElementCount === 0) {
            observer.disconnect();
            portalEl.remove();
          }
        });
        observer.observe(portalEl, { childList: true });
      });
    };
  }, [portalEl, opener]);
  useEffect(() => {
    if (locked) return;
    const seq = seqRef.current!;
    const insertAt = modalStack.findIndex((s) => s > seq);
    if (insertAt < 0) modalStack.push(seq);
    else modalStack.splice(insertAt, 0, seq);
    const node = ref.current;
    if (!node?.contains(document.activeElement)) {
      // Skips controls taken out of the tab order, such as the unselected tabs of a tablist.
      const first = node?.querySelector<HTMLElement>(
        ["input:not([disabled])", "textarea", "button:not([disabled])"]
          .map((sel) => `${sel}:not([tabindex="-1"])`)
          .join(", "),
      );
      (chosen.current?.isConnected ? chosen.current : first)?.focus();
    }
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      if (modalStack[modalStack.length - 1] !== seq) return;
      // React closes this modal before the browser calls the next listener, which after an unlock can be
      // that of the modal below, by then the one on top.
      e.preventDefault();
      e.stopPropagation();
      closeRef.current?.();
    };
    window.addEventListener("keydown", onKey);
    return () => {
      const idx = modalStack.indexOf(seq);
      if (idx >= 0) modalStack.splice(idx, 1);
      window.removeEventListener("keydown", onKey);
      // A dialog that opened over this one and stays keeps the focus.
      if (modalPortals.some((above) => above.seq > seq && above.el.contains(document.activeElement))) return;
      // Development mode also runs this while the dialog stays open, to run the effect twice.
      if (!node?.isConnected && (whileLocked || !useLockStore.getState().locked)) opener.el?.focus?.();
    };
  }, [opener, locked, whileLocked]);
  // Kept mounted, so the dialog comes back as it was after unlocking with the same stacking order.
  return createPortal(
    locked ? null : (
      <>
        <FocusGuard end="start" modal={ref} />
        <div
          ref={ref}
          className={cx(o.backdrop, center && o.backdropCenter)}
          onMouseDown={(e) => {
            if (closeOnBackdrop && e.target === e.currentTarget) onClose?.();
          }}
        >
          {children}
        </div>
        <FocusGuard end="end" modal={ref} />
      </>
    ),
    portalEl,
  );
}

export function Sheet({
  children,
  footer,
  width,
  onClose,
  closeOnBackdrop,
  whileLocked,
}: {
  children: ReactNode;
  footer?: ReactNode;
  width?: number;
  onClose?: () => void;
  closeOnBackdrop?: boolean;
  whileLocked?: boolean;
}) {
  return (
    <Modal onClose={onClose} closeOnBackdrop={closeOnBackdrop} whileLocked={whileLocked}>
      <div role="dialog" aria-modal className={o.sheet} style={{ width }}>
        <div className={o.sheetBody}>{children}</div>
        {footer && <div className={o.sheetFooter}>{footer}</div>}
      </div>
    </Modal>
  );
}

export function SheetHeader({ title, subtitle }: { title: ReactNode; subtitle?: ReactNode }) {
  return (
    <div>
      <div className={o.sheetTitle}>{title}</div>
      {subtitle && <div className={o.sheetSubtitle}>{subtitle}</div>}
    </div>
  );
}

export const FooterSpacer = () => <div className={o.sheetFooterSpacer} />;

/**
 * Cancel and the primary action, at the end of a sheet's footer or a dialog's. Cancel is off while the action is busy. The action
 * submits the form that `form` names, else runs `onAction`.
 */
export function SheetActions({
  label,
  busy,
  disabled,
  form,
  onAction,
  onCancel,
}: {
  label: ReactNode;
  busy?: boolean;
  disabled?: boolean;
  form?: string;
  onAction?: () => void;
  onCancel: () => void;
}) {
  const strings = useUiStrings();
  return (
    <>
      <FooterSpacer />
      <Button onClick={onCancel} disabled={busy}>
        {strings.cancel}
      </Button>
      <Button
        variant="primary"
        type={form ? "submit" : undefined}
        form={form}
        busy={busy}
        disabled={disabled}
        onClick={onAction}
      >
        {label}
      </Button>
    </>
  );
}

interface FormModalProps {
  title: string;
  width?: number;
  busy?: boolean;
  /** Not filled in yet, so neither its action nor Enter submits it. */
  disabled?: boolean;
  submitLabel: ReactNode;
  closeOnBackdrop?: boolean;
  whileLocked?: boolean;
  /** The form's class. */
  className?: string;
  onSubmit: () => void;
  onClose: () => void;
  children: ReactNode;
}

/** The parts of a sheet or a dialog that is one form, saved by its action or by Enter. It can't be closed while `busy`. */
function useFormModal(props: FormModalProps, formClass?: string) {
  const { width, busy, closeOnBackdrop, whileLocked, onSubmit, onClose } = props;
  const formId = useId();
  return {
    modal: { width, closeOnBackdrop, whileLocked, onClose: busy ? undefined : onClose },
    actions: (
      <SheetActions label={props.submitLabel} busy={busy} disabled={props.disabled} form={formId} onCancel={onClose} />
    ),
    form: (
      <form
        id={formId}
        className={cx(formClass, props.className)}
        onSubmit={(e) => {
          e.preventDefault();
          onSubmit();
        }}
      >
        {props.children}
      </form>
    ),
  };
}

/** A sheet that is one form. */
export function FormSheet({ subtitle, ...props }: FormModalProps & { subtitle?: ReactNode }) {
  const { modal, actions, form } = useFormModal(props);
  return (
    <Sheet {...modal} footer={actions}>
      <SheetHeader title={props.title} subtitle={subtitle} />
      {form}
    </Sheet>
  );
}

/** A dialog that is one form, for a field or two. */
export function FormDialog({ body, icon, ...props }: FormModalProps & { body?: ReactNode; icon?: string }) {
  const { modal, actions, form } = useFormModal(props, o.dialogForm);
  return (
    <Dialog {...modal} title={props.title} body={body} icon={icon} actions={actions}>
      {form}
    </Dialog>
  );
}

export interface ConfirmOptions {
  title: string;
  body?: ReactNode;
  width?: number;
  confirmLabel: string;
  cancelLabel?: string;
  danger?: boolean;
  icon?: string;
  iconColor?: string;
}

export function Dialog({
  title,
  body,
  icon,
  iconColor,
  actions,
  onClose,
  children,
  width,
  closeOnBackdrop,
  whileLocked,
}: {
  title: string;
  body?: ReactNode;
  icon?: string;
  iconColor?: string;
  actions: ReactNode;
  onClose?: () => void;
  children?: ReactNode;
  width?: number;
  closeOnBackdrop?: boolean;
  /** Also shows over the lock screen: only for a dialog that shows nothing the lock protects. */
  whileLocked?: boolean;
}) {
  const titleId = useId();
  return (
    <Modal onClose={onClose} center closeOnBackdrop={closeOnBackdrop} whileLocked={whileLocked}>
      <div
        role="alertdialog"
        aria-modal
        aria-labelledby={titleId}
        className={o.dialog}
        style={width ? { width } : undefined}
      >
        <div className={o.dialogHead}>
          {icon && <Icon name={icon} size={20} color={iconColor ?? "var(--accent)"} />}
          <div id={titleId} className={cx(o.dialogTitle, o.dialogText)}>
            <WordBreaks>{title}</WordBreaks>
          </div>
        </div>
        <div className={o.dialogScroll}>
          {body && (
            <div className={cx(o.dialogBody, typeof body === "string" && o.dialogText)}>
              <WordBreaks>{body}</WordBreaks>
            </div>
          )}
          {children}
        </div>
        <div className={o.dialogActions}>{actions}</div>
      </div>
    </Modal>
  );
}

/** The names a dialog is about, such as files or conversations, below its text. */
export function DialogList({
  items,
  plain,
}: {
  items: { id: string; name: string; tooltip?: string }[];
  /** Without a box of its own, inside a `Callout`. */
  plain?: boolean;
}) {
  return (
    <ul className={cx(o.dialogList, plain && o.dialogListPlain)}>
      {items.map(({ id, name, tooltip }) => (
        <li key={id} className={o.dialogListItem} title={tooltip ?? name}>
          {name}
        </li>
      ))}
    </ul>
  );
}

const useConfirmStore = create<{
  pending: (ConfirmOptions & { resolve: (ok: boolean) => void }) | null;
}>(() => ({ pending: null }));

export function confirm(options: ConfirmOptions): Promise<boolean> {
  if (useLockStore.getState().locked) return Promise.resolve(false);
  const prev = useConfirmStore.getState().pending;
  const next = new Promise<boolean>((resolve) => useConfirmStore.setState({ pending: { ...options, resolve } }));
  prev?.resolve(false);
  return next;
}

export function ConfirmHost() {
  const strings = useUiStrings();
  const pending = useConfirmStore((st) => st.pending);
  if (!pending) return null;
  const done = (ok: boolean) => {
    if (useConfirmStore.getState().pending !== pending) return;
    useConfirmStore.setState({ pending: null });
    pending.resolve(ok);
  };
  return (
    <Dialog
      title={pending.title}
      body={pending.body}
      width={pending.width}
      icon={pending.icon ?? (pending.danger ? "warning-circle" : undefined)}
      iconColor={pending.iconColor ?? (pending.danger ? "var(--red)" : undefined)}
      onClose={() => done(false)}
      actions={
        <>
          <Button onClick={() => done(false)}>{pending.cancelLabel ?? strings.cancel}</Button>
          <Button variant={pending.danger ? "danger" : "primary"} onClick={() => done(true)} autoFocus>
            {pending.confirmLabel}
          </Button>
        </>
      }
    />
  );
}

interface Toast {
  id: number;
  text: string;
  tone: "info" | "success" | "error";
}

const useToastStore = create<{ toasts: Toast[] }>(() => ({ toasts: [] }));
let toastSeq = 0;

export function toast(text: string, tone: Toast["tone"] = "info", ms = 2600) {
  const id = ++toastSeq;
  useToastStore.setState((st) => ({ toasts: [...st.toasts, { id, text, tone }] }));
  setTimeout(() => useToastStore.setState((st) => ({ toasts: st.toasts.filter((x) => x.id !== id) })), ms);
}

export function ToastHost() {
  const toasts = useToastStore((st) => st.toasts);
  return createPortal(
    <div className={o.toasts} role="status" aria-live="polite">
      {toasts.map((x) => (
        <ToastItem key={x.id} toast={x} />
      ))}
    </div>,
    document.body,
  );
}

function ToastItem({ toast: x }: { toast: Toast }) {
  const ref = useRef<HTMLDivElement>(null);
  useExitAnimation(ref);
  return (
    <div ref={ref} className={cx(o.toast, x.tone === "error" && o.toastError, x.tone === "success" && o.toastSuccess)}>
      <Icon
        name={x.tone === "error" ? "warning-circle" : x.tone === "success" ? "check-circle" : "info"}
        fill={x.tone !== "info"}
        size={16}
      />
      {x.text}
    </div>
  );
}
