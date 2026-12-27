import { useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore, type RefObject } from "react";
import { createPortal } from "react-dom";
import { IconButton, isImeEvent, overlayStyles, useExitAnimation, useOverlaysLocked, windowSurface } from "@hatoba/ui";
import { useVaultData } from "@/app/data";
import { useApp } from "@/app/store";
import { used } from "@/app/telemetry";
import { useT } from "@/i18n";
import type { SnippetView } from "@/ipc/types";
import { cx } from "@/lib/cx";
import { shortcutLabel } from "@/lib/platform";
import type { LiveSession } from "@/session/session";
import { onHistoryChange } from "@/session/history";
import { listMatches, oneLine, snippetMatches } from "@/session/suggest";
import { terminalFontFamily, useTermSettings, useTerminalChrome } from "@/session/theme";
import s from "./Suggestions.module.css";

/** East Asian wide and fullwidth characters, and emoji, which take two cells. */
const WIDE = /[ᄀ-ᅟ⺀-〾ぁ-㏿㐀-䶿一-鿿ꀀ-꓏가-힣豈-﫿︰-﹏＀-｠￠-￦\u{1F300}-\u{1FAFF}\u{20000}-\u{3FFFD}]/u;

/**
 * Each character takes its own cells, so the text lines up with the terminal's grid, and what does not
 * fit on the cursor's row is cut.
 */
export function SuggestionGhost({ session, area }: { session: LiveSession; area: RefObject<HTMLDivElement | null> }) {
  const suggestion = useSyncExternalStore(session.subscribeSuggestion, () => session.suggestion);
  const fontFamily = useTermSettings((st) => st.settings.font_family);
  const fontSize = useTermSettings((st) => st.settings.font_size);
  const chrome = useTerminalChrome();
  if (!suggestion || !area.current) return null;
  const box = session.cellBox(suggestion.x, suggestion.y);
  if (!box) return null;
  const origin = area.current.getBoundingClientRect();
  const room = Math.round((box.screenRight - box.left) / box.width);
  const cells: { ch: string; wide: boolean }[] = [];
  let used = 0;
  for (const ch of suggestion.rest) {
    const wide = WIDE.test(ch);
    if (used + (wide ? 2 : 1) > room) break;
    cells.push({ ch, wide });
    used += wide ? 2 : 1;
  }
  return (
    <div
      className={s.ghost}
      aria-hidden
      style={{
        left: box.left - origin.left,
        top: box.top - origin.top,
        height: box.height,
        fontFamily: terminalFontFamily(fontFamily),
        fontSize,
        color: chrome.foreground,
      }}
    >
      {cells.map((c, i) => (
        <span key={i} style={{ width: (c.wide ? 2 : 1) * box.width }}>
          {c.ch}
        </span>
      ))}
    </div>
  );
}

const MAX_ROWS = 200;
const WIDTH = 480;
const MAX_HEIGHT = 300;
const BUTTON_MAX_HEIGHT = 420;

