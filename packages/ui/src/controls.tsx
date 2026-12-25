import {
  forwardRef,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type ButtonHTMLAttributes,
  type InputHTMLAttributes,
  type ReactNode,
  type TextareaHTMLAttributes,
} from "react";
import { cx } from "./cx";
import { isImeEvent } from "./ime";
import s from "./controls.module.css";
import { useUiStrings } from "./strings";
import { Tooltip } from "./tooltip";

export { s as controlStyles };

export function Icon({
  name,
  fill,
  size,
  color,
  spin,
  className,
  style,
}: {
  name: string;
  fill?: boolean;
  size?: number;
  color?: string;
  /** Turns the icon while work is under way, such as a refresh. */
  spin?: boolean;
  className?: string;
  style?: React.CSSProperties;
}) {
  return (
    <i
      aria-hidden
      className={cx(fill ? "ph-fill" : "ph", `ph-${name}`, spin && s.spinner, className)}
      style={{ fontSize: size, color, ...style }}
    />
  );
}

export function DisclosureCaret({ open, size, className }: { open: boolean; size?: number; className?: string }) {
  return (
    <Icon name="caret-right" size={size} className={cx(s.disclosureCaret, open && s.disclosureCaretOpen, className)} />
  );
}

/** The header of something it shows and hides: its caret turns as that opens. */
export function DisclosureButton({
  open,
  icon,
  caretFirst,
  className,
  children,
  ...rest
}: ButtonHTMLAttributes<HTMLButtonElement> & {
  open: boolean;
  icon?: string;
  /** The caret leads the label, as in a form, rather than following it. */
  caretFirst?: boolean;
}) {
  const caret = <DisclosureCaret open={open} size={12} />;
  return (
    <button type="button" aria-expanded={open} className={cx(s.disclosure, className)} {...rest}>
      {caretFirst && caret}
      {icon && <Icon name={icon} size={14} />}
      {children}
      {!caretFirst && caret}
    </button>
  );
}

type ButtonVariant = "default" | "primary" | "danger";

export interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: ButtonVariant;
  size?: "md" | "sm" | "xs";
  icon?: string;
  trailingIcon?: string;
  busy?: boolean;
}

export const Button = forwardRef<HTMLButtonElement, ButtonProps>(function Button(
  {
    variant = "default",
    size = "md",
    icon,
    trailingIcon,
    busy,
    className,
    children,
    disabled,
    type = "button",
    ...rest
  },
  ref,
) {
  return (
    <button
      ref={ref}
      type={type}
      disabled={disabled || busy}
      aria-busy={busy || undefined}
      className={cx(
        s.button,
        variant === "primary" && s.primary,
        variant === "danger" && s.danger,
        size === "sm" && s.small,
        size === "xs" && s.tiny,
        className,
      )}
      {...rest}
    >
      {icon && <Icon name={busy ? "circle-notch" : icon} className={cx(s.icon, busy && s.spinner)} />}
      {/* Without an icon to swap, the label stays (hidden) to hold the width
          and the spinner sits over it. */}
      {/* None for an icon alone, whose gap would push the icon off center. */}
      {(children != null || trailingIcon) && (
        <span className={cx(s.buttonLabel, busy && !icon && s.buttonLabelHidden)}>
          {children}
          {trailingIcon && <Icon name={trailingIcon} className={s.icon} style={{ fontSize: 12 }} />}
        </span>
      )}
      {busy && !icon && (
        <span className={s.buttonBusy}>
          <Icon name="circle-notch" className={cx(s.icon, s.spinner)} />
        </span>
      )}
    </button>
  );
});

/** `plain` keeps the font of the text it sits in, for text that also does something, such as a breadcrumb. */
type LinkTone = "accent" | "danger" | "muted" | "plain";

export function LinkButton({
  icon,
  spin,
  tone,
  className,
  children,
  type = "button",
  ...rest
}: ButtonHTMLAttributes<HTMLButtonElement> & { icon?: string; spin?: boolean; tone?: LinkTone }) {
  return (
    <button
      type={type}
      className={cx(
        s.link,
        tone === "danger" && s.linkDanger,
        tone === "muted" && s.linkMuted,
        tone === "plain" && s.linkPlain,
        className,
      )}
      {...rest}
    >
      {icon && <Icon name={icon} size={14} spin={spin} />}
      {children}
    </button>
  );
}

