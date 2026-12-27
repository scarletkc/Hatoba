import type { ReactNode } from "react";
import { Icon, IconButton, WordBreaks } from "@hatoba/ui";
import { useT } from "@/i18n";
import { cx } from "@/lib/cx";
import s from "./CornerCard.module.css";

/** A note that stays in the home page's lower right corner until the user closes it. */
export function CornerCard({
  icon,
  tone,
  title,
  body,
  link,
  actions,
  onClose,
}: {
  icon: string;
  tone: "orange" | "green" | "accent";
  title: string;
  body?: string;
  /** Leads to more than the body says. */
  link?: ReactNode;
  actions: ReactNode;
  onClose: () => void;
}) {
  const t = useT();
  return (
    <section className={s.card} aria-label={title}>
      <div className={s.head}>
        <Icon name={icon} fill className={cx(s.icon, s[tone])} />
        <span className={s.title}>
          <WordBreaks>{title}</WordBreaks>
        </span>
        <IconButton icon="x" size={14} small label={t("btn.close")} onClick={onClose} />
      </div>
      {body && (
        <p className={s.body}>
          <WordBreaks>{body}</WordBreaks>
        </p>
      )}
      {link && <div className={s.link}>{link}</div>}
      <div className={s.actions}>{actions}</div>
    </section>
  );
}
