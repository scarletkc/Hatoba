import {
  cloneElement,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
  type PointerEvent,
  type ReactElement,
} from "react";
import { createPortal } from "react-dom";
import { cx } from "./cx";
import { useExitAnimation, useOverlaysLocked, windowSurface } from "./layer";
import s from "./tooltip.module.css";

/** How long the pointer rests on a control before its tooltip shows. */
export const TOOLTIP_DELAY = 500;
/**
 * For this long after a tooltip goes, the next one shows at once, so the pointer can run along a row
 * of buttons reading them.
 */
export const TOOLTIP_SKIP = 300;
/** From the control. */
const GAP = 6;
/** From the window's edges. */
const MARGIN = 8;

let warmUntil = 0;
const warm = () => Date.now() < warmUntil;
const warmUp = () => {
  warmUntil = Date.now() + TOOLTIP_SKIP;
};

/**
 * The tooltip on screen. A control inside another hears the pointer arrive before the outer one
 * hears it leave its own part, so the inner one puts this away as it shows.
 */
let current: { owner: object; hide: () => void } | null = null;

interface TriggerProps {
  title?: string;
  "data-tooltip"?: string;
  "aria-label"?: string;
  "aria-description"?: string;
  onPointerEnter?: (e: PointerEvent<HTMLElement>) => void;
  onPointerLeave?: (e: PointerEvent<HTMLElement>) => void;
  onPointerDown?: (e: PointerEvent<HTMLElement>) => void;
}

/** On a control with a tooltip of its own inside `anchor`, which shows in place of the anchor's. */
const onInner = (anchor: HTMLElement, target: EventTarget | null) => {
  const trigger = target instanceof Element ? target.closest("[data-tooltip]") : null;
  return trigger !== null && trigger !== anchor && anchor.contains(trigger);
};

interface Hover {
  anchor: HTMLElement;
  /** Past the delay. */
  shown: boolean;
  /** Shown at once, after another tooltip: it appears without a fade, as the pointer runs along. */
  instant: boolean;
}

/**
 * A control's name and shortcut, under it once a mouse rests on it. Focus doesn't show it, since a
 * click gives the focus too. A press, any key, or the pointer leaving puts it away until the pointer
 * comes back, and the pointer goes through it to what is under it.
 *
 * Its child is a single element that passes pointer handlers on to the control. As with a title, the
 * label and shortcut name a child without an `aria-label` and describe one with an `aria-label` of
 * its own, so give a control with text of its own an `aria-label`. A control whose menu is open
 * shows none, which would cover the menu, and over a control inside it with a tooltip of its own,
 * that one shows instead.
 */
