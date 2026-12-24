import { memo, useEffect, useId, useMemo, useState } from "react";
import { Chip, DisclosureCaret, HintText, Icon, IconButton, controlStyles } from "@hatoba/ui";
import { useT } from "@/i18n";
import type { AiEntryView, AiFileChange, AiToolCall, McpToolInfo } from "@/ipc/types";
import { cx } from "@/lib/cx";
import { answersText } from "../rules/autoText";
import { callSummary, exitStatusOf, MODE_ICON, prettyArgs, shownCall, toolKind, toolLabel } from "../tools";
import type { AutoAsk, CallState } from "../turn";
import { ApprovalCard } from "./ApprovalCard";
import { AutoVerdict } from "./AutoVerdict";
import { CallChange } from "./CallChange";
import type { HostInfo } from "./hostInfo";
import { RevertChange, useRevert } from "./RevertChange";
import { TOOL_ICON } from "./toolIcons";
import s from "../messages/Messages.module.css";

export type ToolEntry = Extract<AiEntryView, { role: "tool" }>;

export type CallView =
  | { kind: "result"; entry: ToolEntry }
  | { kind: CallState; mcp?: McpToolInfo | null; auto?: AutoAsk | null }
  | { kind: "queued" }
  | { kind: "streaming" }
  | { kind: "none" };

function StatusChip({ view, name }: { view: CallView; name: string }) {
  const t = useT();
  switch (view.kind) {
    case "result": {
      const { status, content } = view.entry;
      if (status === "ok") {
        const code = toolKind(name) === "run_command" ? exitStatusOf(content) : null;
        if (code !== null && code !== 0) return <Chip tone="error">{t("ai.call.exit", { code })}</Chip>;
        return (
          <Chip tone="success" icon="check">
            {code === 0 ? t("ai.call.exit", { code }) : t("ai.call.done")}
          </Chip>
        );
      }
      if (status === "error") return <Chip tone="error">{t("ai.call.error")}</Chip>;
      if (status === "rejected") return <Chip tone="warning">{t("ai.call.rejected")}</Chip>;
      return <Chip>{t("ai.call.cancelled")}</Chip>;
    }
    case "running":
      return <Chip busy>{t("ai.call.running")}</Chip>;
    case "judging":
      return (
        <Chip busy title={t("ai.call.judgingHint")}>
          {t("ai.call.judging")}
        </Chip>
      );
    case "approval":
      return <Chip tone="warning">{t("ai.call.approval")}</Chip>;
    case "queued":
    case "streaming":
      return <Chip>{t("ai.call.queued")}</Chip>;
    case "none":
      return <Chip>{t("ai.call.notRun")}</Chip>;
  }
}

export const ToolBlock = memo(function ToolBlock({
  slotId,
  call,
  view,
  change,
  busy,
  host,
  reveal,
  flash,
}: {
  slotId: string;
  call: AiToolCall;
  view: CallView;
  change?: AiFileChange;
  busy: boolean;
  host: HostInfo | null;
  reveal?: string;
  flash?: boolean;
}) {
  const t = useT();
  const [open, setOpen] = useState(false);
  // A `call_mcp_tool` call shows as the MCP tool it names.
  const { shown, kind, summary } = useMemo(() => {
    const shown = shownCall({ name: call.name, arguments: call.arguments });
    const kind = toolKind(shown.name);
    const summary = callSummary(shown.name, shown.arguments);
    return { shown, kind, summary };
  }, [call.name, call.arguments]);
  const label = useMemo(() => toolLabel(t, shown.name, shown.arguments), [t, shown.name, shown.arguments]);
  const pretty = useMemo(
    () => (open && kind !== "edit_file" && kind !== "write_file" ? prettyArgs(shown.arguments) || "{}" : ""),
    [open, kind, shown.arguments],
  );
  const revertible = change?.state === "written" || change?.state === "unfinished";
  const revert = useRevert(slotId, change);
  const statusId = useId();
  useEffect(() => {
    if (flash) setOpen(true);
  }, [flash]);

  if (view.kind === "approval")
    return <ApprovalCard slotId={slotId} call={call} host={host} mcp={view.mcp ?? null} auto={view.auto ?? null} />;
  const auto = view.kind === "result" ? view.entry.auto : null;

  return (
    <div className={cx(s.tool, flash && s.flash)} data-reveal={reveal}>
      <div className={s.toolHeadRow}>
        {/* eslint-disable-next-line no-restricted-syntax -- the block's own header: a click anywhere on it opens the block */}
        <button
          type="button"
          className={s.toolHead}
          aria-expanded={open}
          aria-describedby={statusId}
          onClick={() => setOpen((v) => !v)}
        >
          <Icon name={TOOL_ICON[kind]} size={14} className={s.toolIcon} />
          <span className={s.toolName}>{label}</span>
          <span className={s.toolSummary}>{summary}</span>
          {auto?.decision === "run" && (
            <Chip tone="accent" icon={MODE_ICON.auto} title={answersText(t, auto.answers) || t("ai.auto.ran")}>
              {t("ai.call.auto")}
            </Chip>
          )}
        </button>
        {revertible && (
          <IconButton
            icon="arrow-counter-clockwise"
            size={14}
            label={t("ai.revert.action")}
            hint={busy ? t("ai.revert.busy") : undefined}
            className={cx(s.toolHeadAction, revert.running && s.toolHeadActionOn)}
            disabled={busy || !!revert.running}
            onClick={() => {
              setOpen(true);
              void revert.run(false);
            }}
          />
        )}
        <span id={statusId} className={s.toolStatus}>
          {change?.state === "reverted" ? (
            <Chip icon="arrow-counter-clockwise">{t("ai.revert.reverted")}</Chip>
          ) : (
            <StatusChip view={view} name={call.name} />
          )}
        </span>
        <DisclosureCaret open={open} size={12} className={s.toolCaret} />
      </div>
      {open && (
        <div className={cx(s.toolBody, controlStyles.reveal)}>
          {auto && <AutoVerdict verdict={auto} />}
          {kind === "edit_file" || kind === "write_file" ? (
            <CallChange slotId={slotId} call={call} change={change} />
          ) : (
            <>
              <div className={s.label}>{t("ai.call.input")}</div>
              <pre className={cx(s.pre, "selectable")}>{pretty}</pre>
            </>
          )}
          {view.kind === "result" && (
            <>
              <div className={s.label}>{t("ai.call.output")}</div>
              <pre className={cx(s.pre, s.output, "selectable")}>{view.entry.content || t("ai.call.noOutput")}</pre>
            </>
          )}
          {revertible && <RevertChange slotId={slotId} change={change} busy={busy} revert={revert} />}
          {change?.state === "dropped" && (
            <div className={s.revert}>
              <HintText>{t("ai.revert.dropped")}</HintText>
            </div>
          )}
        </div>
      )}
    </div>
  );
});