// Its tooltip takes the place of a title.
export interface IconButtonProps extends Omit<ButtonHTMLAttributes<HTMLButtonElement>, "title"> {
  icon: string;
  label: string;
  /** Shown as a key beside the label in the tooltip, and read with the label. */
  shortcut?: string;
  /** What the tooltip says in place of the label, such as why the button is disabled. */
  hint?: string;
  active?: boolean;
  size?: number;
  fill?: boolean;
  /** Turns the icon while the button's work is under way. */
  spin?: boolean;
  small?: boolean;
  danger?: boolean;
  /** Its tooltip also shows over the lock screen: only for a button on it. */
  whileLocked?: boolean;
  /** Shown after the icon, such as a count or a word. */
  children?: ReactNode;
}

export const IconButton = forwardRef<HTMLButtonElement, IconButtonProps>(function IconButton(
  {
    icon,
    label,
    shortcut,
    hint,
    active,
    size,
    fill,
    spin,
    small,
    danger,
    whileLocked,
    className,
    type = "button",
    children,
    ...rest
  },
  ref,
) {
  return (
    <Tooltip label={hint ?? label} shortcut={shortcut} whileLocked={whileLocked}>
      <button
        ref={ref}
        type={type}
        // Without a hint, the tooltip names the button, with its shortcut.
        aria-label={hint === undefined ? undefined : label}
        className={cx(
          s.iconButton,
          small && s.iconButtonSmall,
          danger && s.iconButtonDanger,
          active && s.iconButtonActive,
          className,
        )}
        {...rest}
      >
        <Icon name={icon} size={size} fill={fill} spin={spin} />
        {children}
      </button>
    </Tooltip>
  );
});

export interface PopupButtonProps extends Omit<ButtonHTMLAttributes<HTMLButtonElement>, "children"> {
  /** Whether its menu is open. */
  open: boolean;
  icon?: string;
  /** What is chosen now. */
  label?: ReactNode;
  /** Shown in place of the label while nothing is chosen. */
  placeholder?: ReactNode;
  hint?: ReactNode;
  monoHint?: boolean;
}

/** The button of `PopupSelect`, for a menu that holds more than one plain list of choices. */
export const PopupButton = forwardRef<HTMLButtonElement, PopupButtonProps>(function PopupButton(
  { open, icon, label, placeholder, hint, monoHint, className, ...rest },
  ref,
) {
  return (
    <button
      ref={ref}
      type="button"
      aria-haspopup="menu"
      aria-expanded={open}
      className={cx(s.popup, className)}
      {...rest}
    >
      {icon && <Icon name={icon} className={s.popupIcon} />}
      <span className={s.popupLabel} style={label ? undefined : { color: "var(--fg2)" }}>
        {label ?? placeholder}
      </span>
      {hint && <span className={cx(s.popupHint, monoHint && s.popupHintMono)}>{hint}</span>}
      <Icon name="caret-up-down" className={s.popupCaret} />
    </button>
  );
});

export interface FilterButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  icon: string;
  /** Whether it filters the list now. */
  on: boolean;
  /** For a filter with a menu of choices: whether that menu is open. Without it, a press turns the filter on or off. */
  open?: boolean;
}

/** A filter above a list. */
export const FilterButton = forwardRef<HTMLButtonElement, FilterButtonProps>(function FilterButton(
  { icon, on, open, className, children, ...rest },
  ref,
) {
  const menu = open !== undefined;
  return (
    <button
      ref={ref}
      type="button"
      aria-pressed={menu ? undefined : on}
      aria-haspopup={menu ? "menu" : undefined}
      aria-expanded={open}
      className={cx(s.filter, on && s.filterOn, className)}
      {...rest}
    >
      <Icon name={icon} fill={!menu && on} />
      {children}
      {menu && <Icon name="caret-down" className={s.filterCaret} />}
    </button>
  );
});

export interface TextFieldProps extends Omit<InputHTMLAttributes<HTMLInputElement>, "size"> {
  mono?: boolean;
  large?: boolean;
  invalid?: boolean;
  /** Keeps line breaks, which an `<input>` drops from its value. A `secret` field does so only while it shows its text. */
  multiline?: boolean;
  secret?: boolean;
  /** Whether a `secret` field shows its text, for a caller that has to know; without it the field keeps track itself. */
  revealed?: boolean;
  onRevealedChange?: (revealed: boolean) => void;
  leading?: ReactNode;
  trailing?: ReactNode;
  fieldClassName?: string;
}

