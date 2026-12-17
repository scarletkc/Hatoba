import {
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
  type RefObject,
} from "react";
import { createPortal } from "react-dom";
import { create } from "zustand";
import { Button, Icon, controlStyles } from "./controls";
import { cx } from "./cx";
import { WordBreaks } from "./layout";
import o from "./overlay.module.css";
import { useUiStrings } from "./strings";

export { o as overlayStyles };

// Overlays render into document.body, outside the app that a lock screen hides, so they hide
// themselves while the app is locked (setOverlaysLocked).
const useLockStore = create<{ locked: boolean }>(() => ({ locked: false }));

export const useOverlaysLocked = () => useLockStore((st) => st.locked);

const LAYER_ROLES = new Set(["dialog", "alertdialog", "menu", "listbox", "status"]);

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
        // No longer a layer: code that counts the open dialogs and menus by role passes over it.
        for (const el of [ghost, ...ghost.querySelectorAll("[role]")])
          if (LAYER_ROLES.has(el.getAttribute("role") ?? "")) el.removeAttribute("role");
        ghost.setAttribute("data-closing", "");
        parent.insertBefore(ghost, next?.parentNode === parent ? next : null);
        // Not the ones that loop, such as a spinner inside it: they never finish.
        const animations = ghost
          .getAnimations({ subtree: true })
          .filter((a) => Number.isFinite(a.effect?.getComputedTiming().endTime));
        if (!animations.length) ghost.remove();
        else void Promise.allSettled(animations.map((a) => a.finished)).then(() => ghost.remove());
      });
    };
  }, [ref, shown]);
}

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
  icon?: string;
  checked?: boolean;
  hint?: string;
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

export type MenuEntry = MenuItem | MenuChoice | { kind: "separator" } | { kind: "header"; label: string };

const isItem = (e: MenuEntry): e is MenuItem => e.kind === undefined || e.kind === "item";

