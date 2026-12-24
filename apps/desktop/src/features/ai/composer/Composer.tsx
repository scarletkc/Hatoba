import {
  memo,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ClipboardEvent,
  type KeyboardEvent,
  type MutableRefObject,
  type RefObject,
} from "react";
import { useShallow } from "zustand/react/shallow";
import { Icon, LinkButton, Menu, Tooltip, confirm, isImeEvent, toast, useMenu, type MenuEntry } from "@hatoba/ui";
import { useApp } from "@/app/store";
import { useT, type MessageKey } from "@/i18n";
import type { AiConversationView, AiEffort, AiEntryView, AiModelRef, AiPermissionMode } from "@/ipc/types";
import { readClipboard } from "@/lib/clipboard";
import { cx } from "@/lib/cx";
import { shortcutLabel } from "@/lib/platform";
import { AddButton, McpPopover } from "./AddMenu";
import { addPaste, attachFiles, pendingAttachments, removeExtra } from "../actions/attach";
import { discardQueued, editQueued, queueMessage, removeQueuedAttachment } from "../actions/queued";
import { askSideQuestion } from "../actions/sideQuestions";
import { newConversation, setSlotEffort, setSlotMode, setSlotModel } from "../actions/slots";
import { dismissSuggestion, shownSuggestion, suggestionOutdated } from "../actions/suggestions";
import { compactConversation, sendMessage, stopTurn } from "../actions/turns";
import { attachCommand } from "./commandActions";
import { useCommandMenu } from "./CommandMenu";
import { commandDraft, findBuiltin, leadingCommand, type BuiltinCommand } from "./commands";
import { ComposerAttachments, QueuedAttachments, usePendingAttachments, useTerminalSelection } from "./AttachmentChips";
import { composeMessage, isLongPaste } from "@/lib/ai/attachments";
import { compactable, worthCompacting } from "@/lib/ai/compaction";
import { chosenEffort, effectiveEffort, effortKey, modelEfforts, type EffortPick } from "@/lib/ai/effort";
import {
  AUTO_COMPACT_RATIO,
  cacheHits,
  contextUsage,
  estimateTokens,
  formatPercent,
  formatTokens,
  messageFit,
  type CacheHits,
  type MeterState,
} from "@/lib/ai/meter";
import { failedServers, loadMcp, toolsMenuRows, useMcp } from "../mcp";
import { chats, conversationModel, findModel, judgeChosen, sameModel } from "@/lib/ai/models";
import { messageAttachments, messageText, takenBeside } from "../queue";
import { canAskSide } from "../side";
import { getSlot, patchDraft, patchSlot, slotGeneration, slotOf, useAi, type QueuedMessage } from "../store";
import { MODE_ICON } from "../tools";
import s from "./Composer.module.css";

const EMPTY_ENTRIES: AiEntryView[] = [];
const EMPTY_STRINGS: string[] = [];
/** Quantize the streamed size (~100 tokens) so Composer does not re-render on every token delta. */
const LIVE_BYTE_STEP = 400;

export function isPlainPasteKey(e: KeyboardEvent): boolean {
  return e.key.toLowerCase() === "v" && e.shiftKey && !e.altKey && (e.ctrlKey || e.metaKey);
}

/** What `isPlainPasteKey` pastes: the clipboard's text, its line ends made `\n`. */
export function pastePlain(t: ReturnType<typeof useT>, insertText: (text: string) => void) {
  readClipboard().then(
    (text) => text && insertText(text.replace(/\r\n?/g, "\n")),
    () => toast(t("clipboard.unavailable"), "error"),
  );
}

export function insertAtCaret(
  el: HTMLTextAreaElement | null,
  value: string,
  text: string,
): { value: string; caret: number } {
  const start = el?.selectionStart ?? value.length;
  const end = el?.selectionEnd ?? value.length;
  return { value: value.slice(0, start) + text + value.slice(end), caret: start + text.length };
}

function isSideQuestionKey(e: KeyboardEvent): boolean {
  return e.key === "Enter" && e.altKey && !e.shiftKey && !e.ctrlKey && !e.metaKey;
}

