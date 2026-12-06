import { useState } from "react";
import { DisclosureCaret, Icon, controlStyles } from "@hatoba/ui";
import { useT, type MessageKey } from "@/i18n";
import type { AiFileChange, AiToolCall } from "@/ipc/types";
import { cx } from "@/lib/cx";
import { ToolBlock, type CallView } from "../calls/ToolBlock";
import type { HostInfo } from "../calls/hostInfo";
import { callRevealKey, type LiveResponse } from "../turn";
import { Markdown } from "./Markdown";
import { CopyButton, ForkButton, MessageTime } from "./MessageActions";
import type { ReplyEnd } from "./replies";
import s from "./Messages.module.css";

export function LiveMessage({
  slotId,
  live,
  pending,
  host,
}: {
  slotId: string;
  live: LiveResponse | null;
  pending: MessageKey | null;
  host: HostInfo | null;
}) {
  return (
    <div className={cx(s.item, s.enter)}>
      <AssistantMessage
        slotId={slotId}
        text={live?.text ?? ""}
        reasoning={live?.reasoning || null}
        calls={live?.toolCalls ?? []}
        view={() => ({ kind: "streaming" })}
        host={host}
        streaming
        pending={pending}
      />
    </div>
  );
}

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

export function AssistantMessage({
  slotId,
  entryId,
  text,
  reasoning,
  calls,
  view,
  change,
  busy,
  host,
  streaming,
  noAnswerShown,
  flash,
  reply,
  onFork,
  pending,
}: {
  slotId: string;
  entryId?: string;
  text: string;
  reasoning: string | null;
  calls: AiToolCall[];
  view: (call: AiToolCall) => CallView;
  change?: (call: AiToolCall) => AiFileChange | undefined;
  busy?: boolean;
  host: HostInfo | null;
  streaming?: boolean;
  noAnswerShown?: boolean;
  flash?: string | null;
  reply?: ReplyEnd;
  onFork?: () => void;
  pending?: MessageKey | null;
}) {
  const thinking = !!streaming && !text && calls.length === 0;
  return (
    <div className={s.assistant}>
      {pending && <PendingLine label={pending} />}
      {reasoning && <Reasoning text={reasoning} active={thinking} />}
      {text && <Markdown text={text} streaming={streaming && calls.length === 0} />}
      {!text.trim() && calls.length === 0 && !streaming && !noAnswerShown && <EmptyReply />}
      {calls.map((call) => {
        const reveal = entryId ? callRevealKey(entryId, call.id) : undefined;
        return (
          <ToolBlock
            key={call.id}
            slotId={slotId}
            call={call}
            view={view(call)}
            change={change?.(call)}
            busy={!!busy}
            host={host}
            reveal={reveal}
            flash={!!reveal && flash === reveal}
          />
        );
      })}
      {reply && (
        <div className={s.replyFoot}>
          {reply.text && <CopyButton text={reply.text} />}
          {onFork && <ForkButton onFork={onFork} />}
          <MessageTime at={reply.at} />
        </div>
      )}
    </div>
  );
}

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