export interface MenuAnchor {
  x: number;
  y: number;
  alignRight?: boolean;
  above?: number;
  /** The button it opened from. Pressing it again closes the menu through the button's own click. */
  trigger?: HTMLElement;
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

/**
 * Where a menu opened at `anchor` goes: inside the window, and above the point where it would run off
 * the bottom. It is placed again whenever one of `measure` changes.
 */
export function useMenuPlace(
  ref: RefObject<HTMLElement | null>,
  anchor: MenuAnchor,
  measure: readonly unknown[] = [],
): { left: number; top: number; transformOrigin: string } {
  // Measured first at the window's left edge, before any paint: at an anchor near the right edge the
  // menu would be squeezed, wrap and measure taller than it ends up, and sit that much too high.
  const [pos, setPos] = useState({ left: 0, top: anchor.y, transformOrigin: "left top" });
  const { x, y, alignRight, above } = anchor;
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    // Its layout size: the bounding box would take in the opening animation's scale.
    const r = { width: el.offsetWidth, height: el.offsetHeight };
    const b = windowSurface();
    const left = Math.max(b.left + 8, Math.min(alignRight ? x - r.width : x, b.right - r.width - 8));
    let top = y;
    const flipped = top + r.height > b.bottom - 8;
    if (flipped) top = Math.max(b.top + 8, (above ?? y - 8) - r.height);
    setPos({ left, top, transformOrigin: `${alignRight ? "right" : "left"} ${flipped ? "bottom" : "top"}` });
    // eslint-disable-next-line react-hooks/exhaustive-deps -- `measure` is the caller's list of size inputs
  }, [ref, x, y, alignRight, above, ...measure]);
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
  const pos = useMenuPlace(ref, anchor);
  const [focus, setFocus] = useState(-1);
  const items = entries.flatMap((e, i) =>
    e.kind === "separator" || e.kind === "header" || (isItem(e) && e.disabled) ? [] : [i],
  );
  const hasCheck = entries.some((x) => isItem(x) && x.checked !== undefined);
  const hasIcon = entries.some((x) => isItem(x) && x.icon !== undefined);
  const locked = useOverlaysLocked() && !whileLocked;
  const highlighted = entries[focus];
  // A choice's highlight is on its current option.
  const activeId =
    highlighted?.kind === "choice"
      ? `${id}-${focus}-${highlighted.options.findIndex((o) => o.value === highlighted.value)}`
      : highlighted && `${id}-${focus}`;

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

  const menuRef = useRef({ close, select, items, focus, highlighted, trigger: anchor.trigger, tellOpener, id });
  menuRef.current = { close, select, items, focus, highlighted, trigger: anchor.trigger, tellOpener, id };

  useEffect(() => {
    if (locked) return;
    const onDown = (e: MouseEvent) => {
      const target = e.target as Node;
      // The press then moves the focus on from what opened the menu, as it would without the menu.
      if (ref.current && !ref.current.contains(target) && !menuRef.current.trigger?.contains(target))
        menuRef.current.close();
    };
    const onKey = (e: KeyboardEvent) => {
      const {
        close: closeMenu,
        select: selectItem,
        items: curItems,
        focus: curFocus,
        highlighted: curHighlighted,
        id: menuId,
      } = menuRef.current;
      // The menu takes every key while it is open, as native menus do. Escape would otherwise also
      // close the sheet the menu opened in and drop the form's edits, and Tab would leave the menu.
      e.preventDefault();
      e.stopPropagation();
      if (e.key === "Escape") {
        closeMenu();
      } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        const idx = curItems.indexOf(curFocus);
        const step = idx < 0 ? (e.key === "ArrowDown" ? 0 : -1) : e.key === "ArrowDown" ? idx + 1 : idx - 1;
        const next = curItems[(step + curItems.length) % curItems.length] ?? -1;
        setFocus(next);
        document.getElementById(`${menuId}-${next}`)?.scrollIntoView({ block: "nearest" });
      } else if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
        if (curHighlighted?.kind !== "choice") return;
        const at = curHighlighted.options.findIndex((o) => o.value === curHighlighted.value);
        const next = curHighlighted.options[at + (e.key === "ArrowRight" ? 1 : -1)];
        if (next) curHighlighted.onChange(next.value);
      } else if (e.key === "Enter") {
        if (!curHighlighted || !isItem(curHighlighted)) closeMenu();
        else if (!curHighlighted.disabled) selectItem(curHighlighted);
      }
    };
    // Text inserted without a key press goes to the caret, which stays in the text field behind the menu.
    const onInput = (e: InputEvent) => {
      if (document.activeElement === ref.current) e.preventDefault();
    };
    // Another app took the focus. What opened the menu hears that it lost the focus, and has it again
    // when the app comes back, as it would without the menu.
    const onLeave = () => {
      menuRef.current.tellOpener(null);
      menuRef.current.close();
    };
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

  const leave = (i: number) => () => setFocus((f) => (f === i ? -1 : f));

  if (locked) return null;
  return createPortal(
    <div
      ref={ref}
      role="menu"
      tabIndex={-1}
      aria-activedescendant={activeId}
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
        if (e.kind === "separator") return <div key={i} role="separator" className={o.menuSeparator} />;
        if (e.kind === "header")
          return (
            <div key={i} className={o.menuHeader}>
              {e.label}
            </div>
          );
        if (e.kind === "choice")
          return (
            <div
              key={i}
              id={`${id}-${i}`}
              role="group"
              aria-label={e.label}
              className={cx(o.menuChoice, focus === i && o.menuChoiceFocused)}
              onMouseEnter={() => setFocus(i)}
              onMouseLeave={leave(i)}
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
        return (
          <button
            key={i}
            id={`${id}-${i}`}
            type="button"
            role={e.checked === undefined ? "menuitem" : e.keepOpen ? "menuitemcheckbox" : "menuitemradio"}
            aria-checked={e.checked}
            disabled={e.disabled}
            className={cx(o.menuItem, focus === i && o.menuItemFocused, e.danger && o.menuItemDanger)}
            onMouseEnter={() => setFocus(i)}
            onMouseLeave={leave(i)}
            onClick={() => select(e)}
          >
            {hasCheck && <span className={o.menuCheck}>{e.checked && <Icon name="check" />}</span>}
            {e.icon && <Icon name={e.icon} className={o.menuIcon} />}
            <span className={o.menuLabel}>{e.label}</span>
            {e.hint && <span className={o.menuHint}>{e.hint}</span>}
          </button>
        );
      })}
    </div>,
    document.body,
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

export interface SelectOption<V> {
  value: V;
  label: string;
  hint?: string;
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
      <button
        ref={ref}
        type="button"
        aria-label={ariaLabel}
        aria-haspopup="menu"
        aria-expanded={!!menu.anchor}
        disabled={disabled}
        className={controlStyles.popup}
        // In a form row, no wider than its cell (--popup-min-cap, layout.module.css).
        style={minWidth ? { minWidth: `min(${minWidth}px, var(--popup-min-cap, ${minWidth}px))` } : undefined}
        onClick={() => ref.current && menu.openBelow(ref.current)}
      >
        {(selected?.icon ?? icon) && <Icon name={selected?.icon ?? icon!} className={controlStyles.popupIcon} />}
        <span className={controlStyles.popupLabel} style={selected ? undefined : { color: "var(--fg2)" }}>
          {selected?.label ?? placeholder}
        </span>
        {showHint && selected?.hint && <span className={controlStyles.popupHint}>{selected.hint}</span>}
        <Icon name="caret-up-down" className={controlStyles.popupCaret} />
      </button>
      {menu.anchor && (
        <Menu
          anchor={menu.anchor}
          onClose={menu.close}
          minWidth={ref.current?.offsetWidth}
          entries={options.map((opt) => ({
            label: opt.label,
            hint: opt.hint,
            checked: Object.is(opt.value, value),
            onSelect: () => onChange(opt.value),
          }))}
        />
      )}
    </>
  );
}