function isSendNowKey(e: KeyboardEvent): boolean {
  return e.key === "Enter" && (e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey;
}

const noModifier = (e: KeyboardEvent) => !e.shiftKey && !e.altKey && !e.ctrlKey && !e.metaKey;

type Submit = "enter" | "now" | "side";

export const Composer = memo(function Composer({ slotId, tools }: { slotId: string; tools: boolean }) {
  const t = useT();
  const ref = useRef<HTMLTextAreaElement>(null);
  const boxRef = useRef<HTMLDivElement>(null);
  const fileRef = useRef<HTMLInputElement>(null);
  const openModels = useRef<(() => void) | null>(null);
  const [mcpAnchor, setMcpAnchor] = useState<DOMRect | null>(null);
  const [resolving, setResolving] = useState(false);
  const focusTick = useAi((st) => st.focusTick);
  const providers = useAi((st) => st.catalog.providers);
  const settings = useAi((st) => st.catalog.settings);
  const defaultMode = useApp((st) => st.prefs.ai_permission_mode);
  const slot = useAi(
    useShallow((st) => {
      const cur = st.slots[slotId];
      return {
        conversationId: cur?.conversationId ?? null,
        conversation: cur?.conversation ?? null,
        entries: cur?.entries ?? EMPTY_ENTRIES,
        model: cur?.model ?? null,
        effort: cur?.effort ?? null,
        mode: cur?.mode ?? defaultMode,
        draft: cur?.draft ?? "",
        queued: cur?.queued ?? null,
        compacting: cur?.compacting ?? false,
        loading: cur?.loading ?? false,
        remoteRunning: cur?.remoteRunning ?? false,
        mcpOff: cur?.mcpOff ?? EMPTY_STRINGS,
        screen: cur?.screen ?? null,
        suggestion: cur ? shownSuggestion(cur) : null,
        dropsSuggestion: cur ? suggestionOutdated(cur) : false,
        hasTurn: !!cur?.turn,
        pendingBytes: Math.ceil((cur?.turn?.live?.bytes ?? 0) / LIVE_BYTE_STEP) * LIVE_BYTE_STEP,
      };
    }),
  );
  const model = useMemo(
    () => conversationModel(slot.entries, providers, settings, slot.model),
    [slot.entries, providers, settings, slot.model],
  );
  const platform = useApp((st) => st.info.platform);
  const busy = slot.hasTurn || slot.remoteRunning;
  const queued = slot.queued;
  const sideKey = shortcutLabel(platform, "Alt+Enter", "⌥↩");
  const sendKey = shortcutLabel(platform, "Ctrl+Enter", "⌘↩");
  const enterKey = shortcutLabel(platform, "Enter", "↩");
  useTerminalSelection(slotId);

  useEffect(() => {
    const el = ref.current;
    if (focusTick === 0 || !el) return;
    el.focus();
    if (useAi.getState().focusSelectAll) el.select();
    else el.setSelectionRange(el.value.length, el.value.length);
    el.scrollTop = el.scrollHeight;
  }, [focusTick]);

  useEffect(() => {
    if (slot.dropsSuggestion) dismissSuggestion(slotId);
  }, [slot.dropsSuggestion, slotId]);

  // Grow with the text up to a few lines, also when Text Size changes them.
  const textSize = useAi((st) => st.catalog.settings?.text_size);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 168)}px`;
  }, [slot.draft, textSize]);

  const ctxWindow = findModel(providers, model)?.model.context_window ?? null;
  const compactLimit = settings?.auto_compact_limit ?? null;
  const meter: MeterState = useMemo(
    () =>
      contextUsage({
        entries: slot.entries,
        contextStart: slot.conversation?.context_start ?? null,
        model,
        contextWindow: ctxWindow,
        compactLimit,
        pendingBytes: slot.pendingBytes,
      }),
    [slot.entries, slot.conversation?.context_start, model, ctxWindow, compactLimit, slot.pendingBytes],
  );
  const cache = useMemo(() => cacheHits(slot.entries), [slot.entries]);
  const pending = usePendingAttachments(slotId);
  // The queued message goes with what the box holds, which leaves a chip of a kind it has, or alone while the
  // box is empty, which leaves every attachment for a later message.
  const fit = useMemo(() => {
    const taken = takenBeside(pending, queued);
    const typed =
      queued && !slot.draft.trim()
        ? 0
        : taken.length > 0
          ? estimateTokens(composeMessage(slot.draft.trim(), taken))
          : estimateTokens(slot.draft);
    return messageFit(meter, typed + (queued ? estimateTokens(messageText(queued)) : 0));
  }, [meter, pending, slot.draft, queued]);
  const blocked = fit.level === "over";

  const contextStart = slot.conversation?.context_start ?? null;
  const enoughToCompact = useMemo(
    () => worthCompacting(slot.entries, contextStart, meter.warn),
    [slot.entries, contextStart, meter.warn],
  );
  const canCompact = !!slot.conversationId && !busy && !slot.compacting && enoughToCompact;
  const canSend = (!!slot.draft.trim() || !!queued) && !!model && !blocked;
  // While a turn runs, Rust asks with the turn's model, not the one picked here that the fit is measured
  // against, so the provider's own limit decides.
  const canSide = !!model && (busy || !blocked) && canAskSide(slot, slot.draft);

  const mcpServers = useMcp((st) => st.servers);
  const mcpStatus = useMcp((st) => st.status);
  const failed = useMemo(
    () => (mcpServers ? failedServers(toolsMenuRows(mcpServers, mcpStatus, slot.mcpOff)) : []),
    [mcpServers, mcpStatus, slot.mcpOff],
  );
  useEffect(() => {
    if (useMcp.getState().servers === null) void loadMcp();
  }, []);
  useEffect(() => {
    setMcpAnchor(null);
    setResolving(false);
  }, [slotId]);

  const insertText = (text: string) => {
    const el = ref.current;
    const next = insertAtCaret(el, getSlot(slotId).draft, text);
    setDraft(next.value, next.caret, true);
  };

  const setDraft = (text: string, caret: number, focus: boolean) => {
    const el = ref.current;
    patchSlot(slotId, { draft: text });
    if (!focus) return;
    requestAnimationFrame(() => {
      el?.focus();
      el?.setSelectionRange(caret, caret);
      menu.onCaret();
    });
  };

  const showMcp = () => {
    const r = boxRef.current?.getBoundingClientRect();
    if (r) setMcpAnchor(r);
  };

  const runBuiltin = (command: BuiltinCommand, args: string, raw: string) => {
    const s = getSlot(slotId);
    const rest = command.args ? "" : args;
    switch (command.name) {
      case "btw":
        if (!args) return;
        if (!s.conversationId) {
          toast(t("ai.cmd.btw.noConversation"), "error");
          return;
        }
        // As Alt+Enter: with no turn running, a question that does not fit the context waits.
        if (!s.turn && !s.remoteRunning && blocked) {
          toast(t("ai.fit.blocked"), "error");
          return;
        }
        askSideQuestion(slotId, args, true, raw);
        return;
      case "clear":
        patchSlot(slotId, { draft: "" });
        newConversation(slotId);
        if (rest) patchSlot(slotId, (cur) => ({ draft: cur.draft ? `${rest}\n\n${cur.draft}` : rest }));
        return;
      case "compact":
        if (!s.conversationId || !compactable(s.entries, s.conversation?.context_start ?? null)) {
          toast(t("ai.cmd.compact.nothing"), "error");
          return;
        }
        if (s.turn || s.remoteRunning || s.compacting) {
          toast(t("ai.cmd.compact.busy"), "error");
          return;
        }
        {
          const convId = s.conversationId;
          patchSlot(slotId, { draft: "" });
          // What was typed comes back when no summary was stored (refused or failed), unless the box holds something new.
          void compactConversation(slotId, args || null).then((done) => {
            if (done) return;
            const target = slotOf(convId);
            if (target) {
              if (!getSlot(target).draft) patchSlot(target, { draft: raw });
            } else {
              const { history } = useAi.getState();
              if (!history || history.some((c) => c.id === convId)) {
                patchDraft(convId, (d) => (d.draft ? d : { ...d, draft: raw }));
              }
            }
          });
        }
        return;
      case "mcp":
        patchSlot(slotId, { draft: rest });
        showMcp();
        return;
      case "memory":
        patchSlot(slotId, { draft: rest });
        useApp.getState().openSettings(true, "ai", "memory");
        return;
      case "model":
        patchSlot(slotId, { draft: rest });
        openModels.current?.();
        return;
    }
  };

  const submit = async (how: Submit, raw: string = getSlot(slotId).draft) => {
    // An `@` pick still attaching: Send would leave it behind for the next message.
    if (menu.busy) return;
    const command = leadingCommand(raw);
    if (command) {
      const builtin = findBuiltin(command.name);
      if (builtin) {
        runBuiltin(builtin, command.args, raw);
        return;
      }
      if (resolving) return;
      if (model) {
        setResolving(true);
        const generation = slotGeneration(slotId);
        const outcome = await attachCommand(slotId, command.name, command.args).finally(() => setResolving(false));
        // Not when it failed, or when the box changed or the tab opened another conversation meanwhile.
        if (outcome === "failed" || getSlot(slotId).draft !== raw || slotGeneration(slotId) !== generation) return;
        if (
          outcome === "attached" &&
          messageFit(meter, estimateTokens(composeMessage(raw.trim(), pendingAttachments(slotId)))).level === "over"
        ) {
          toast(t("ai.fit.blocked"), "error");
          return;
        }
      }
    }
    const now = getSlot(slotId);
    const running = !!now.turn || now.remoteRunning;
    if (how === "side") {
      if (model && (running || !blocked) && canAskSide(now, raw)) askSideQuestion(slotId, raw);
      return;
    }
    if (how === "enter" && running) {
      if (raw.trim() && model && !blocked) queueMessage(slotId, raw);
      return;
    }
    if ((raw.trim() || now.queued) && model && !blocked) void sendMessage(slotId, raw);
  };

  const menu = useCommandMenu({
    slotId,
    slot,
    input: ref,
    box: boxRef,
    setDraft,
    run: (text) => {
      patchSlot(slotId, { draft: text });
      void submit("enter", text);
    },
    onLocalFiles: () => fileRef.current?.click(),
  });

  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (menu.onKeyDown(e)) return;
    if (isPlainPasteKey(e)) {
      e.preventDefault();
      pastePlain(t, insertText);
      return;
    }
    if (isSideQuestionKey(e)) {
      if (isImeEvent(e)) return;
      e.preventDefault();
      void submit("side");
      return;
    }
    if (isSendNowKey(e)) {
      if (isImeEvent(e)) return;
      e.preventDefault();
      void submit("now");
      return;
    }
    if ((e.key === "Tab" || e.key === "ArrowRight") && slot.suggestion && noModifier(e)) {
      if (isImeEvent(e)) return;
      e.preventDefault();
      setDraft(slot.suggestion, slot.suggestion.length, true);
      return;
    }
    if (e.key === "ArrowUp" && queued && !slot.draft && noModifier(e)) {
      if (isImeEvent(e)) return;
      e.preventDefault();
      editQueued(slotId);
      return;
    }
    if (e.key !== "Enter" || !noModifier(e)) return;
    if (isImeEvent(e)) return;
    e.preventDefault();
    void submit("enter");
  };

  const onPaste = (e: ClipboardEvent<HTMLTextAreaElement>) => {
    const text = e.clipboardData.getData("text/plain");
    if (!text && e.clipboardData.files.length > 0) {
      e.preventDefault();
      void attachFiles(slotId, Array.from(e.clipboardData.files));
      return;
    }
    if (!isLongPaste(text)) return;
    e.preventDefault();
    addPaste(slotId, text);
  };

  return (
    <div className={s.composer} data-text-scale>
      {queued && <QueuedCard slotId={slotId} queued={queued} />}
      {failed.length > 0 && (
        <div className={s.mcpFailed} role="status">
          <Icon name="warning-circle" size={14} className={s.fitIcon} />
          <span className={s.mcpFailedText}>
            {failed.length === 1
              ? t("ai.mcp.failed", { name: failed[0].server.name })
              : t("ai.mcp.failedMany", { n: failed.length })}
          </span>
          <LinkButton className={s.mcpFailedLink} onClick={showMcp}>
            /mcp
          </LinkButton>
        </div>
      )}
      <div ref={boxRef} className={s.box}>
        <ComposerAttachments
          slotId={slotId}
          onPasteAsText={(id, text) => {
            removeExtra(slotId, id);
            insertText(text);
          }}
        />
        {fit.level !== "ok" && (
          <div className={cx(s.fit, fit.level === "over" && s.fitOver)} role="status">
            <Icon name="warning" size={14} className={s.fitIcon} />
            <span>
              {fit.level === "over"
                ? t("ai.fit.over", { used: formatTokens(fit.tokens), total: formatTokens(fit.window) })
                : t("ai.fit.warn", { percent: Math.round(fit.ratio * 100) })}
            </span>
          </div>
        )}
        <textarea
          ref={ref}
          className={s.input}
          rows={1}
          value={slot.draft}
          placeholder={
            slot.suggestion ??
            (busy && slot.conversationId
              ? t("ai.input.placeholderBusy", { send: sendKey, side: sideKey })
              : tools
                ? t("ai.input.placeholder")
                : t("ai.input.placeholderChat"))
          }
          aria-label={t("ai.input.label")}
          spellCheck={false}
          {...menu.inputProps}
          onChange={(e) => {
            patchSlot(slotId, { draft: e.target.value });
            menu.onCaret();
          }}
          onSelect={menu.onCaret}
          onFocus={menu.onCaret}
          onBlur={menu.onBlur}
          onKeyDown={onKeyDown}
          onPaste={onPaste}
        />
        {menu.element}
        <div className={s.bar}>
          <AddButton
            slotId={slotId}
            slot={slot}
            onAddFiles={() => fileRef.current?.click()}
            onCommand={(skill) => {
              const next = commandDraft(getSlot(slotId).draft, skill);
              setDraft(next.text, next.caret, true);
            }}
          />
          <ModeButton slotId={slotId} mode={slot.mode} />
          <input
            ref={fileRef}
            type="file"
            multiple
            hidden
            onChange={(e) => {
              const files = Array.from(e.target.files ?? []);
              e.target.value = "";
              if (files.length > 0) void attachFiles(slotId, files);
            }}
          />
          <div className={s.grow} data-grow />
          <ContextMeter slotId={slotId} canCompact={canCompact} m={meter} cache={cache} />
          <ModelPicker
            slotId={slotId}
            effort={slot.effort}
            conversationId={slot.conversationId}
            conversation={slot.conversation}
            value={model}
            openRef={openModels}
          />
          {slot.conversationId && (
            <Tooltip label={t("ai.side.askHint")} shortcut={sideKey}>
              <button
                type="button"
                className={s.side}
                aria-label={t("ai.side.ask")}
                disabled={!canSide || resolving || menu.busy}
                onClick={() => void submit("side")}
              >
                <Icon name="chat-teardrop-dots" size={16} />
              </button>
            </Tooltip>
          )}
          {busy || slot.compacting ? (
            <Tooltip label={queued ? t("ai.stopAndSend") : t("ai.stop")} shortcut="Esc">
              <button
                type="button"
                className={cx(s.send, s.stop)}
                aria-label={t("ai.stop")}
                onClick={() => void stopTurn(slotId)}
              >
                <Icon name="stop" fill size={12} />
              </button>
            </Tooltip>
          ) : (
            <Tooltip label={blocked ? t("ai.fit.blocked") : t("ai.send")} shortcut={blocked ? undefined : enterKey}>
              <button
                type="button"
                className={s.send}
                aria-label={t("ai.send")}
                disabled={!canSend || resolving || menu.busy}
                onClick={() => void submit("enter")}
              >
                <Icon name="arrow-up" size={14} />
              </button>
            </Tooltip>
          )}
        </div>
      </div>
      {mcpAnchor && (
        <McpPopover
          slotId={slotId}
          slot={slot}
          anchor={mcpAnchor}
          onClose={(restoreFocus) => {
            setMcpAnchor(null);
            if (restoreFocus) ref.current?.focus();
          }}
        />
      )}
    </div>
  );
});

function QueuedCard({ slotId, queued }: { slotId: string; queued: QueuedMessage }) {
  const t = useT();
  return (
    <div className={s.queued} role="group" aria-label={t("ai.queued")}>
      <div className={s.queuedHead}>
        <Icon name="clock" size={14} className={s.queuedIcon} />
        <span className={s.queuedTitle}>{t("ai.queued")}</span>
        <LinkButton className={s.queuedEdit} title={t("ai.queued.editHint")} onClick={() => editQueued(slotId)}>
          {t("ai.queued.edit")}
        </LinkButton>
        <Tooltip label={t("ai.stopAndSend")} shortcut="Esc">
          <button
            type="button"
            className={s.queuedAction}
            aria-label={t("ai.queued.sendNow")}
            onClick={() => void stopTurn(slotId)}
          >
            <Icon name="arrow-up" size={12} />
          </button>
        </Tooltip>
        <Tooltip label={t("ai.queued.remove")}>
          <button type="button" className={s.queuedAction} onClick={() => discardQueued(slotId)}>
            <Icon name="x" size={12} />
          </button>
        </Tooltip>
      </div>
      <QueuedAttachments attachments={messageAttachments(queued)} onRemove={(a) => removeQueuedAttachment(slotId, a)} />
      <div className={s.queuedText}>{queued.typed}</div>
    </div>
  );
}

const ModelPicker = memo(function ModelPicker({
  slotId,
  effort: slotEffort,
  conversationId,
  conversation,
  value,
  openRef,
}: {
  slotId: string;
  effort: EffortPick;
  conversationId: string | null;
  conversation: AiConversationView | null;
  value: AiModelRef | null;
  openRef: MutableRefObject<(() => void) | null>;
}) {
  const t = useT();
  const providers = useAi((st) => st.catalog.providers);
  const settings = useAi((st) => st.catalog.settings);
  const menu = useMenu();
  const ref = useRef<HTMLButtonElement>(null);
  const fullRef = useRef<HTMLSpanElement>(null);
  const nameRef = useRef<HTMLSpanElement>(null);
  const current = findModel(providers, value);
  const offered = modelEfforts(current?.model);
  const effort = current
    ? effectiveEffort(chosenEffort(slotEffort, conversationId, conversation, settings), offered)
    : null;

  const entries = useMemo(() => {
    const list: MenuEntry[] = [];
    for (const p of providers) {
      if (!chats(p) || p.models.length === 0) continue;
      if (list.length > 0) list.push({ kind: "separator" });
      list.push({ kind: "header", label: p.name });
      for (const m of p.models) {
        const ref: AiModelRef = { provider_id: p.id, model_id: m.id };
        const checked = sameModel(ref, value);
        list.push({
          label: m.name || m.id,
          hint: m.context_window ? formatTokens(m.context_window) : undefined,
          checked,
          onSelect: () => setSlotModel(slotId, ref),
        });
        if (checked)
          list.push({
            kind: "choice",
            label: t("ai.effort"),
            options: [null, ...offered].map((e) => ({ value: e ?? "default", label: t(effortKey(e)) })),
            value: effort ?? "default",
            onChange: (v) => setSlotEffort(slotId, v as AiEffort | "default"),
          });
      }
    }
    return list;
  }, [providers, value, slotId, offered, effort, t]);

  useEffect(() => {
    openRef.current = () => {
      if (ref.current && entries.length > 0) menu.openBelow(ref.current, true);
    };
  }, [openRef, entries, menu]);

  const wanted = useAi((st) => st.modelMenu === slotId);
  useEffect(() => {
    if (!wanted) return;
    useAi.setState({ modelMenu: null });
    openRef.current?.();
  }, [wanted, openRef]);

  const modelName = current ? current.model.name || current.model.id : null;
  const name = modelName ?? value?.model_id ?? t("ai.model.none");
  const level = current ? t(effortKey(effort)) : null;
  const title = current ? [current.provider.name, modelName, `${t("ai.effort")}: ${level}`].join(" · ") : t("ai.model");
  const fit = useModelFit(ref, fullRef, nameRef, name, level);
  return (
    <>
      <Tooltip label={title}>
        <button
          ref={ref}
          type="button"
          className={cx(s.model, fit === "icon" && s.modelIconOnly)}
          aria-haspopup="menu"
          aria-expanded={!!menu.anchor}
          aria-label={current ? `${t("ai.model")}: ${title}` : t("ai.model")}
          disabled={entries.length === 0}
          onClick={() => ref.current && menu.openBelow(ref.current, true)}
        >
          <Icon name="cube" size={14} className={s.modelIcon} />
          {fit !== "icon" && <span className={s.modelName}>{name}</span>}
          {fit === "full" && level && <span className={s.modelEffort}>{level}</span>}
          {fit !== "icon" && <Icon name="caret-down" size={10} className={s.modelIcon} />}
          {/* Hidden copies at their full width, which tell how much of the button fits. */}
          <ModelLabel ref={fullRef} name={name} level={level} />
          <ModelLabel ref={nameRef} name={name} level={null} />
        </button>
      </Tooltip>
      {menu.anchor && <Menu anchor={menu.anchor} entries={entries} onClose={menu.close} minWidth={220} />}
    </>
  );
});

/**
 * The first switch to bypass on a device asks first; Auto needs no confirmation, but a judge chosen in
 * Settings → AI.
 */
function ModeButton({ slotId, mode }: { slotId: string; mode: AiPermissionMode }) {
  const t = useT();
  const menu = useMenu();
  const ref = useRef<HTMLButtonElement>(null);
  const judge = useAi((st) => judgeChosen(st.catalog.providers, st.catalog.settings));

  const choose = async (next: AiPermissionMode) => {
    if (next === mode) return;
    if (next === "auto" && !judge) return;
    if (next === "bypass" && !useApp.getState().prefs.ai_bypass_confirmed) {
      const ok = await confirm({
        title: t("ai.bypass.title"),
        body: t("ai.bypass.body"),
        confirmLabel: t("ai.bypass.confirm"),
        icon: MODE_ICON.bypass,
        iconColor: "var(--orange)",
      });
      if (!ok) return;
      const app = useApp.getState();
      void app.setPrefs({ ...app.prefs, ai_bypass_confirmed: true }).catch(() => {});
    }
    setSlotMode(slotId, next);
  };

  const label = t(MODE_LABEL[mode]);
  const short = mode === "manual" ? null : t(mode === "auto" ? "ai.mode.autoShort" : "ai.mode.bypassShort");
  const entries: MenuEntry[] = [
    { kind: "header", label: t("ai.mode.menuTitle") },
    ...(["manual", "auto", "bypass"] as const).map((m): MenuEntry => ({
      label: t(MODE_LABEL[m]),
      icon: MODE_ICON[m],
      checked: mode === m,
      // Auto needs a judge; the conversation's own Auto stays checked once the judge is gone.
      disabled: m === "auto" && !judge && mode !== "auto",
      hint: m === "auto" && !judge ? t("ai.mode.autoNeedsJudge") : undefined,
      onSelect: () => void choose(m),
    })),
  ];
  if (!judge)
    entries.push(
      { kind: "separator" },
      { label: t("ai.mode.chooseJudge"), icon: "gear-six", onSelect: () => useApp.getState().openSettings(true, "ai") },
    );
  return (
    <>
      <Tooltip label={`${t("ai.mode")}: ${label}`}>
        <button
          ref={ref}
          type="button"
          className={cx(s.mode, mode === "auto" && s.modeAuto, mode === "bypass" && s.modeBypass)}
          aria-haspopup="menu"
          aria-expanded={!!menu.anchor}
          onClick={() => ref.current && menu.openBelow(ref.current)}
        >
          <Icon name={MODE_ICON[mode]} size={14} />
          {short && <span>{short}</span>}
        </button>
      </Tooltip>
      {menu.anchor && <Menu anchor={menu.anchor} onClose={menu.close} minWidth={230} entries={entries} />}
    </>
  );
}

const MODE_LABEL: Record<AiPermissionMode, MessageKey> = {
  manual: "ai.mode.manual",
  auto: "ai.mode.auto",
  bypass: "ai.mode.bypass",
};

type ModelFit = "full" | "name" | "icon";

const GROW_MIN = 4;

/**
 * Rather than cut the model's name short, the button drops the thinking level when the bar has no
 * room for it, then the name, leaving its icon; the tooltip names both. The room is the button's
 * own width plus what the spacer beside it takes beyond its minimum.
 */
function useModelFit(
  button: RefObject<HTMLButtonElement | null>,
  full: RefObject<HTMLSpanElement | null>,
  nameOnly: RefObject<HTMLSpanElement | null>,
  name: string,
  level: string | null,
): ModelFit {
  const [fit, setFit] = useState<ModelFit>("full");
  useLayoutEffect(() => {
    const btn = button.current;
    const grow = btn?.parentElement?.querySelector<HTMLElement>("[data-grow]");
    if (!btn || !grow) return;
    const update = () => {
      const room = btn.offsetWidth + grow.offsetWidth - GROW_MIN + 0.5;
      setFit(
        (full.current?.offsetWidth ?? 0) <= room
          ? "full"
          : (nameOnly.current?.offsetWidth ?? 0) <= room
            ? "name"
            : "icon",
      );
    };
    update();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(update);
    observer.observe(btn);
    observer.observe(grow);
    return () => observer.disconnect();
  }, [button, full, nameOnly, name, level]);
  return fit;
}

function ModelLabel({
  ref,
  name,
  level,
}: {
  ref: RefObject<HTMLSpanElement | null>;
  name: string;
  level: string | null;
}) {
  return (
    <span ref={ref} className={cx(s.model, s.modelMeasure)} aria-hidden>
      <Icon name="cube" size={14} className={s.modelIcon} />
      <span className={s.modelName}>{name}</span>
      {level && <span className={s.modelEffort}>{level}</span>}
      <Icon name="caret-down" size={10} className={s.modelIcon} />
    </span>
  );
}

const numberFormats = new Map<string, Intl.NumberFormat>();
function numberFormat(locale: string): Intl.NumberFormat {
  let nf = numberFormats.get(locale);
  if (!nf) {
    nf = new Intl.NumberFormat(locale);
    numberFormats.set(locale, nf);
  }
  return nf;
}

const ContextMeter = memo(function ContextMeter({
  slotId,
  canCompact,
  m,
  cache,
}: {
  slotId: string;
  canCompact: boolean;
  m: MeterState;
  cache: CacheHits | null;
}) {
  const t = useT();
  const menu = useMenu();
  const ref = useRef<HTMLButtonElement>(null);
  const approx = m.estimated ? "≈" : "";
  // A share of the limit alone would read as the share of a window that may be far smaller.
  const share = m.modelWindow === null ? null : `${approx}${formatPercent(m.ratio)}`;
  const full = m.ratio >= AUTO_COMPACT_RATIO;
  const nf = numberFormat(t.locale);
  const detail =
    m.modelWindow !== null
      ? t("ai.meter.detail", { used: nf.format(m.tokens), total: nf.format(m.window) })
      : t("ai.meter.detailUnknown", { used: nf.format(m.tokens) });
  const summary = share ? `${share} · ${detail}` : detail;
  const title = m.estimated ? `${summary}\n${t("ai.meter.estimated")}` : summary;
  const cacheLine = !cache
    ? null
    : !cache.reported
      ? t("ai.meter.cache.none")
      : cache.last === null
        ? t("ai.meter.cache", { share: formatPercent(cache.conversation) })
        : t("ai.meter.cache.both", {
            last: formatPercent(cache.last),
            conversation: formatPercent(cache.conversation),
          });

  return (
    <>
      <Tooltip label={title}>
        <button
          ref={ref}
          type="button"
          className={cx(s.meter, m.warn && s.meterWarn, full && s.meterFull)}
          aria-haspopup="menu"
          aria-expanded={!!menu.anchor}
          aria-label={`${t("ai.meter")}: ${summary}`}
          onClick={() => ref.current && menu.openBelow(ref.current, true)}
        >
          {m.modelWindow !== null ? <Ring ratio={m.ratio} /> : <span>{`${approx}${formatTokens(m.tokens)}`}</span>}
        </button>
      </Tooltip>
      {menu.anchor && (
        <Menu
          anchor={menu.anchor}
          onClose={menu.close}
          minWidth={220}
          entries={[
            { kind: "header", label: summary },
            ...(m.estimated ? [{ kind: "header" as const, label: t("ai.meter.estimated") }] : []),
            ...(cacheLine ? [{ kind: "header" as const, label: cacheLine }] : []),
            { kind: "separator" },
            {
              label: t("ai.compact.menu"),
              icon: "arrows-in-line-vertical",
              disabled: !canCompact,
              onSelect: () => void compactConversation(slotId),
            },
          ]}
        />
      )}
    </>
  );
});

function Ring({ ratio }: { ratio: number }) {
  const r = 6;
  const c = 2 * Math.PI * r;
  const shown = Math.min(1, Math.max(0, ratio));
  return (
    <svg width="16" height="16" viewBox="0 0 16 16" aria-hidden className={s.ring}>
      <circle cx="8" cy="8" r={r} className={s.ringTrack} />
      <circle
        cx="8"
        cy="8"
        r={r}
        className={s.ringValue}
        strokeDasharray={`${shown * c} ${c}`}
        transform="rotate(-90 8 8)"
      />
    </svg>
  );
}
