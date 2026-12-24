import type { ButtonHTMLAttributes, HTMLAttributes, ReactNode } from "react";
import { Icon, RadioMark, Spinner } from "./controls";
import { cx } from "./cx";
import { WordBreaks } from "./layout";
import p from "./patterns.module.css";

export { p as patternStyles };

export function ListRow({
  leading,
  status,
  trailing,
  size = "md",
  interactive,
  selected,
  className,
  bodyClassName,
  children,
  ...rest
}: HTMLAttributes<HTMLDivElement> & {
  leading?: ReactNode;
  status?: ReactNode;
  trailing?: ReactNode;
  size?: "md" | "sm";
  interactive?: boolean;
  selected?: boolean;
  bodyClassName?: string;
}) {
  return (
    <div
      className={cx(
        p.row,
        size === "sm" && p.rowSmall,
        (interactive || selected) && p.rowInteractive,
        selected && p.rowSelected,
        className,
      )}
      {...rest}
    >
      {leading && <span className={p.rowLeading}>{leading}</span>}
      <div className={cx(p.rowBody, bodyClassName)}>
        {children}
        {status}
      </div>
      {trailing && <div className={p.rowTrailing}>{trailing}</div>}
    </div>
  );
}

/** The part of a list's row that opens what the row shows, beside the row's own buttons and switches. */
export function RowButton({
  top,
  className,
  ...rest
}: ButtonHTMLAttributes<HTMLButtonElement> & {
  /** Its icon lines up with the first line, for a row whose text can run to several. */
  top?: boolean;
}) {
  return <button type="button" className={cx(p.rowButton, top && p.rowButtonTop, className)} {...rest} />;
}

export type StatusTone = "success" | "error" | "warning" | "update" | "progress" | "neutral";

const STATUS_ICON: Record<StatusTone, string | null> = {
  success: "check-circle",
  error: "warning-circle",
  warning: "warning",
  update: "arrow-circle-down",
  progress: null,
  neutral: null,
};

export function StatusLine({
  tone = "neutral",
  icon,
  className,
  children,
}: {
  tone?: StatusTone;
  icon?: string;
  className?: string;
  children: ReactNode;
}) {
  const name = icon ?? STATUS_ICON[tone];
  return (
    <span
      role={tone === "progress" ? "status" : undefined}
      className={cx(
        p.status,
        tone === "success" && p.statusSuccess,
        tone === "warning" && p.statusWarning,
        tone === "error" && p.statusError,
        tone === "update" && p.statusUpdate,
        className,
      )}
    >
      {tone === "progress" ? (
        <Spinner size={14} />
      ) : (
        name && <Icon name={name} fill={tone !== "neutral" && tone !== "update"} />
      )}
      <span className={p.statusText}>{children}</span>
    </span>
  );
}

interface MessageProps {
  className?: string;
  icon?: string;
  children: ReactNode;
}

function Message({ className, icon, children, tone }: MessageProps & { tone: "hint" | "warning" | "error" }) {
  return (
    <div className={cx(p[tone], icon && p.messageIcon, className)} role={tone === "error" ? "alert" : undefined}>
      {icon && <Icon name={icon} />}
      {icon ? <span>{children}</span> : children}
    </div>
  );
}

export function HintText(props: MessageProps) {
  return <Message tone="hint" {...props} />;
}

export function WarningText({ icon = "warning", ...props }: MessageProps) {
  return <Message tone="warning" icon={icon} {...props} />;
}

export function ErrorText(props: MessageProps) {
  return <Message tone="error" {...props} />;
}

export type ChipTone = "neutral" | "success" | "error" | "warning" | "accent";

export function Chip({
  tone = "neutral",
  icon,
  busy,
  mono,
  className,
  children,
  ...rest
}: HTMLAttributes<HTMLSpanElement> & {
  tone?: ChipTone;
  icon?: string;
  busy?: boolean;
  mono?: boolean;
}) {
  return (
    <span
      className={cx(
        p.chip,
        tone === "success" && p.chipSuccess,
        tone === "error" && p.chipError,
        tone === "warning" && p.chipWarning,
        tone === "accent" && p.chipAccent,
        mono && p.chipMono,
        className,
      )}
      {...rest}
    >
      {busy ? <Spinner size={12} /> : icon && <Icon name={icon} />}
      {children}
    </span>
  );
}

export function Card({
  interactive,
  className,
  children,
  ...rest
}: HTMLAttributes<HTMLDivElement> & { interactive?: boolean }) {
  return (
    <div className={cx(p.card, interactive && p.cardInteractive, className)} {...rest}>
      {children}
    </div>
  );
}

/** A few choices that each need a sentence, one of which is picked. Holds `OptionCard`s. */
export function OptionCards({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className={p.options} role="radiogroup" aria-label={label}>
      {children}
    </div>
  );
}

export function OptionCard({
  selected,
  icon,
  title,
  badge,
  body,
  onSelect,
}: {
  selected: boolean;
  icon: string;
  title: ReactNode;
  /** Beside the title, such as a "Recommended" `Chip`. */
  badge?: ReactNode;
  body: ReactNode;
  onSelect: () => void;
}) {
  return (
    <button
      type="button"
      role="radio"
      aria-checked={selected}
      className={cx(p.option, selected && p.optionOn)}
      onClick={onSelect}
    >
      <RadioMark checked={selected} />
      <span className={p.optionText}>
        <span className={p.optionTitle}>
          {title}
          {badge}
        </span>
        <span className={p.optionBody}>
          <WordBreaks>{body}</WordBreaks>
        </span>
      </span>
      <Icon name={icon} className={p.optionIcon} />
    </button>
  );
}
