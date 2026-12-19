import { Fragment, forwardRef, useState, type CSSProperties, type ReactNode } from "react";
import { Icon, IconButton, controlStyles } from "./controls";
import { cx } from "./cx";
import { isImeEvent } from "./ime";
import l from "./layout.module.css";
import { useUiStrings } from "./strings";
import { tagColor } from "./tags";
import { Tooltip } from "./tooltip";

export { l as layoutStyles };

export function PageHeader({
  title,
  views,
  count,
  search,
  children,
}: {
  title: ReactNode;
  /** A switch between the page's views, kept right of the title where neither the count nor the actions move it. */
  views?: ReactNode;
  count?: ReactNode;
  search?: ReactNode;
  children?: ReactNode;
}) {
  return (
    <div className={l.pageHeader}>
      <div className={l.pageTitle}>{title}</div>
      {views && <div className={l.pageViews}>{views}</div>}
      {count !== undefined && <div className={l.pageCount}>{count}</div>}
      {(search || children) && (
        <div className={l.pageActions}>
          {search}
          {children && <div className={l.pageButtons}>{children}</div>}
        </div>
      )}
    </div>
  );
}

export const SearchField = forwardRef<
  HTMLInputElement,
  {
    value: string;
    onChange: (v: string) => void;
    placeholder: string;
    shortcut?: string;
    width?: number;
    onFocus?: () => void;
    onBlur?: () => void;
    popup?: { id: string; open: boolean; active?: string };
    clearLabel?: string;
    fill?: boolean;
    className?: string;
  }
>(function SearchField(
  { value, onChange, placeholder, shortcut, width, onFocus, onBlur, popup, clearLabel, fill, className },
  ref,
) {
  return (
    <label
      className={cx(l.search, fill && l.searchFill, className)}
      style={width ? ({ "--search-width": `${width}px` } as CSSProperties) : undefined}
    >
      <Icon name="magnifying-glass" />
      <input
        ref={ref}
        type="search"
        value={value}
        placeholder={placeholder}
        spellCheck={false}
        aria-label={placeholder}
        role={popup ? "combobox" : undefined}
        aria-autocomplete={popup ? "list" : undefined}
        aria-expanded={popup ? popup.open : undefined}
        aria-controls={popup?.open ? popup.id : undefined}
        aria-activedescendant={popup?.open ? popup.active : undefined}
        onFocus={onFocus}
        onBlur={onBlur}
        onChange={(e) => onChange(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Escape" && value) {
            e.preventDefault();
            e.stopPropagation();
            onChange("");
          }
        }}
      />
      {shortcut && !value && <span className={l.searchKbd}>{shortcut}</span>}
      {clearLabel && value && (
        <IconButton
          small
          fill
          icon="x-circle"
          size={14}
          label={clearLabel}
          className={l.searchClear}
          onClick={(e) => {
            onChange("");
            e.currentTarget.parentElement?.querySelector("input")?.focus();
          }}
        />
      )}
    </label>
  );
});

export function Section({ title, children, style }: { title?: ReactNode; children: ReactNode; style?: CSSProperties }) {
  return (
    <div className={l.section} style={style}>
      {title && <div className={l.sectionTitle}>{title}</div>}
      {children}
    </div>
  );
}

export function Group({ children, style }: { children: ReactNode; style?: CSSProperties }) {
  return (
    <div className={l.group} style={style}>
      {children}
    </div>
  );
}

export function FormRow({
  label,
  children,
  columns,
  top,
  error,
  htmlFor,
}: {
  label: ReactNode;
  children: ReactNode;
  columns?: string;
  top?: boolean;
  error?: string | null;
  htmlFor?: string;
}) {
  return (
    <div
      className={cx(l.formRow, top && l.formRowTop)}
      style={columns ? ({ "--form-columns": columns } as CSSProperties) : undefined}
    >
      <label className={l.formLabel} htmlFor={htmlFor}>
        {label}
      </label>
      {/* One wrapper with and without an error: another element would mount the field again, which takes its focus. */}
      <div className={cx(!error && l.formFieldOnly)}>
        {children}
        {error && (
          <div className={l.formError} role="alert">
            {error}
          </div>
        )}
      </div>
    </div>
  );
}

export function Row({ label, children, tall }: { label: ReactNode; children?: ReactNode; tall?: boolean }) {
  return (
    <div className={cx(l.row, tall && l.rowTall)}>
      <span className={l.rowLabel}>{label}</span>
      {children}
    </div>
  );
}

export function RowValue({ children, mono }: { children: ReactNode; mono?: boolean }) {
  return (
    <span className={l.rowValue} style={mono ? { fontFamily: "var(--font-mono)", fontSize: 12 } : undefined}>
      {children}
    </span>
  );
}

