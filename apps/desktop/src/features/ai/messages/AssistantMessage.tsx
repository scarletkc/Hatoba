import { memo, useMemo, useState } from "react";
import { DisclosureCaret, Icon, controlStyles } from "@hatoba/ui";
import { useT, type MessageKey } from "@/i18n";
import type { AiFileChange, AiToolCall } from "@/ipc/types";
import { cx } from "@/lib/cx";
import { ToolBlock, type CallView } from "../calls/ToolBlock";
import type { HostInfo } from "../calls/hostInfo";
import { callRevealKey, type LiveResponse, type RetryWait } from "../turn";
import { Markdown } from "./Markdown";
import { CopyButton, ForkButton, MessageTime } from "./MessageActions";
import { RetryLine } from "./RetryLine";
import s from "./Messages.module.css";

const EMPTY_CALLS: readonly AiToolCall[] = [];
const STREAMING_VIEW: CallView = { kind: "streaming" };

export const LiveMessage = memo(function LiveMessage({
  slotId,
  live,
  pending,
  retry,
  host,
}: {
  slotId: string;
  live: LiveResponse | null;
  pending: MessageKey | null;
  retry: RetryWait | null;
  host: HostInfo | null;
}) {
  const calls = live?.toolCalls ?? EMPTY_CALLS;
  const views = useMemo(() => calls.map(() => STREAMING_VIEW), [calls]);
  return (
    <div className={cx(s.item, s.enter)}>
      <AssistantMessage
        slotId={slotId}
        text={live?.text ?? ""}
        reasoning={live?.reasoning || null}
        calls={calls}
        views={views}
        host={host}
        streaming
        pending={pending}
        retry={retry}
      />
    </div>
  );
});

export function PendingLine({ label }: { label: MessageKey }) {
  const t = useT();
  return (
    <div className={s.pending} role="status">
      {label === "ai.reasoning.active" ? (
        <Icon name="brain" size={14} />
      ) : (
        <span className={s.pendingDot} aria-hidden="true" />
      )}
      <span className={s.shimmer}>{t(label)}</span>
    </div>
  );
}

interface AssistantMessageProps {
  slotId: string;
  entryId?: string;
  text: string;
  reasoning: string | null;
  calls: readonly AiToolCall[];
  views: readonly CallView[];
  changes?: readonly (AiFileChange | undefined)[];
  busy?: boolean;
  host: HostInfo | null;
  streaming?: boolean;
  noAnswerShown?: boolean;
  flash?: string | null;
  replyText?: string;
  replyAt?: number;
  onFork?: (entryId: string) => void;
  pending?: MessageKey | null;
  retry?: RetryWait | null;
}

function sameList<T>(a: readonly T[] | undefined, b: readonly T[] | undefined): boolean {
  if (a === b) return true;
  if (!a || !b || a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) if (!Object.is(a[i], b[i])) return false;
  return true;
}

function sameAssistantProps(prev: AssistantMessageProps, next: AssistantMessageProps): boolean {
  return (
    prev.slotId === next.slotId &&
    prev.entryId === next.entryId &&
    prev.text === next.text &&
    prev.reasoning === next.reasoning &&
    prev.calls === next.calls &&
    sameList(prev.views, next.views) &&
    sameList(prev.changes, next.changes) &&
    prev.busy === next.busy &&
    prev.host === next.host &&
    prev.streaming === next.streaming &&
    prev.noAnswerShown === next.noAnswerShown &&
    prev.flash === next.flash &&
    prev.replyText === next.replyText &&
    prev.replyAt === next.replyAt &&
    prev.onFork === next.onFork &&
    prev.pending === next.pending &&
    prev.retry === next.retry
  );
}

export const AssistantMessage = memo(function AssistantMessage({
  slotId,
  entryId,
  text,
  reasoning,
  calls,
  views,
  changes,
  busy,
  host,
  streaming,
  noAnswerShown,
  flash,
  replyText,
  replyAt,
  onFork,
  pending,
  retry,
}: AssistantMessageProps) {
  const thinking = !!streaming && !text && calls.length === 0;
  return (
    <div className={s.assistant}>
      {pending && (
        <RetryLine retry={retry}>
          <PendingLine label={pending} />
        </RetryLine>
      )}
      {reasoning && <Reasoning text={reasoning} active={thinking} />}
      {text && <Markdown text={text} streaming={streaming && calls.length === 0} />}
      {!text.trim() && calls.length === 0 && !streaming && !noAnswerShown && <EmptyReply />}
      {calls.map((call, i) => {
        const reveal = entryId ? callRevealKey(entryId, call.id) : undefined;
        return (
          <ToolBlock
            key={call.id}
            slotId={slotId}
            call={call}
            view={views[i]}
            change={changes?.[i]}
            busy={!!busy}
            host={host}
            reveal={reveal}
            flash={!!reveal && flash === reveal}
          />
        );
      })}
      {replyAt !== undefined && (
        <div className={s.replyFoot}>
          {replyText && <CopyButton text={replyText} />}
          {onFork && entryId && <ForkButton onFork={() => onFork(entryId)} />}
          <MessageTime at={replyAt} />
        </div>
      )}
    </div>
  );
}, sameAssistantProps);

export function EmptyReply() {
  const t = useT();
  return <div className={s.muted}>{t("ai.emptyReply")}</div>;
}

function Reasoning({ text, active }: { text: string; active: boolean }) {
  const t = useT();
  const [open, setOpen] = useState(false);
  return (
    <div className={s.reasoning}>
      <button type="button" className={s.reasoningHead} aria-expanded={open} onClick={() => setOpen((v) => !v)}>
        <Icon name="brain" size={14} />
        <span className={active ? s.shimmer : undefined}>{t(active ? "ai.reasoning.active" : "ai.reasoning")}</span>
        <DisclosureCaret open={open} size={12} />
      </button>
      {open && <div className={cx(s.reasoningBody, controlStyles.reveal, "selectable")}>{text}</div>}
    </div>
  );
}
