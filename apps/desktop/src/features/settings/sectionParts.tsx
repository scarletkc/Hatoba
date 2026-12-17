import type { ReactNode } from "react";
import { Button, Icon, ListRow, StatusLine } from "@hatoba/ui";
import { useT } from "@/i18n";
import { aiErrorMessage } from "./aiShared";
import s from "./AiPane.module.css";

export function StatusRow({
  tone,
  action,
  children,
}: {
  tone: "progress" | "error";
  action?: ReactNode;
  children: ReactNode;
}) {
  return (
    // A progress line is a status region itself.
    <ListRow role={tone === "error" ? "status" : undefined} trailing={action}>
      <StatusLine tone={tone}>{children}</StatusLine>
    </ListRow>
  );
}

/** In place of a list that hasn't loaded: progress, or `failed` and why with a way to retry. */
export function LoadStatus({ failed, error, onRetry }: { failed: string; error: unknown; onRetry: () => void }) {
  const t = useT();
  if (!error) return <StatusRow tone="progress">{t("aiSettings.loading")}</StatusRow>;
  return (
    <StatusRow
      tone="error"
      action={
        <Button size="sm" onClick={onRetry}>
          {t("btn.retry")}
        </Button>
      }
    >
      {failed} {aiErrorMessage(t, error)}
    </StatusRow>
  );
}

export function EmptyBlock({
  icon,
  title,
  body,
  children,
}: {
  icon: string;
  title: string;
  body: string;
  children?: ReactNode;
}) {
  return (
    <div className={s.empty}>
      <div className={s.emptyIcon}>
        <Icon name={icon} />
      </div>
      <div className={s.emptyTitle}>{title}</div>
      <div className={s.emptyBody}>{body}</div>
      {children && <div className={s.emptyActions}>{children}</div>}
    </div>
  );
}
