import { memo, useEffect, useMemo, useState } from "react";
import { Card, DisclosureCaret, Icon, controlStyles } from "@hatoba/ui";
import { useT } from "@/i18n";
import { splitPermissionNote, summaryNotes } from "@/lib/ai/attachments";
import { cx } from "@/lib/cx";
import { AddedContextButton } from "./AddedContext";
import { Markdown } from "./Markdown";
import s from "./Messages.module.css";

/** `stored` is the summary with the notes it starts with. */
export const SummaryBlock = memo(function SummaryBlock({ stored, flash }: { stored: string; flash?: boolean }) {
  const t = useT();
  const text = useMemo(() => splitPermissionNote(stored).summary, [stored]);
  const added = useMemo(() => summaryNotes(stored), [stored]);
  const [open, setOpen] = useState(false);
  useEffect(() => {
    if (flash) setOpen(true);
  }, [flash]);
  return (
    <Card className={cx(s.summary, flash && s.flash)}>
      <div className={s.summaryRow}>
        <button type="button" className={s.summaryHead} aria-expanded={open} onClick={() => setOpen((v) => !v)}>
          <Icon name="arrows-in-line-vertical" size={14} />
          <span>{t("ai.summary")}</span>
          <DisclosureCaret open={open} size={12} />
        </button>
        {added && <AddedContextButton notes={added} />}
      </div>
      {open && (
        <div className={cx(s.summaryBody, controlStyles.reveal)}>
          <Markdown text={text} />
        </div>
      )}
    </Card>
  );
});