const CJK = /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}]/u;
const LETTER_START = /^[\p{L}\p{N}]/u;
const LETTER_END = /[\p{L}\p{N}ー]$/u;
/** Japanese particles and endings, also those that go on in Han (を通して, に従って): part of the word before. */
const PARTICLE = /^(?:[\p{Script=Hiragana}ー]+$|[をに])/u;
/** A Han character the segmenter leaves alone, mostly the end of the word before it (服务|器). */
const LONE_HAN = /^\p{Script=Han}$/u;
/**
 * Prefixes, which start the Han or katakana word after them (不|完整, 主|密码, 再|インストール). Before anything else
 * they end a word, such as a name (阿里|云”), and after another lone Han character they stay with it, as the two can be
 * one word (从|不).
 */
const PREFIX = /^[不未无無非新主再重自云雲子全各最总總]$/u;
const PREFIXED = /^[\p{Script=Han}\p{Script=Katakana}]/u;
/** Particles after which even a lone Han character starts the next word (的|密钥, を|待って). */
const PHRASE_END = /^(?:[的了]|[\p{Script=Hiragana}ー]*[をにがはでとのもへやかて])$/u;
const KATAKANA = /^[\p{Script=Katakana}ー]+$/u;
/** A Japanese verb stem before a verb: one compound verb (貼り|付け, 切り|替わります). */
const VERB_STEM = /\p{Script=Han}[いきぎしちひびみりえけげせぜねべめれじ]$/u;
const VERB = /^\p{Script=Han}+\p{Script=Hiragana}/u;
const HONORIFIC = /^[おご]$/u;
const HAN_START = /^\p{Script=Han}/u;
/** Words the segmenter's dictionary lacks, so it splits them into words it knows (工作|階段, 以上|傳到). */
const WORDS = ["工作階段", "應用程式", "用户名", "保险库", "保險庫", "上传", "上傳"];
const segmenters = new Map<string, Intl.Segmenter>();

/**
 * The runs of `text` that a line must not break inside, for a `<wbr>` between each two under `word-break: keep-all`.
 * CJK has no spaces between words, so a browser would break between any two characters, also inside a word.
 * `Intl.Segmenter` finds the words, and a run ends between two words of which one is CJK. Its dictionary splits some
 * words, so a lone Han character, kana endings and katakana stay with the word before them, a prefix with the word
 * after it, and a Japanese compound verb stays whole. Spaces and punctuation keep their own breaks under `keep-all`.
 * Text without CJK is one run.
 */
export function wordRuns(text: string, locale?: string): string[] {
  if (!CJK.test(text) || typeof Intl.Segmenter !== "function") return [text];
  const inWord = new Set<number>();
  for (const word of WORDS) {
    for (let at = text.indexOf(word); at !== -1; at = text.indexOf(word, at + 1)) {
      for (let i = at + 1; i < at + word.length; i++) inWord.add(i);
    }
  }
  const list = words(text, locale);
  const prefix = (i: number) => PREFIX.test(list[i]?.segment ?? "") && PREFIXED.test(list[i + 1]?.segment ?? "");
  const runs: string[] = [];
  let previous = "";
  for (const [i, { segment, index }] of list.entries()) {
    const last = runs.at(-1);
    const startsWord = !LONE_HAN.test(segment) || PHRASE_END.test(previous) || (prefix(i) && !LONE_HAN.test(previous));
    const breaks =
      last !== undefined &&
      !inWord.has(index) &&
      LETTER_END.test(last) &&
      LETTER_START.test(segment) &&
      (CJK.test(previous) || CJK.test(segment)) &&
      !PARTICLE.test(segment) &&
      startsWord &&
      !prefix(i - 1) &&
      !(KATAKANA.test(previous) && KATAKANA.test(segment)) &&
      !(VERB_STEM.test(last) && VERB.test(segment));
    if (last === undefined || breaks) runs.push(segment);
    else runs[runs.length - 1] = last + segment;
    previous = segment;
  }
  return runs;
}

/** The segmenter's words, with the honorific お or ご, which it splits off, back on the word after it (お|試し). */
function words(text: string, locale?: string): { segment: string; index: number }[] {
  const key = locale ?? "";
  let segmenter = segmenters.get(key);
  if (!segmenter) {
    segmenter = new Intl.Segmenter(locale, { granularity: "word" });
    segmenters.set(key, segmenter);
  }
  const result: { segment: string; index: number }[] = [];
  for (const { segment, index } of segmenter.segment(text)) {
    const before = result.at(-1);
    if (before && HONORIFIC.test(before.segment) && HAN_START.test(segment)) before.segment += segment;
    else result.push({ segment, index });
  }
  return result;
}

