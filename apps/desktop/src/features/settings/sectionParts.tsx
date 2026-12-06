import type { ReactNode } from "react";
import { Icon, ListRow, StatusLine } from "@hatoba/ui";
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