export const TextField = forwardRef<HTMLInputElement, TextFieldProps>(function TextField(
  {
    mono,
    large,
    invalid,
    multiline,
    secret,
    revealed: controlled,
    onRevealedChange,
    leading,
    trailing,
    fieldClassName,
    className,
    type,
    ...rest
  },
  ref,
) {
  const strings = useUiStrings();
  const [own, setOwn] = useState(false);
  const revealed = controlled ?? own;
  const toggle = () => {
    setOwn(!revealed);
    onRevealedChange?.(!revealed);
  };
  const lines = multiline && (!secret || revealed);
  // Both take the props and events a field uses, so callers see one type.
  const Input = (lines ? "textarea" : "input") as "input";
  return (
    <div
      className={cx(
        s.field,
        lines && s.fieldMultiline,
        large && s.fieldLarge,
        mono && s.fieldMono,
        invalid && s.fieldInvalid,
        secret && !revealed && s.fieldSecret,
        fieldClassName,
      )}
    >
      {leading && <span className={s.fieldAdornment}>{leading}</span>}
      <Input
        ref={ref}
        type={lines ? undefined : secret ? (revealed ? "text" : "password") : (type ?? "text")}
        spellCheck={false}
        autoComplete="off"
        autoCorrect="off"
        autoCapitalize="off"
        aria-invalid={invalid || undefined}
        className={className}
        {...rest}
      />
      {secret && (
        <Tooltip label={revealed ? strings.hide : strings.show}>
          <button type="button" className={s.fieldAdornmentButton} onClick={toggle}>
            <Icon name={revealed ? "eye-slash" : "eye"} />
          </button>
        </Tooltip>
      )}
      {trailing && <span className={s.fieldAdornment}>{trailing}</span>}
    </div>
  );
});

export const TextArea = forwardRef<HTMLTextAreaElement, TextareaHTMLAttributes<HTMLTextAreaElement>>(function TextArea(
  { className, ...rest },
  ref,
) {
  return <textarea ref={ref} spellCheck={false} className={cx(s.textarea, className)} {...rest} />;
});

/**
 * Names something in its own row: Enter or leaving the field saves, Escape cancels. The row under it gets none of its
 * keys and clicks.
 */
export function NameField({
  initial,
  label,
  selectTo = initial.length,
  maxLength,
  className,
  onSave,
  onCancel,
  returnFocus,
}: {
  initial: string;
  label: string;
  /** Selects only this much from the start, such as a file's name without its extension. */
  selectTo?: number;
  maxLength?: number;
  className?: string;
  /** `byKey` when Enter saves it, rather than the focus leaving it. */
  onSave: (value: string, byKey: boolean) => void;
  onCancel: () => void;
  /** Takes the focus when Enter or Escape closes the field, which would otherwise drop it to the page. */
  returnFocus: () => void;
}) {
  const ref = useRef<HTMLInputElement>(null);
  const done = useRef(false);
  const [value, setValue] = useState(initial);
  const select = useRef(selectTo);
  useEffect(() => {
    ref.current?.focus();
    ref.current?.setSelectionRange(0, select.current);
  }, []);

  const finish = (save: boolean, byKey: boolean) => {
    if (done.current) return;
    done.current = true;
    if (save) onSave(value, byKey);
    else onCancel();
    // After `done` is set, so the blur this causes doesn't save what Escape cancelled.
    if (byKey) returnFocus();
  };

  return (
    <input
      ref={ref}
      className={cx(s.nameField, className)}
      value={value}
      maxLength={maxLength}
      aria-label={label}
      spellCheck={false}
      autoComplete="off"
      onChange={(e) => setValue(e.target.value)}
      onClick={(e) => e.stopPropagation()}
      onDoubleClick={(e) => e.stopPropagation()}
      onBlur={() => finish(true, false)}
      onKeyDown={(e) => {
        e.stopPropagation();
        if (e.key === "Enter") {
          if (isImeEvent(e)) return;
          e.preventDefault();
          finish(true, true);
        } else if (e.key === "Escape") {
          e.preventDefault();
          finish(false, true);
        }
      }}
    />
  );
}

export interface SegmentOption<V extends string> {
  value: V;
  label: string;
  icon?: string;
  /** Names the segment in a tooltip, where a narrow page shows only its icon. */
  title?: string;
  disabled?: boolean;
}

