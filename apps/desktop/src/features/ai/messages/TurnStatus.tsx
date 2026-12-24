import { memo, type ReactNode } from "react";
import { Button, Icon, StatusLine } from "@hatoba/ui";
import { useApp } from "@/app/store";
import { useT, type MessageKey } from "@/i18n";
import type { AiErrorCause } from "@/ipc/types";
import { compactable } from "@/lib/ai/compaction";
import { cx } from "@/lib/cx";
import { slotModel } from "../actions/context";
import { compactConversation, retryTurn } from "../actions/turns";
import { contextStartOf, isWorking, useAi } from "../store";
import type { RequestError, RetryWait, TurnOutcome, TurnState } from "../turn";
import { RetryLine } from "./RetryLine";
import s from "./Messages.module.css";

export const TurnStatus = memo(function TurnStatus({
  slotId,
  conversationId,
  turn,
  outcome,
  remoteRunning,
  compacting,
  compactRetry,
}: {
  slotId: string;
  conversationId: string | null;
  turn: TurnState | null;
  outcome: TurnOutcome | null;
  remoteRunning: boolean;
  compacting: boolean;
  compactRetry: RetryWait | null;
}) {
  const t = useT();

  if (remoteRunning) return <StatusLine tone="progress">{t("ai.status.remote")}</StatusLine>;
  // A running turn shows itself: its reply, what that reply waits for (`usePendingLine`), and its calls.
  if (turn) return null;
  if (compacting)
    return (
      <RetryLine retry={compactRetry}>
        <StatusLine tone="progress">{t("ai.status.compacting")}</StatusLine>
      </RetryLine>
    );
  if (!outcome) return null;
  const retry = conversationId ? (slot: string) => void retryTurn(slot) : undefined;
  switch (outcome.reason) {
    case "stopped":
      return <StatusLine icon="stop-circle">{t("ai.outcome.stopped")}</StatusLine>;
    case "length":
      return <Banner icon="scissors" tone="warn" text={t("ai.outcome.length")} />;
    case "refused":
      return <Banner icon="prohibit" tone="warn" text={t("ai.outcome.refused")} />;
    case "empty":
      return (
        <Banner
          icon="chat-circle-slash"
          tone="warn"
          text={t("ai.outcome.empty")}
          onRetry={retry && (() => retry(slotId))}
        />
      );
    case "error":
      return <ErrorBanner slotId={slotId} error={outcome} retry={retry} />;
  }
});

const CAUSE_TEXT: Partial<Record<AiErrorCause, MessageKey>> = {
  access: "ai.outcome.cause.access",
  unknown_model: "ai.outcome.cause.unknownModel",
  context_too_long: "ai.outcome.cause.contextTooLong",
  quota: "ai.outcome.cause.quota",
  rate_limit: "ai.outcome.cause.rateLimit",
  provider: "ai.outcome.cause.provider",
  network: "ai.outcome.cause.network",
};

/**
 * Says why the request failed and offers what helps against it, next to Retry. A side question asked during a
 * turn goes to the turn's model, not to the one chosen now, so another model or Compact would not help it yet.
 */
export function ErrorBanner({
  slotId,
  error: { status, message, cause, contextStart },
  retry,
}: {
  slotId: string;
  error: RequestError;
  retry?: (slotId: string) => void;
}) {
  const t = useT();
  const working = useAi((st) => isWorking(st.slots[slotId]));
  const startsNow = useAi((st) => contextStartOf(st.slots[slotId]));
  const canCompact = useAi(
    ({ slots: { [slotId]: slot } }) => !!slot && compactable(slot.entries, contextStartOf(slot)),
  );
  const onRetry = retry && (() => retry(slotId));
  if (cause === "context_too_long" && startsNow !== contextStart)
    return <Banner icon="chat-circle-slash" tone="warn" text={t("ai.outcome.unanswered")} onRetry={onRetry} />;
  const known = CAUSE_TEXT[cause];
  const text = !known
    ? status
      ? t("ai.outcome.errorStatus", { status })
      : t("ai.outcome.error")
    : status
      ? t("ai.outcome.withStatus", { text: t(known), status })
      : t(known);
  return (
    <Banner icon="warning-circle" tone="error" text={text} detail={message} onRetry={onRetry}>
      {cause === "access" && (
        <Button
          size="sm"
          icon="gear-six"
          onClick={() => openAiSettings(working ? undefined : slotModel(slotId)?.provider_id)}
        >
          {t("ai.noProvider.open")}
        </Button>
      )}
      {!working && (cause === "unknown_model" || cause === "rate_limit" || cause === "provider") && (
        <Button size="sm" icon="cube" onClick={() => useAi.setState({ modelMenu: slotId })}>
          {t("ai.outcome.chooseModel")}
        </Button>
      )}
      {!working && retry && canCompact && cause === "context_too_long" && (
        <Button size="sm" icon="arrows-in-line-vertical" onClick={() => void compactConversation(slotId, null, retry)}>
          {t("ai.outcome.compactRetry")}
        </Button>
      )}
    </Banner>
  );
}

function openAiSettings(provider: string | undefined) {
  useApp.getState().openSettings(true, "ai", provider ? { provider } : undefined);
}

export function Banner({
  icon,
  tone,
  text,
  detail,
  onRetry,
  children,
}: {
  icon: string;
  tone: "warn" | "error";
  text: string;
  detail?: string;
  onRetry?: () => void;
  /** The buttons before Retry. */
  children?: ReactNode;
}) {
  const t = useT();
  return (
    <div className={cx(s.banner, tone === "error" ? s.bannerError : s.bannerWarn)} role="status">
      <Icon name={icon} size={16} className={s.bannerIcon} />
      <div className={s.bannerMain}>
        <div>{text}</div>
        {detail && <div className={cx(s.bannerDetail, "selectable")}>{detail}</div>}
        {onRetry && (
          <div className={s.bannerActions}>
            {children}
            <Button size="sm" icon="arrows-clockwise" onClick={onRetry}>
              {t("btn.retry")}
            </Button>
          </div>
        )}
      </div>
    </div>
  );
}
