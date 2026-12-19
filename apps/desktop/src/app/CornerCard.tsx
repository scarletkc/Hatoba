import type { ReactNode } from "react";
import { Icon, Tooltip, WordBreaks } from "@hatoba/ui";
import { useT } from "@/i18n";
import { cx } from "@/lib/cx";
import s from "./CornerCard.module.css";

/** A note that stays in the home page's lower right corner until the user closes it. */
export function CornerCard({
  icon,
  tone,
  title,
  body,
  actions,
  onClose,
}: {
  icon: string;
  tone: "orange" | "green";
  title: string;
  body?: string;
  actions: ReactNode;
  onClose: () => void;
}) {
  const t = useT();
  return (
    <section className={s.card} aria-label={title}>
      <div className={s.head}>
        <Icon name={icon} fill className={cx(s.icon, s[tone])} />
        <span className={s.title} role="status">
          <WordBreaks>{title}</WordBreaks>
        </span>
        <Tooltip label={t("btn.close")}>
          <button type="button" className={s.close} onClick={onClose}>
            <Icon name="x" />
          </button>
        </Tooltip>
      </div>
      {body && (
        <p className={s.body}>
          <WordBreaks>{body}</WordBreaks>
        </p>
      )}
      <div className={s.actions}>{actions}</div>
    </section>
  );
}