/** Monotonic render-order counter so nested modals stack outer-to-inner regardless of effect order. */
let modalSeq = 0;
/** Visible modal sequence numbers sorted ascending; the last entry is the topmost modal for Escape. */
const modalStack: number[] = [];
/** Mounted modal portal containers sorted ascending by `seq`, preserving DOM stacking across lock/unlock. */
const modalPortals: { seq: number; el: HTMLDivElement }[] = [];

function mountModalPortal(seq: number, el: HTMLDivElement) {
  if (el.isConnected && modalPortals.some((entry) => entry.el === el)) return;
  const existing = modalPortals.findIndex((entry) => entry.el === el);
  if (existing >= 0) modalPortals.splice(existing, 1);
  const insertAt = modalPortals.findIndex((entry) => entry.seq > seq);
  if (insertAt < 0) {
    modalPortals.push({ seq, el });
    document.body.appendChild(el);
  } else {
    document.body.insertBefore(el, modalPortals[insertAt].el);
    modalPortals.splice(insertAt, 0, { seq, el });
  }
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
  // Connect before commit so React's autoFocus on portal children targets a connected element.
  mountModalPortal(seqRef.current, portalEl);
  const locked = useOverlaysLocked() && !whileLocked;
  // Captured while rendering: before the effect runs, React has already focused a control with
  // autoFocus inside the dialog.
  const [opener] = useState(() => focusOwner(document.activeElement) as HTMLElement | null);
  // Callers often pass a new function on every render. Reading it through a ref keeps the effect
  // from running again and pulling focus back to the first control.
  const closeRef = useRef(onClose);
  closeRef.current = onClose;
  useExitAnimation(ref, !locked);
  useLayoutEffect(() => {
    mountModalPortal(seqRef.current!, portalEl);
    return () => {
      const idx = modalPortals.findIndex((entry) => entry.el === portalEl);
      if (idx >= 0) modalPortals.splice(idx, 1);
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
  }, [portalEl]);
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
      first?.focus();
    }
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      if (modalStack[modalStack.length - 1] !== seq) return;
      e.stopPropagation();
      closeRef.current?.();
    };
    window.addEventListener("keydown", onKey);
    return () => {
      const idx = modalStack.indexOf(seq);
      if (idx >= 0) modalStack.splice(idx, 1);
      window.removeEventListener("keydown", onKey);
      // Development mode also runs this while the dialog stays open, to run the effect twice.
      if (!node?.isConnected && (whileLocked || !useLockStore.getState().locked)) opener?.focus?.();
    };
  }, [opener, locked, whileLocked]);
  // Kept mounted, so the dialog comes back as it was after unlocking with the same stacking order.
  return createPortal(
    locked ? null : (
      <div
        ref={ref}
        className={cx(o.backdrop, center && o.backdropCenter)}
        onMouseDown={(e) => {
          if (closeOnBackdrop && e.target === e.currentTarget) onClose?.();
        }}
      >
        {children}
      </div>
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
 * Cancel and the primary action, at the end of a sheet's footer. Cancel is off while the action is busy. The action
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

/** A sheet that is one form, saved by its footer's action or by Enter. It can't be closed while `busy`. */
export function FormSheet({
  title,
  subtitle,
  width,
  busy,
  submitLabel,
  closeOnBackdrop,
  className,
  onSubmit,
  onClose,
  children,
}: {
  title: ReactNode;
  subtitle?: ReactNode;
  width?: number;
  busy?: boolean;
  submitLabel: ReactNode;
  closeOnBackdrop?: boolean;
  /** The form's class. */
  className?: string;
  onSubmit: () => void;
  onClose: () => void;
  children: ReactNode;
}) {
  const formId = useId();
  return (
    <Sheet
      width={width}
      onClose={busy ? undefined : onClose}
      closeOnBackdrop={closeOnBackdrop}
      footer={<SheetActions label={submitLabel} busy={busy} form={formId} onCancel={onClose} />}
    >
      <SheetHeader title={title} subtitle={subtitle} />
      <form
        id={formId}
        className={className}
        onSubmit={(e) => {
          e.preventDefault();
          onSubmit();
        }}
      >
        {children}
      </form>
    </Sheet>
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
  /** Also shows over the lock screen: only for a dialog that shows nothing the lock protects. */
  whileLocked?: boolean;
}) {
  return (
    <Modal onClose={onClose} center whileLocked={whileLocked}>
      <div role="alertdialog" aria-modal className={o.dialog} style={width ? { width } : undefined}>
        <div className={o.dialogHead}>
          {icon && <Icon name={icon} size={20} color={iconColor ?? "var(--accent)"} />}
          <div className={cx(o.dialogTitle, o.dialogText)}>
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