/** A command-line option, which browsers break after the hyphen that starts it (ssh -|L). */
const OPTION = /((?<=^|[\s(（「『])--?[\p{L}\p{N}][\p{L}\p{N}-]*)/u;

/**
 * Only for an element with `word-break: keep-all`, which leaves the `<wbr>`s put between the runs of `wordRuns` as the
 * only breaks inside CJK. A command-line option stays whole (ssh -L). Anything but a string passes through unchanged.
 */
export function WordBreaks({ children }: { children: ReactNode }) {
  if (typeof children !== "string") return children;
  const lang = typeof document === "undefined" ? undefined : document.documentElement.lang || undefined;
  return wordRuns(children, lang).map((run, i) => (
    <Fragment key={i}>
      {i > 0 && <wbr />}
      {run.split(OPTION).map((part, j) => (
        <Fragment key={j}>{j % 2 ? <span className={l.option}>{part}</span> : part}</Fragment>
      ))}
    </Fragment>
  ));
}

export function EmptyState({
  icon,
  title,
  body,
  actions,
  foot,
  compact,
}: {
  icon: string;
  title: ReactNode;
  body?: ReactNode;
  actions?: ReactNode;
  foot?: ReactNode;
  compact?: boolean;
}) {
  return (
    <div className={cx(l.empty, compact && l.emptyCompact)}>
      <div className={l.emptyIcon}>
        <Icon name={icon} />
      </div>
      <div className={l.emptyTitle}>
        <WordBreaks>{title}</WordBreaks>
      </div>
      {body && (
        <div className={l.emptyBody}>
          <WordBreaks>{body}</WordBreaks>
        </div>
      )}
      {actions && <div className={l.emptyActions}>{actions}</div>}
      {foot && <div className={l.emptyFoot}>{foot}</div>}
    </div>
  );
}

/** Keeps its full width unless `className` lets it shrink; then a long name is cut off. */
export function Tag({ name, className }: { name: string; className?: string }) {
  return (
    <span className={cx(controlStyles.tag, className)}>
      <span className={controlStyles.tagDot} style={{ background: tagColor(name) }} />
      <span className={controlStyles.tagName}>{name}</span>
    </span>
  );
}

export function TagChip({ name, removeLabel, onRemove }: { name: string; removeLabel: string; onRemove: () => void }) {
  return (
    <span className={l.tagChip}>
      <span className={controlStyles.tagDot} style={{ background: tagColor(name) }} />
      <span className={controlStyles.tagName}>{name}</span>
      <Tooltip label={removeLabel}>
        <button type="button" onClick={onRemove}>
          <Icon name="x" />
        </button>
      </Tooltip>
    </span>
  );
}

export function TagInput({
  value,
  onChange,
  placeholder,
  suggestions = [],
}: {
  value: string[];
  onChange: (tags: string[]) => void;
  placeholder: string;
  suggestions?: string[];
}) {
  const strings = useUiStrings();
  const [draft, setDraft] = useState("");
  const listId = "tag-suggestions";
  const add = (raw: string) => {
    const tag = raw.trim().replace(/\s+/g, "-");
    if (tag && !value.includes(tag)) onChange([...value, tag]);
    setDraft("");
  };
  return (
    <div className={l.tagInput}>
      {value.map((tag) => (
        <TagChip
          key={tag}
          name={tag}
          removeLabel={strings.removeTag(tag)}
          onRemove={() => onChange(value.filter((x) => x !== tag))}
        />
      ))}
      <input
        value={draft}
        list={listId}
        placeholder={value.length ? "" : placeholder}
        spellCheck={false}
        onChange={(e) => {
          const v = e.target.value;
          if (v.endsWith(",")) add(v.slice(0, -1));
          else setDraft(v);
        }}
        onBlur={() => draft && add(draft)}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            if (isImeEvent(e)) return;
            e.preventDefault();
            add(draft);
          } else if (e.key === "Backspace" && !draft && value.length) {
            onChange(value.slice(0, -1));
          }
        }}
      />
      <datalist id={listId}>
        {suggestions
          .filter((s) => !value.includes(s))
          .map((s) => (
            <option key={s} value={s} />
          ))}
      </datalist>
    </div>
  );
}

export function Callout({
  icon,
  iconColor,
  title,
  children,
}: {
  icon: string;
  iconColor?: string;
  title?: ReactNode;
  children?: ReactNode;
}) {
  return (
    <div className={l.callout}>
      <Icon name={icon} size={16} color={iconColor ?? "var(--fg2)"} style={{ marginTop: 1 }} />
      <div className={l.calloutText}>
        {title && <div className={l.calloutTitle}>{title}</div>}
        {children && <div className={l.calloutBody}>{children}</div>}
      </div>
    </div>
  );
}

export function StatusTile({ icon, color, spin }: { icon: string; color: string; spin?: boolean }) {
  return (
    <div className={l.tile} style={{ background: `color-mix(in srgb, ${color} 14%, transparent)`, color }}>
      <Icon name={icon} spin={spin} />
    </div>
  );
}
