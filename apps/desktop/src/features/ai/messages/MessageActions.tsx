import { memo, useEffect, useState } from "react";
import { IconButton, toast } from "@hatoba/ui";
import { formatDateTime, formatMessageTime, useT, useToday } from "@/i18n";
import { writeClipboard } from "@/lib/clipboard";
import s from "./Messages.module.css";

const COPIED_MS = 1500;

export const MessageTime = memo(function MessageTime({ at }: { at: number }) {
  const t = useT();
  const today = useToday();
  return (
    <time className={s.time} dateTime={new Date(at).toISOString()} title={formatDateTime(t.locale, at)}>
      {formatMessageTime(t.locale, at, today)}
    </time>
  );
});

export function CopyButton({ text }: { text: string }) {
  const t = useT();
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const timer = window.setTimeout(() => setCopied(false), COPIED_MS);
    return () => window.clearTimeout(timer);
  }, [copied]);
  return (
    <IconButton
      icon={copied ? "check" : "copy"}
      label={t(copied ? "btn.copied" : "btn.copy")}
      size={14}
      className={s.messageAction}
      onClick={() =>
        void writeClipboard(text).then(
          () => setCopied(true),
          () => toast(t("terminal.clipboardDenied"), "error"),
        )
      }
    />
  );
}

export function ForkButton({ onFork }: { onFork: () => void }) {
  const t = useT();
  return <IconButton icon="git-fork" label={t("ai.fork")} size={14} className={s.messageAction} onClick={onFork} />;
}