export function Tooltip({
  label,
  shortcut,
  disabled,
  whileLocked,
  children,
}: {
  label: string;
  shortcut?: string;
  /** Shows nothing for now, as on the sidebar toggle while the sidebar peeks out from under it. */
  disabled?: boolean;
  /** Also shows over the lock screen: only for a control on it. */
  whileLocked?: boolean;
  children: ReactElement<TriggerProps>;
}) {
  const [hover, setHover] = useState<Hover | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const off = (useOverlaysLocked() && !whileLocked) || !!disabled;
  const shown = !!hover?.shown && !off;
  const shownRef = useRef(shown);
  shownRef.current = shown;
  const inner = useRef(false);
  const self = useRef({});

  /** `skip`: the next tooltip shows at once, as when the pointer moves on to another control. */
  const leave = useCallback((skip: boolean) => {
    clearTimeout(timer.current);
    if (skip && shownRef.current) warmUp();
    inner.current = false;
    setHover(null);
  }, []);

  /** The pointer is on the anchor itself, or on a control inside it that has a tooltip of its own. */
  const rest = useCallback((anchor: HTMLElement, onInnerTrigger: boolean) => {
    clearTimeout(timer.current);
    inner.current = onInnerTrigger;
    if (onInnerTrigger) {
      if (shownRef.current) warmUp();
      setHover({ anchor, shown: false, instant: false });
      return;
    }
    if (current && current.owner !== self.current) current.hide();
    const now = warm();
    setHover({ anchor, shown: now, instant: now });
    if (!now) timer.current = setTimeout(() => setHover((h) => h && { ...h, shown: true }), TOOLTIP_DELAY);
  }, []);

  const enter = (e: PointerEvent<HTMLElement>) => {
    const anchor = e.currentTarget;
    if (e.pointerType !== "mouse" || off) return;
    if (anchor.hasAttribute("aria-haspopup") && anchor.getAttribute("aria-expanded") === "true") return;
    rest(anchor, onInner(anchor, e.nativeEvent.target));
  };

  useEffect(() => {
    if (off) leave(false);
  }, [off, leave]);

  useEffect(() => () => clearTimeout(timer.current), []);

  useEffect(() => {
    if (!shown) return;
    const entry = {
      owner: self.current,
      hide: () => {
        clearTimeout(timer.current);
        warmUp();
        setHover((h) => h && { ...h, shown: false });
      },
    };
    current = entry;
    return () => {
      if (current === entry) current = null;
    };
  }, [shown]);

  const anchor = hover?.anchor;
  useEffect(() => {
    if (!anchor) return;
    // A control that turns disabled under the pointer may hear no more pointer events (WebKit), so the
    // pointer arriving anywhere else counts as leaving it.
    const onOver = (e: globalThis.PointerEvent) => {
      if (!(e.target instanceof Node && anchor.contains(e.target))) return leave(true);
      const now = onInner(anchor, e.target);
      if (now !== inner.current) rest(anchor, now);
    };
    const onLeaveWindow = () => leave(true);
    // Keys act as they would without the tooltip: Escape still closes what it closes.
    const onAway = () => leave(false);
    window.addEventListener("pointerover", onOver, true);
    document.documentElement.addEventListener("pointerleave", onLeaveWindow);
    window.addEventListener("keydown", onAway, true);
    window.addEventListener("wheel", onAway, { capture: true, passive: true });
    window.addEventListener("blur", onAway);
    return () => {
      window.removeEventListener("pointerover", onOver, true);
      document.documentElement.removeEventListener("pointerleave", onLeaveWindow);
      window.removeEventListener("keydown", onAway, true);
      window.removeEventListener("wheel", onAway, { capture: true });
      window.removeEventListener("blur", onAway);
    };
  }, [anchor, leave, rest]);

  const own = children.props;
  const name = own["aria-label"];
  const text = shortcut ? `${label} (${shortcut})` : label;
  // Said after the name, so only what the name doesn't say already.
  const description = name === undefined ? undefined : name.includes(label) ? shortcut : text;
  return (
    <>
      {cloneElement(children, {
        // Not the title of a row it sits in, which the browser would show too.
        title: "",
        "data-tooltip": "",
        "aria-label": name ?? text,
        "aria-description": own["aria-description"] ?? description,
        onPointerEnter: (e: PointerEvent<HTMLElement>) => {
          own.onPointerEnter?.(e);
          enter(e);
        },
        onPointerLeave: (e: PointerEvent<HTMLElement>) => {
          own.onPointerLeave?.(e);
          leave(true);
        },
        onPointerDown: (e: PointerEvent<HTMLElement>) => {
          own.onPointerDown?.(e);
          leave(false);
        },
      })}
      {shown && hover && <Bubble anchor={hover.anchor} label={label} shortcut={shortcut} instant={hover.instant} />}
    </>
  );
}

function Bubble({
  anchor,
  label,
  shortcut,
  instant,
}: {
  anchor: HTMLElement;
  label: string;
  shortcut?: string;
  instant: boolean;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [place, setPlace] = useState<CSSProperties>({ left: 0, top: 0 });
  // Below the control, centered on it, unless the window ends first: the status bar and the composer
  // sit at its bottom.
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const a = anchor.getBoundingClientRect();
    // Its layout size: the bounding box would take in the opening animation's scale.
    const width = el.offsetWidth;
    const height = el.offsetHeight;
    const b = windowSurface();
    const center = a.left + a.width / 2;
    const left = Math.max(b.left + MARGIN, Math.min(center - width / 2, b.right - width - MARGIN));
    const below = a.bottom + GAP + height <= b.bottom - MARGIN;
    setPlace({
      left,
      top: below ? a.bottom + GAP : a.top - GAP - height,
      transformOrigin: `${center - left}px ${below ? "top" : "bottom"}`,
    });
  }, [anchor, label, shortcut]);
  useExitAnimation(ref);
  return createPortal(
    <div ref={ref} role="tooltip" className={cx(s.tooltip, !instant && s.fade)} style={place}>
      <span className={s.label}>{label}</span>
      {shortcut && <kbd className={s.key}>{shortcut}</kbd>}
    </div>,
    document.body,
  );
}
