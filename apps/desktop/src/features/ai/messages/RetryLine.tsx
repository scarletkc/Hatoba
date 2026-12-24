import { useEffect, useReducer, type ReactNode } from "react";
import { useT, type MessageKey, type Params } from "@/i18n";
import { cx } from "@/lib/cx";
import type { RetryWait } from "../turn";
import s from "./Messages.module.css";

/** Counts down to a failed request's next attempt. Without one, and once it is on its way, shows `children`. */
export function RetryLine({ retry, children }: { retry: RetryWait | null | undefined; children: ReactNode }) {
  const left = useSecondsLeft(retry?.until ?? 0);
  if (!retry) return children;
  const line = left === 0 ? children : <Countdown retry={retry} left={left} />;
  // Attempts run out and leave a banner with the error, but a wait for a connection may never end.
  if (retry.attempt !== null) return line;
  return (
    <div>
      {line}
      <div className={cx(s.bannerDetail, s.retryDetail, left === 0 && s.retryDetailPast, "selectable")}>
        {retry.message}
      </div>
    </div>
  );
}

function Countdown({ retry, left }: { retry: RetryWait; left: number }) {
  const t = useT();
  const total = String(Math.ceil(retry.wait_ms / 1000));
  const line = (seconds: string) =>
    [
      retryReason(t, retry),
      t("ai.retry.wait", { s: seconds }),
      retry.attempt && t("ai.retry.attempt", { n: retry.attempt, total: retry.attempts }),
    ]
      .filter(Boolean)
      .join(" · ");
  return (
    <div className={cx(s.pending, s.retry)} role="status">
      <span className={s.pendingDot} aria-hidden="true" />
      <span className={s.spoken}>{line(total)}</span>
      {/* A figure space is as wide as a digit. */}
      <span aria-hidden="true">{line(String(left).padStart(total.length, "\u2007"))}</span>
    </div>
  );
}

function retryReason(t: (key: MessageKey, params?: Params) => string, { cause, status, attempt }: RetryWait): string {
  if (cause === "network") return t(attempt ? "ai.retry.dropped" : "ai.retry.offline");
  const reason = cause === "rate_limit" ? "rateLimit" : status === 529 ? "overloaded" : "failed";
  return t("ai.outcome.withStatus", { text: t(`ai.retry.${reason}`), status: status ?? "" });
}

function useSecondsLeft(until: number): number {
  const [, tick] = useReducer((n: number) => n + 1, 0);
  const left = Math.max(0, until - Date.now());
  useEffect(() => {
    if (left === 0) return;
    const timer = window.setTimeout(tick, left % 1000 || 1000);
    return () => window.clearTimeout(timer);
  });
  return Math.ceil(left / 1000);
}