/** The saved snippets, then the commands run here. A command that is a snippet's shows once, as the snippet. */
export function SuggestionList({
  session,
  button,
  onSave,
  onClose,
}: {
  session: LiveSession;
  /** The button it opens below; without one it opens at the cursor. */
  button: HTMLElement | null;
  onSave: (command: string) => void;
  onClose: () => void;
}) {
  const t = useT();
  const locked = useOverlaysLocked();
  const platform = useApp((st) => st.info.platform);
  const [context] = useState(() => session.listContext());
  const [filter, setFilter] = useState(context.typed);
  const history = useSyncExternalStore(onHistoryChange, session.commandHistory);
  const [moved, setMoved] = useState<number | null>(null);
  const allSnippets = useVaultData((st) => st.snippets);
  const snippets = useMemo(() => snippetMatches(filter, allSnippets).slice(0, MAX_ROWS), [filter, allSnippets]);
  const commands = useMemo(() => {
    const saved = new Set(allSnippets.map((x) => x.command));
    return listMatches(filter, history)
      .filter((c) => !saved.has(c))
      .slice(0, MAX_ROWS);
  }, [filter, history, allSnippets]);
  const count = snippets.length + commands.length;
  // Until the user moves: the first row that what they typed begins, rather than a snippet found by its tag.
  const begins = (text: string) => text.toLocaleLowerCase().startsWith(filter.toLocaleLowerCase());
  const best = [...snippets.map((x) => begins(x.name) || begins(x.command)), ...commands.map(begins)].indexOf(true);
  const active = moved ?? Math.max(0, best);
  const commandAt = (i: number): string | undefined => snippets[i]?.command ?? commands[i - snippets.length];
  const ref = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLInputElement>(null);
  useExitAnimation(ref, !locked);

  const [pos, setPos] = useState<{ left: number; top?: number; bottom?: number; maxHeight: number } | null>(null);
  useLayoutEffect(() => {
    const b = windowSurface();
    if (button) {
      const at = button.getBoundingClientRect();
      // Over the terminal rather than the sidebar, where the window has the room.
      const bar = button.parentElement!.getBoundingClientRect();
      const left = Math.max(b.left + 8, Math.min(Math.max(at.right - WIDTH, bar.left + 8), b.right - WIDTH - 8));
      const top = at.bottom + 4;
      setPos({ left, top, maxHeight: Math.min(BUTTON_MAX_HEIGHT, b.bottom - top - 12) });
      return;
    }
    const cursor = context.cursor;
    if (!cursor) return;
    const below = b.bottom - (cursor.top + cursor.height) - 12;
    const above = cursor.top - b.top - 12;
    const left = Math.max(b.left + 8, Math.min(cursor.left, b.right - WIDTH - 8));
    setPos(
      below >= Math.min(MAX_HEIGHT, 160) || below >= above
        ? { left, top: cursor.top + cursor.height + 4, maxHeight: Math.min(MAX_HEIGHT, below) }
        : { left, bottom: window.innerHeight - cursor.top + 4, maxHeight: Math.min(MAX_HEIGHT, above) },
    );
  }, [context.cursor, button]);

  useEffect(() => {
    input.current?.focus();
  }, [pos]);

  // Also once the list is placed, as no row exists before, and for a new search that selects the same index.
  useEffect(() => {
    ref.current?.querySelector(`[data-index="${active}"]`)?.scrollIntoView({ block: "nearest" });
  }, [active, pos, filter]);

  const close = () => {
    onClose();
    session.focus();
  };
  const pick = (command: string | undefined) => {
    if (command === undefined) return;
    onClose();
    if (snippets.some((x) => x.command === command)) used("snippets");
    void session.acceptListed(command);
  };

  const save = (command: string | undefined) => {
    if (command === undefined) return;
    onClose();
    onSave(command);
  };

  if (locked || !pos) return null;
  const listId = `suggest-${session.tabId}`;
  const rowProps = (i: number) => ({
    id: `${listId}-${i}`,
    "data-index": i,
    role: "option",
    "aria-selected": i === active,
    className: cx(s.row, i === active && overlayStyles.completionActive),
    onMouseMove: () => setMoved(i),
  });

  return createPortal(
    <div
      ref={ref}
      className={cx(s.list, overlayStyles.popIn)}
      style={{ ...pos, width: WIDTH }}
      onMouseDown={(e) => {
        // The filter keeps the focus when a row, the padding or the scroll bar is clicked.
        if (e.target !== input.current) e.preventDefault();
      }}
    >
      {/* eslint-disable-next-line no-restricted-syntax -- the list's first row, which keeps the focus while the list is open */}
      <input
        ref={input}
        className={s.filter}
        value={filter}
        spellCheck={false}
        autoComplete="off"
        placeholder={t("terminal.suggest.filter")}
        role="combobox"
        aria-label={t("terminal.suggest.list")}
        aria-expanded
        aria-controls={listId}
        aria-autocomplete="list"
        aria-activedescendant={count > 0 ? `${listId}-${active}` : undefined}
        onChange={(e) => {
          setFilter(e.target.value);
          setMoved(null);
        }}
        onBlur={(e) => {
          // A click on another field keeps the focus there; a click on nothing that takes it returns it to the terminal.
          onClose();
          if (!e.relatedTarget) session.focus();
        }}
        onKeyDown={(e) => {
          if (isImeEvent(e)) return;
          if (e.key === "ArrowDown" || e.key === "ArrowUp") {
            e.preventDefault();
            const step = e.key === "ArrowDown" ? 1 : -1;
            if (count > 0) setMoved((active + step + count) % count);
          } else if (e.key === "Enter" || (e.key === "Tab" && !e.shiftKey)) {
            e.preventDefault();
            pick(commandAt(active));
          } else if (e.key === "Escape") {
            e.preventDefault();
            close();
          } else if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "s") {
            e.preventDefault();
            save(commands[active - snippets.length]);
          } else if (e.key === "Delete" && e.shiftKey) {
            e.preventDefault();
            // Snippets are deleted on their page.
            const command = commands[active - snippets.length];
            if (command === undefined) return;
            session.removeListed(command);
            setMoved(Math.max(0, Math.min(active, count - 2)));
          }
        }}
      />
      <div id={listId} role="listbox" aria-label={t("terminal.suggest.list")} className={s.rows}>
        {count === 0 && <div className={s.empty}>{t("terminal.suggest.empty")}</div>}
        {snippets.length > 0 && (
          <div role="group" aria-label={t("snippets.title")}>
            <div className={s.section} aria-hidden>
              {t("snippets.title")}
            </div>
            {snippets.map((x, i) => (
              <div key={x.id} {...rowProps(i)} title={x.command} onClick={() => pick(x.command)}>
                <SnippetText snippet={x} />
              </div>
            ))}
          </div>
        )}
        {commands.length > 0 && (
          <div role="group" aria-label={t("terminal.suggest.history")}>
            {snippets.length > 0 && (
              <div className={s.section} aria-hidden>
                {t("terminal.suggest.history")}
              </div>
            )}
            {commands.map((command, at) => {
              const i = snippets.length + at;
              return (
                <div key={command} {...rowProps(i)} onClick={() => pick(command)}>
                  <span className={s.command}>{command}</span>
                  {i === active && (
                    <IconButton
                      icon="floppy-disk"
                      size={14}
                      label={t("terminal.suggest.save")}
                      shortcut={shortcutLabel(platform, "Ctrl+S", "⌘S")}
                      className={s.save}
                      tabIndex={-1}
                      onClick={(e) => {
                        e.stopPropagation();
                        save(command);
                      }}
                    />
                  )}
                </div>
              );
            })}
          </div>
        )}
      </div>
    </div>,
    document.body,
  );
}

function SnippetText({ snippet: { name, command } }: { snippet: SnippetView }) {
  return (
    <>
      <span className={s.name}>{name}</span>
      {name !== command && <span className={cx(s.command, s.dim)}>{oneLine(command)}</span>}
    </>
  );
}
