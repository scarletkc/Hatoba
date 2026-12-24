import { useEffect, useRef, useState } from "react";
import { IconButton, isImeEvent } from "@hatoba/ui";
import { useApp } from "@/app/store";
import { useT } from "@/i18n";
import { cx } from "@/lib/cx";
import { shortcutLabel } from "@/lib/platform";
import type { LiveSession } from "@/session/session";
import s from "./FindBar.module.css";

export function FindBar({ session, onClose }: { session: LiveSession; onClose(): void }) {
  const t = useT();
  const platform = useApp((st) => st.info.platform);
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<{ index: number; count: number } | null>(null);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    inputRef.current?.focus();
    inputRef.current?.select();
    const sub = session.search.onDidChangeResults((e) => setResults({ index: e.resultIndex, count: e.resultCount }));
    return () => {
      sub.dispose();
      session.endFind();
    };
  }, [session]);

  const step = (direction: "next" | "prev", incremental = false) => {
    if (!session.find(query, direction, incremental) && !query) setResults(null);
  };

  const none = query !== "" && results?.count === 0;
  const label =
    !query || !results
      ? ""
      : none
        ? t("terminal.find.none")
        : t("terminal.find.count", { i: results.index + 1, n: results.count });

  return (
    <div className={s.bar} role="search">
      {/* eslint-disable-next-line no-restricted-syntax -- the bar around it is the field */}
      <input
        ref={inputRef}
        className={cx(s.input, none && s.inputNone)}
        value={query}
        placeholder={t("terminal.find.placeholder")}
        aria-label={t("terminal.find")}
        spellCheck={false}
        autoComplete="off"
        onChange={(e) => {
          const v = e.target.value;
          setQuery(v);
          if (!session.find(v, "next", true) && !v) setResults(null);
        }}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            if (isImeEvent(e)) return;
            e.preventDefault();
            step(e.shiftKey ? "prev" : "next");
          } else if (e.key === "Escape") {
            e.preventDefault();
            e.stopPropagation();
            onClose();
          }
        }}
      />
      <span className={cx(s.count, none && s.countNone)} aria-live="polite">
        {label}
      </span>
      <IconButton
        icon="caret-up"
        size={14}
        label={t("terminal.find.prev")}
        shortcut={shortcutLabel(platform, "Shift+Enter", "⇧↩")}
        className={s.button}
        onClick={() => step("prev")}
      />
      <IconButton
        icon="caret-down"
        size={14}
        label={t("terminal.find.next")}
        shortcut={shortcutLabel(platform, "Enter", "↩")}
        className={s.button}
        onClick={() => step("next")}
      />
      <IconButton
        icon="x"
        size={12}
        label={t("terminal.find.close")}
        shortcut="Esc"
        className={s.button}
        onClick={onClose}
      />
    </div>
  );
}
