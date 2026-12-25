import { useEffect, useRef, useState } from "react";
import { TextField, toast } from "@hatoba/ui";
import { useT } from "@/i18n";
import { cx } from "@/lib/cx";
import { errorMessage } from "./errors";
import s from "./SavedSecretField.module.css";

/** Stands for a saved secret, whatever its length. */
const SAVED_DOTS = "•".repeat(10);

/**
 * A password, key or other secret. A saved one shows as dots until the user asks to see it or changes it: what the
 * field shows is what a save keeps, so an emptied field saves none. The field holds a saved secret only while it shows
 * it: hiding it, changing it, a change to its item (`savedAt`), leaving the form and locking all drop it.
 */
export function SavedSecretField({
  id,
  value,
  hasSaved,
  savedAt,
  loadSaved,
  onChange,
  placeholder,
  invalid,
  autoFocus,
  ariaLabel,
}: {
  id?: string;
  /** What the user typed, or null while the field is untouched, which keeps the saved secret. */
  value: string | null;
  hasSaved: boolean;
  savedAt: number | undefined;
  loadSaved: () => Promise<string>;
  onChange: (value: string) => void;
  placeholder: string;
  invalid?: boolean;
  autoFocus?: boolean;
  ariaLabel?: string;
}) {
  const t = useT();
  const [revealed, setRevealed] = useState(false);
  const [saved, setSaved] = useState<string | null>(null);
  /** Decided when it is shown, so the field stays the same one while the user edits the lines. */
  const [multiline, setMultiline] = useState(false);
  /** Bumped by whatever makes a secret still being loaded unwanted. */
  const generation = useRef(0);
  const untouched = value === null;
  const keeping = hasSaved && untouched;
  const dots = keeping && saved === null;

  useEffect(() => () => void generation.current++, []);

  // Sync can bring another secret, or none, while the old one shows or loads, and the form can fill in or save one.
  useEffect(() => {
    generation.current++;
    setSaved(null);
    if (untouched) setRevealed(false);
  }, [savedAt, untouched]);

  const reveal = async (show: boolean) => {
    const mine = ++generation.current;
    setSaved(null);
    if (!show || !keeping) {
      setMultiline(!!value?.includes("\n"));
      return setRevealed(show);
    }
    try {
      const secret = await loadSaved();
      if (mine !== generation.current) return;
      setSaved(secret);
      setMultiline(secret.includes("\n"));
      setRevealed(true);
    } catch (e) {
      if (mine === generation.current) toast(errorMessage(t, e), "error");
    }
  };

  return (
    <TextField
      id={id}
      secret
      // Tells l from I, and 0 from O.
      mono={revealed}
      multiline={multiline}
      revealed={revealed}
      onRevealedChange={(show) => void reveal(show)}
      autoComplete="new-password"
      autoFocus={autoFocus}
      value={value ?? saved ?? ""}
      invalid={invalid}
      aria-label={ariaLabel}
      placeholder={dots ? SAVED_DOTS : placeholder}
      aria-description={keeping ? t("field.saved") : undefined}
      data-saved={keeping || undefined}
      fieldClassName={cx(dots && s.saved)}
      onChange={(e) => onChange(e.target.value)}
      onKeyDown={(e) => {
        // The dots are a placeholder, which these keys would leave as they are.
        if (dots && (e.key === "Backspace" || e.key === "Delete")) onChange("");
      }}
    />
  );
}
