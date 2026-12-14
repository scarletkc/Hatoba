import {
  Fragment,
  memo,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { useShallow } from "zustand/react/shallow";
import { StatusLine } from "@hatoba/ui";
import { useT, type MessageKey } from "@/i18n";
import type { AiEntryView, AiFileChange, AiToolCall } from "@/ipc/types";
import { cx } from "@/lib/cx";
import { forkConversation } from "../actions/conversations";
import { editAndResend } from "../actions/turns";
import { splitPermissionNote } from "@/lib/ai/attachments";
import type { CallView, ToolEntry } from "../calls/ToolBlock";
import type { HostInfo } from "../calls/hostInfo";
import { forkPoints } from "@/lib/ai/fork";
import { useMcp } from "../mcp";
import { patchSlot, useAi, type Slot } from "../store";
import { editedFiles, LOCAL_ENTRY, revealKey, type CallInfo, type TurnState } from "../turn";
import { AssistantMessage, LiveMessage } from "./AssistantMessage";
import { useFollowBottom } from "./followBottom";
import { replies as findReplies } from "./replies";
import { SideBubble } from "./SideBubble";
import { SummaryBlock } from "./SummaryBlock";
import { TurnStatus } from "./TurnStatus";
import { UserMessage } from "./UserMessage";
import s from "./Messages.module.css";

const FLASH_MS = 2400;
const EMPTY_ENTRIES: AiEntryView[] = [];
const EMPTY_CHANGES: AiFileChange[] = [];
const EMPTY_STRINGS: string[] = [];
const EMPTY_VIEWS: readonly CallView[] = [];
const EMPTY_CALL_CHANGES: readonly (AiFileChange | undefined)[] = [];
const QUEUED_VIEW: CallView = { kind: "queued" };
const NONE_VIEW: CallView = { kind: "none" };
const resultViews = new WeakMap<ToolEntry, CallView>();
const handledViews = new WeakMap<CallInfo, CallView>();

function resultView(entry: ToolEntry): CallView {
  let view = resultViews.get(entry);
  if (!view) {
    view = { kind: "result", entry };
    resultViews.set(entry, view);
  }
  return view;
}

function handledView(info: CallInfo): CallView {
  let view = handledViews.get(info);
  if (!view) {
    view = { kind: info.state, mcp: info.mcp, auto: info.auto };
    handledViews.set(info, view);
  }
  return view;
}

export const MessageList = memo(function MessageList({
  slotId,
  slot: slotProp,
  host,
  empty,
}: {
  slotId: string;
  slot?: Slot;
  host: HostInfo | null;
  empty: ReactNode;
}) {
  const t = useT();
  const ref = useRef<HTMLDivElement>(null);
  const subscribed = useAi(
    useShallow((st) => {
      if (slotProp) return null;
      const slot = st.slots[slotId];
      return {
        conversationId: slot?.conversationId ?? null,
        contextStart: slot?.conversation?.context_start ?? null,
        entries: slot?.entries ?? EMPTY_ENTRIES,
        fileChanges: slot?.fileChanges ?? EMPTY_CHANGES,
        reverting: slot?.reverting ?? false,
        loading: slot?.loading ?? false,
        compacting: slot?.compacting ?? false,
        turn: slot?.turn ?? null,
        outcome: slot?.outcome ?? null,
        remoteRunning: slot?.remoteRunning ?? false,
        effortIgnored: slot?.effortIgnored ?? false,
        mcpOff: slot?.mcpOff ?? EMPTY_STRINGS,
        reveal: slot?.reveal ?? null,
        side: slot?.side ?? null,
      };
    }),
  );
  const conversationId = slotProp ? slotProp.conversationId : subscribed!.conversationId;
  const contextStart = slotProp ? (slotProp.conversation?.context_start ?? null) : subscribed!.contextStart;
  const entries = slotProp ? slotProp.entries : subscribed!.entries;
  const fileChanges = slotProp ? slotProp.fileChanges : subscribed!.fileChanges;
  const reverting = slotProp ? slotProp.reverting : subscribed!.reverting;
  const loading = slotProp ? slotProp.loading : subscribed!.loading;
  const compacting = slotProp ? slotProp.compacting : subscribed!.compacting;
  const turn = slotProp ? slotProp.turn : subscribed!.turn;
  const outcome = slotProp ? slotProp.outcome : subscribed!.outcome;
  const remoteRunning = slotProp ? slotProp.remoteRunning : subscribed!.remoteRunning;
  const effortIgnored = slotProp ? slotProp.effortIgnored : subscribed!.effortIgnored;
  const mcpOff = slotProp ? slotProp.mcpOff : subscribed!.mcpOff;
  const reveal = slotProp ? slotProp.reveal : subscribed!.reveal;
  const side = slotProp ? slotProp.side : subscribed!.side;

  // The reply at the end may still grow while a turn runs: it shows its time and Copy once it is finished,
  // and until then the list follows what grows in it on its own.
  const running = !!turn || remoteRunning;
  const pending = usePendingLine(turn, remoteRunning, mcpOff);
  const bottom = useFollowBottom(ref, running, [
    entries,
    turn,
    outcome,
    remoteRunning,
    compacting,
    loading,
    effortIgnored,
    side,
    pending,
  ]);

  const results = useMemo(() => {
    const map = new Map<string, ToolEntry>();
    for (const e of entries) if (e.role === "tool") map.set(e.tool_call_id, e);
    return map;
  }, [entries]);

  const contextAt = useMemo(
    () => (contextStart ? entries.findIndex((e) => e.entry_id === contextStart) : -1),
    [entries, contextStart],
  );
  const lastAssistant = useMemo(() => {
    for (let i = entries.length - 1; i >= 0; i--) if (entries[i].role === "assistant") return entries[i].entry_id;
    return null;
  }, [entries]);
  const replies = useMemo(() => findReplies(entries), [entries]);
  const firstUser = useMemo(() => entries.find((e) => e.role === "user")?.entry_id, [entries]);
  const changes = useMemo(
    () => new Map(fileChanges.map((c) => [`${c.response_id}:${c.tool_call_id}`, c])),
    [fileChanges],
  );

  // The user's own message brings the list back to the bottom, to follow the reply.
  const sending = entries[entries.length - 1]?.entry_id === LOCAL_ENTRY;
  useLayoutEffect(() => {
    if (sending) bottom.stick();
  }, [sending, bottom]);

  const [flash, setFlash] = useState<string | null>(null);
  useLayoutEffect(() => {
    const list = ref.current;
    if (!reveal || !list) return;
    const entry = entries.find((e) => e.entry_id === reveal);
    if (!entry) {
      if (!loading && entries.length > 0) patchSlot(slotId, { reveal: null });
      return;
    }
    const key = revealKey(entries, entry);
    const el = key && list.querySelector(`[data-reveal="${CSS.escape(key)}"]`);
    patchSlot(slotId, { reveal: null });
    if (!key || !el) return;
    bottom.release();
    el.scrollIntoView({ block: "center" });
    setFlash(key);
  }, [reveal, entries, loading, slotId, bottom]);
  useEffect(() => {
    if (!flash) return;
    const timer = window.setTimeout(() => setFlash(null), FLASH_MS);
    return () => window.clearTimeout(timer);
  }, [flash]);

  const callView = (call: AiToolCall, newest: boolean): CallView => {
    const result = results.get(call.id);
    if (result) return resultView(result);
    const handled = turn?.calls.find((c) => c.id === call.id);
    if (handled) return handledView(handled);
    return newest && turn ? QUEUED_VIEW : NONE_VIEW;
  };

  // Edit and fork only while nothing runs, unless a file change is being reverted or a fork of it is being
  // made.
  const canEdit = !!conversationId && !turn && !remoteRunning && !compacting && !loading;
  const forkable = useMemo(() => forkPoints(entries), [entries]);
  const forking = useAi((st) => !!conversationId && st.forking.includes(conversationId));
  const canFork = canEdit && !reverting && !forking && !!conversationId;

  const latestRef = useRef({ entries, fileChanges });
  latestRef.current = { entries, fileChanges };
  const handleResend = useCallback((entryId: string, text: string) => editAndResend(slotId, entryId, text), [slotId]);
  const handleFork = useCallback(
    (entryId: string) => {
      if (conversationId) void forkConversation(slotId, conversationId, entryId);
    },
    [slotId, conversationId],
  );
  const untrackedFor = useCallback(
    (entryId: string) => editedFiles(latestRef.current.entries, latestRef.current.fileChanges, entryId).untracked,
    [],
  );

  const isEmpty = entries.length === 0 && !turn && !remoteRunning && !outcome;
  // A revert waits until the conversation is idle, so the next message tells the model before it acts again.
  const busy = running || compacting || loading || reverting;

  return (
    <div
      ref={ref}
      className={s.list}
      data-text-scale
      onScroll={bottom.onScroll}
      onWheel={bottom.onWheel}
      onKeyDown={bottom.onKeyDown}
    >
      {isEmpty && !loading && empty}
      {loading && entries.length === 0 && <StatusLine tone="progress">{t("ai.loading")}</StatusLine>}
      {entries.map((entry, i) => {
        const outside = contextAt > 0 && i < contextAt;
        const divider =
          i === contextAt && contextAt > 0 ? <div className={s.contextDivider}>{t("ai.outsideContext")}</div> : null;
        const key = `entry:${entry.entry_id}`;
        const flashed = flash === key;
        let body: ReactNode = null;
        switch (entry.role) {
          case "user": {
            const pending = entry.entry_id.startsWith("~");
            body = (
              <UserMessage
                entryId={entry.entry_id}
                text={entry.text}
                at={entry.created_at}
                pending={pending}
                first={entry.entry_id === firstUser}
                onResend={canEdit && !pending ? handleResend : undefined}
                onFork={canFork && forkable.has(entry.entry_id) ? handleFork : undefined}
                untracked={untrackedFor}
              />
            );
            break;
          }
          case "assistant": {
            const isLast = entry.entry_id === lastAssistant;
            const reply = running && entry.entry_id === replies.open ? undefined : replies.ends.get(entry.entry_id);
            const views =
              entry.tool_calls.length === 0 ? EMPTY_VIEWS : entry.tool_calls.map((call) => callView(call, isLast));
            const callChanges =
              entry.tool_calls.length === 0
                ? EMPTY_CALL_CHANGES
                : entry.tool_calls.map((call) => changes.get(`${entry.entry_id}:${call.id}`));
            const entryFlash = flash && flash.startsWith(`call:${entry.entry_id}:`) ? flash : null;
            body = (
              <AssistantMessage
                slotId={slotId}
                entryId={entry.entry_id}
                text={entry.text}
                reasoning={entry.reasoning}
                calls={entry.tool_calls}
                views={views}
                changes={callChanges}
                busy={busy}
                host={host}
                noAnswerShown={outcome?.reason === "empty" && isLast}
                flash={entryFlash}
                replyText={reply?.text}
                replyAt={reply?.at}
                onFork={reply && canFork && forkable.has(entry.entry_id) ? handleFork : undefined}
              />
            );
            break;
          }
          case "summary":
            body = <SummaryBlock text={splitPermissionNote(entry.text).summary} flash={flashed} />;
            break;
          case "tool":
            return null;
        }
        return (
          <Fragment key={entry.entry_id}>
            {divider}
            <div
              // A message just sent comes up into place; the stored copy that replaces it does not.
              className={cx(
                s.item,
                outside && s.outside,
                flashed && entry.role !== "summary" && s.flash,
                entry.entry_id.startsWith("~") && s.enter,
              )}
              data-reveal={key}
            >
              {body}
            </div>
          </Fragment>
        );
      })}
      {turn && (turn.live || pending) && <LiveMessage slotId={slotId} live={turn.live} pending={pending} host={host} />}
      <TurnStatus
        slotId={slotId}
        conversationId={conversationId}
        turn={turn}
        outcome={outcome}
        remoteRunning={remoteRunning}
        compacting={compacting}
      />
      {effortIgnored && (
        <div role="status">
          <StatusLine icon="info">{t("ai.effortIgnored")}</StatusLine>
        </div>
      )}
      {side && <SideBubble slotId={slotId} q={side} />}
    </div>
  );
});

function usePendingLine(turn: TurnState | null, remoteRunning: boolean, mcpOff: readonly string[]): MessageKey | null {
  // A message waits for the MCP servers its requests use before it is stored.
  const mcpStarting = useMcp((st) =>
    Object.values(st.status).some((x) => x.state === "starting" && !mcpOff.includes(x.server_id)),
  );
  if (!turn || remoteRunning) return null;
  const live = turn.live;
  if (live && (live.text || live.reasoning || live.toolCalls.length > 0)) return null;
  if (turn.calls.length > 0) return null;
  if (turn.phase === "tools") return "ai.status.working";
  if (turn.phase === "starting" && mcpStarting) return "ai.status.mcpStarting";
  return live?.thinking ? "ai.reasoning.active" : "ai.status.waiting";
}
