import { memo, useEffect, useState } from "react";
import { Card, DisclosureButton, controlStyles } from "@hatoba/ui";
import { useT } from "@/i18n";
import { cx } from "@/lib/cx";
import { Markdown } from "./Markdown";
import s from "./Messages.module.css";

export const SummaryBlock = memo(function SummaryBlock({ text, flash }: { text: string; flash?: boolean }) {
  const t = useT();
  const [open, setOpen] = useState(false);
  useEffect(() => {
    if (flash) setOpen(true);
  }, [flash]);
  return (
    <Card className={cx(s.summary, flash && s.flash)}>
      <DisclosureButton open={open} icon="arrows-in-line-vertical" onClick={() => setOpen((v) => !v)}>
        {t("ai.summary")}
      </DisclosureButton>
      {open && (
        <div className={cx(s.summaryBody, controlStyles.reveal)}>
          <Markdown text={text} />
        </div>
      )}
    </Card>
  );
});