export function Segmented<V extends string>({
  value,
  options,
  onChange,
  ariaLabel,
  className,
}: {
  value: V;
  options: SegmentOption<V>[];
  onChange: (v: V) => void;
  ariaLabel?: string;
  className?: string;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [pill, setPill] = useState<{ x: number; y: number; w: number; h: number } | null>(null);
  // Placed once before it slides: a pill that slid in from the corner on first paint would look broken.
  const [placed, setPlaced] = useState(false);
  // Callers pass a new options array on every render; the labels are what can move the segments.
  const labels = options.map((o) => o.label).join("\n");
  useLayoutEffect(() => {
    const root = ref.current;
    if (!root) return;
    const place = () => {
      const on = root.querySelector<HTMLElement>('[aria-checked="true"]');
      const next = on && { x: on.offsetLeft, y: on.offsetTop, w: on.offsetWidth, h: on.offsetHeight };
      setPill((cur) =>
        cur && next && cur.x === next.x && cur.y === next.y && cur.w === next.w && cur.h === next.h ? cur : next,
      );
    };
    place();
    const frame = requestAnimationFrame(() => setPlaced(true));
    if (typeof ResizeObserver === "undefined") return () => cancelAnimationFrame(frame);
    const observer = new ResizeObserver(place);
    observer.observe(root);
    return () => {
      cancelAnimationFrame(frame);
      observer.disconnect();
    };
  }, [value, labels]);
  return (
    <div ref={ref} className={cx(s.segmented, className)} role="radiogroup" aria-label={ariaLabel}>
      {pill && (
        <span
          className={s.segmentPill}
          data-placed={placed || undefined}
          style={{ width: pill.w, height: pill.h, transform: `translate(${pill.x}px, ${pill.y}px)` }}
        />
      )}
      {options.map((o) => {
        const segment = (
          <button
            key={o.value}
            type="button"
            role="radio"
            aria-checked={o.value === value}
            disabled={o.disabled}
            className={cx(s.segment, o.value === value && s.segmentOn)}
            aria-label={o.title && o.label}
            onClick={() => onChange(o.value)}
          >
            {o.icon && <Icon name={o.icon} />}
            <span data-label={o.label}>{o.label}</span>
          </button>
        );
        return o.title ? (
          <Tooltip key={o.value} label={o.title}>
            {segment}
          </Tooltip>
        ) : (
          segment
        );
      })}
    </div>
  );
}

export function Stepper({
  value,
  min,
  max,
  downLabel,
  upLabel,
  onChange,
}: {
  value: number;
  min: number;
  max: number;
  downLabel: string;
  upLabel: string;
  onChange: (v: number) => void;
}) {
  return (
    <div className={s.stepper}>
      <Tooltip label={downLabel}>
        <button type="button" disabled={value <= min} onClick={() => onChange(value - 1)}>
          <Icon name="minus" />
        </button>
      </Tooltip>
      <span className={s.stepValue} aria-live="polite">
        {value}
      </span>
      <Tooltip label={upLabel}>
        <button type="button" disabled={value >= max} onClick={() => onChange(value + 1)}>
          <Icon name="plus" />
        </button>
      </Tooltip>
    </div>
  );
}

export function Switch({
  checked,
  onChange,
  label,
  disabled,
}: {
  checked: boolean;
  onChange: (v: boolean) => void;
  label: string;
  disabled?: boolean;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      className={cx(s.switch, checked && s.switchOn)}
      onClick={() => onChange(!checked)}
    >
      <span className={s.switchKnob} />
    </button>
  );
}

export function Checkbox({
  checked,
  onChange,
  disabled,
  describedBy,
  className,
  children,
}: {
  checked: boolean;
  onChange: (v: boolean) => void;
  disabled?: boolean;
  /** Ids of what tells this choice apart from others with the same label. */
  describedBy?: string;
  className?: string;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      role="checkbox"
      aria-checked={checked}
      aria-describedby={describedBy}
      disabled={disabled}
      className={cx(s.checkbox, checked && s.checkboxOn, className)}
      onClick={() => onChange(!checked)}
    >
      <span className={s.checkboxBox}>
        <Icon name="check" />
      </span>
      <span>{children}</span>
    </button>
  );
}

/** The mark of `Radio` and `OptionCard`. */
export function RadioMark({ checked }: { checked: boolean }) {
  return <span className={cx(s.radioMark, checked && s.radioMarkOn)} />;
}

/** One of a few choices, in a group with the role `radiogroup`. */
export function Radio({
  checked,
  onSelect,
  children,
}: {
  checked: boolean;
  onSelect: () => void;
  children: ReactNode;
}) {
  return (
    <button type="button" role="radio" aria-checked={checked} className={s.radio} onClick={onSelect}>
      <RadioMark checked={checked} />
      {children}
    </button>
  );
}

export function StatusDot({ color, size = 7 }: { color: string; size?: number }) {
  return <span className={s.dot} style={{ background: color, width: size, height: size }} />;
}

export function Spinner({ size = 14 }: { size?: number }) {
  return <Icon name="circle-notch" spin size={size} />;
}

export function Badge({ children }: { children: ReactNode }) {
  return <span className={s.badge}>{children}</span>;
}
