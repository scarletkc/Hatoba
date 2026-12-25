import type { TabSource } from "@/app/tabs";
import {
  NO_INSTRUCTIONS,
  noteBlock,
  notedPermission,
  parseMessage,
  screenStateNote,
  type Note,
} from "@/lib/ai/attachments";
import { effectiveEffort, modelEfforts } from "@/lib/ai/effort";
import { AUTO_COMPACT_LIMIT_AUTO, AUTO_COMPACT_RATIO, estimateTokens } from "@/lib/ai/meter";
import { localName, movedFrom, moves, recordedTarget } from "@/lib/ai/place";
import { formatTarget, sameTarget } from "@/session/quickConnect";
import type {
  AiEffort,
  AiEntryView,
  AiErrorCause,
  AiToolCall,
  AiToolStatus,
  AiTurnContext,
  AiTurnEndReason,
  AiTurnEvent,
  AiUsage,
} from "../types";
import {
  chunks,
  connected,
  lastUser,
  type AiMockCtx,
  type Assistant,
  type Conv,
  type Move,
  type Plan,
  type Recorded,
  type ToolEntry,
  type Turn,
} from "./aiShared";

const TERMINAL_TOOLS = "read_terminal, send_input, run_command, read_file, edit_file, write_file, grep and glob";

export interface AiTurnsDeps {
  plan(c: Conv, turn: Turn): Promise<Plan>;
  pendingReverts(convId: string, earlier: AiEntryView[]): Note[];
}

/** What the first request fails with, by the `?ai=` value that asks for it. */
const ERRORS: Record<string, { status: number | null; message: string; cause: AiErrorCause }> = {
  error: {
    status: 529,
    message: "Overloaded: the service is temporarily overloaded, please try again later.",
    cause: "provider",
  },
  "error-access": { status: 401, message: "Incorrect API key provided.", cause: "access" },
  "error-model": { status: 404, message: "The model `gpt-x` does not exist.", cause: "unknown_model" },
  "error-context": {
    status: 400,
    message: "prompt is too long: 215034 tokens > 200000 maximum",
    cause: "context_too_long",
  },
  "error-quota": {
    status: 429,
    message: "You exceeded your current quota, please check your plan and billing details.",
    cause: "quota",
  },
  "error-network": {
    status: null,
    message: "network error: could not connect to the server: invalid peer certificate: UnknownIssuer",
    cause: "network",
  },
};

export function createAiTurns(ctx: AiMockCtx, { plan, pendingReverts }: AiTurnsDeps) {
  const {
    deps,
    flags,
    sayZh,
    convs,
    turns,
    compacting,
    replyTerminal,
    replyShell,
    cameFrom,
    verdicts,
    newId,
    fail,
    failures,
    unanswered,
    store,
    sleep,
  } = ctx;
  let errorShown = false;

  function cancelOpenCalls(c: Conv): AiEntryView[] {
    return unanswered(c).map((call) => {
      const entry: AiEntryView = {
        role: "tool",
        entry_id: newId(),
        created_at: Date.now(),
        tool_call_id: call.id,
        status: "cancelled",
        content: "The call was cancelled before it ran.",
        auto: null,
      };
      verdicts.delete(call.id);
      store(c, entry);
      return entry;
    });
  }

  function endTurn(turn: Turn, reason: AiTurnEndReason) {
    if (turn.ended) return;
    turn.ended = true;
    turn.timers.forEach((t) => clearTimeout(t));
    turn.sleepers.forEach((wake) => wake());
    turn.sleepers.clear();
    turn.emit({ kind: "turn_ended", reason });
    if (turns.get(turn.convId) === turn) turns.delete(turn.convId);
  }

  /** Like Rust's stop, which every message, edit and retry does first: it ends a compaction too. */
  function stopTurn(convId: string): AiEntryView[] {
    compacting.delete(convId);
    const turn = turns.get(convId);
    const c = convs.get(convId);
    if (turn) turn.timers.forEach((t) => clearTimeout(t));
    const stored: AiEntryView[] = [];
    const part = turn?.streamed;
    if (turn) turn.streamed = null;
    if (c && part) {
      const entry: Assistant = {
        role: "assistant",
        entry_id: newId(),
        created_at: Date.now(),
        provider_id: part.provider_id,
        model_id: part.model_id,
        text: part.text,
        reasoning: null,
        tool_calls: part.calls,
        finish: part.calls.length > 0 ? "tool_calls" : "stop",
        usage: null,
        interrupted: true,
      };
      replyTerminal.set(entry.entry_id, connected(turn.context));
      recordShell(entry.entry_id, turn.context);
      store(c, entry);
      stored.push(entry);
    }
    if (c) stored.push(...cancelOpenCalls(c));
    if (turn) endTurn(turn, "stopped");
    return stored;
  }

  const estimate = (c: Conv) => Math.ceil(c.entries.reduce((n, e) => n + JSON.stringify(e).length, 0) / 4);

  function contextOf(c: Conv): AiEntryView[] {
    const i = c.view.context_start ? c.entries.findIndex((e) => e.entry_id === c.view.context_start) : -1;
    return i < 0 ? c.entries : c.entries.slice(i);
  }

  function contextTokens(c: Conv): number {
    const ctx = contextOf(c);
    for (let i = ctx.length - 1; i >= 0; i--) {
      const e = ctx[i];
      if (e.role === "assistant" && e.usage)
        return e.usage.input_tokens + e.usage.output_tokens + estimateTokens(JSON.stringify(ctx.slice(i + 1)));
    }
    return estimateTokens(JSON.stringify(ctx));
  }

  async function sentEffort(turn: Turn): Promise<AiEffort | null> {
    const providers = await deps.providers();
    const model = providers
      .find((p) => p.id === turn.context.provider_id)
      ?.models.find((m) => m.id === turn.context.model_id);
    return effectiveEffort(turn.context.effort, modelEfforts(model));
  }

  async function compactionDue(c: Conv, turn: Turn, extra = 0): Promise<boolean> {
    if (turn.compacted) return false;
    const providers = await deps.providers();
    const model = providers
      .find((p) => p.id === turn.context.provider_id)
      ?.models.find((m) => m.id === turn.context.model_id);
    const limit = (await deps.settings()).auto_compact_limit ?? AUTO_COMPACT_LIMIT_AUTO;
    const window = Math.min(model?.context_window || limit, limit);
    const ctx = contextOf(c);
    const answered = ctx.some((e) => e.role === "assistant");
    // Like Rust: nothing to compact, or just compacted.
    if (!ctx.some((e) => e.role === "user" || e.role === "assistant") || ctx.at(-1)?.role === "summary") return false;
    return (flags.has("autocompact") && answered) || contextTokens(c) + extra > AUTO_COMPACT_RATIO * window;
  }

  /**
   * The summary is stored before the message (and sent on the turn's channel before `ai_send`
   * returns), so the message stays in the context. False when the turn was stopped meanwhile:
   * the message is then not stored.
   */
  async function compactBefore(c: Conv, turn: Turn, text: string): Promise<boolean> {
    if (!(await compactionDue(c, turn, estimateTokens(text)))) return !turn.ended;
    return compactNow(c, turn);
  }

  async function autoCompact(c: Conv, turn: Turn): Promise<boolean> {
    if (!(await compactionDue(c, turn))) return true;
    return compactNow(c, turn);
  }

  /** Like Rust's `store_summary`: a summary always starts with these notes, and a message after it has changes only. */
  async function summaryText(c: Conv, context: AiTurnContext, summary: string): Promise<string> {
    const current = await currentNotes([], context);
    const mode = notedPermission(c.entries);
    return (mode ? `${noteBlock({ kind: "permission_mode", mode })}\n\n` : "") + current + summary;
  }

  async function compactNow(c: Conv, turn: Turn): Promise<boolean> {
    turn.compacted = true;
    compacting.add(c.view.id);
    const slept = await sleep(turn, 1400);
    const text =
      slept &&
      (await summaryText(
        c,
        turn.context,
        sayZh(
          `**Summary of the earlier conversation (compacted automatically)**: ${c.entries.length} entries. The user and the assistant went over this host’s state; the user’s latest request is: “${lastUser(c).text}”`,
          `**之前的对话摘要（自动压缩）**：共 ${c.entries.length} 条记录。用户和助手讨论了这台主机的状态；用户最新的请求是：“${lastUser(c).text}”`,
          `**之前的對話摘要（自動壓縮）**：共 ${c.entries.length} 條記錄。使用者和助理討論了這台主機的狀態；使用者最新的請求是：「${lastUser(c).text}」`,
        ),
      ));
    compacting.delete(c.view.id);
    if (!text || turn.ended) return false;
    const entry: AiEntryView = { role: "summary", entry_id: newId(), created_at: Date.now(), text };
    c.view = { ...c.view, context_start: entry.entry_id, updated_at: Date.now() };
    store(c, entry);
    return true;
  }

  async function respond(turn: Turn) {
    const c = convs.get(turn.convId);
    if (!c || turn.ended) return;
    if (!(await autoCompact(c, turn))) return;
    turn.emit({ kind: "request_started" });
    const part = (turn.streamed = {
      provider_id: turn.context.provider_id,
      model_id: turn.context.model_id,
      text: "",
      calls: [] as AiToolCall[],
    });
    if (!(await sleep(turn, 450))) return;
    if (flags.has("effortfail") && (await sentEffort(turn))) turn.emit({ kind: "effort_ignored" });
    for (const retry of failures()) {
      turn.emit({ kind: "retrying", retry });
      if (!(await sleep(turn, retry.wait_ms))) return;
    }
    const error = errorShown ? undefined : Object.keys(ERRORS).find((flag) => flags.has(flag));
    if (error) {
      errorShown = true;
      turn.emit({ kind: "error", ...ERRORS[error] });
      endTurn(turn, "error");
      return;
    }
    const p = await plan(c, turn);
    if (turn.ended) return;
    // Like Rust, a thinking block says the model thinks before any reasoning text comes.
    const silent = flags.has("updates");
    const reasoning = silent ? "" : p.reasoning;
    if (silent || reasoning) turn.emit({ kind: "thinking" });
    if (silent && !(await sleep(turn, 3000))) return;
    for (const piece of chunks(reasoning)) {
      if (!(await sleep(turn, 22))) return;
      turn.emit({ kind: "reasoning", delta: piece });
    }
    for (const piece of chunks(p.text)) {
      if (!(await sleep(turn, 26))) return;
      part.text += piece;
      turn.emit({ kind: "text", delta: piece });
    }
    for (const x of p.calls) {
      if (!(await sleep(turn, 120))) return;
      part.calls.push(x);
      turn.emit({ kind: "tool_call", id: x.id, name: x.name, arguments: x.arguments });
    }
    const inputTokens = estimate(c) + 2400;
    const usage: AiUsage = {
      input_tokens: inputTokens,
      output_tokens: Math.ceil((p.text.length + reasoning.length) / 4) + 20,
      estimated: false,
      cache_read_tokens: Math.floor(inputTokens * 0.8),
      cache_write_tokens: 0,
    };
    turn.emit({ kind: "usage", ...usage });
    if (!(await sleep(turn, 80))) return;
    const entry: Assistant = {
      role: "assistant",
      entry_id: newId(),
      created_at: Date.now(),
      provider_id: turn.context.provider_id,
      model_id: turn.context.model_id,
      text: p.text,
      reasoning: reasoning || null,
      tool_calls: p.calls,
      finish: p.finish,
      usage,
      interrupted: false,
    };
    // Like Rust's `AssistantEntry.terminal` and `shell`, which the view does not carry.
    replyTerminal.set(entry.entry_id, connected(turn.context));
    recordShell(entry.entry_id, turn.context);
    turn.streamed = null;
    store(c, entry);
    turn.emit({ kind: "done", finish: p.finish });
    if (p.finish === "tool_calls") return;
    endTurn(turn, p.finish === "stop" ? "completed" : p.finish === "length" ? "length" : "refused");
  }

  function maybeContinue(c: Conv) {
    const turn = turns.get(c.view.id);
    if (!turn || turn.ended || unanswered(c).length > 0) return;
    const t = window.setTimeout(() => {
      turn.timers.delete(t);
      void respond(turn);
    }, 250);
    turn.timers.add(t);
  }

  async function checkModel(context: AiTurnContext) {
    const providers = await deps.providers();
    if (!providers.some((p) => p.id === context.provider_id && p.models.some((m) => m.id === context.model_id)))
      fail("invalid_input", "the model is not configured");
  }

  /**
   * A running turn stops first, as in Rust: its channel gets the cancelled results and
   * `turn_ended`, and the new channel gets the cancelled results too, since the panel stopped
   * listening to the old one.
   */
  function startTurn(c: Conv, context: AiTurnContext, onEvent: (ev: AiTurnEvent) => void, go = true): Turn {
    const cancelled = stopTurn(c.view.id);
    c.runningUntil = 0;
    const turn: Turn = {
      convId: c.view.id,
      emit: onEvent,
      context,
      ended: false,
      timers: new Set(),
      sleepers: new Set(),
      compacted: false,
      streamed: null,
    };
    turns.set(c.view.id, turn);
    for (const entry of cancelled) turn.emit({ kind: "entry", entry });
    if (go) begin(turn);
    return turn;
  }

  function begin(turn: Turn) {
    window.setTimeout(() => void respond(turn), 0);
  }

  async function storeMessage(
    c: Conv,
    turn: Turn,
    notes: string,
    typed: string,
    context: AiTurnContext,
    move: Move | null,
    recorded: Recorded | null,
  ): Promise<AiEntryView> {
    const go = await compactBefore(c, turn, notes + typed);
    const text = notes + (await currentNotes(contextOf(c), context)) + typed;
    if (!go || turn.ended) {
      if (turns.get(c.view.id) === turn) turns.delete(c.view.id);
      fail("cancelled", "the message was stopped before it was sent");
    }
    if (c.view.effort !== context.effort) c.view = { ...c.view, effort: context.effort, updated_at: Date.now() };
    if (move) {
      c.view = {
        ...c.view,
        host_id: move.host_id,
        quick_target: move.quick_target,
        local: move.local,
        origin: null,
        updated_at: Date.now(),
      };
    }
    const user_entry: AiEntryView = { role: "user", entry_id: newId(), created_at: Date.now(), text };
    if (recorded) cameFrom.set(user_entry.entry_id, recorded);
    c.entries.push(user_entry);
    begin(turn);
    return user_entry;
  }

  /** Like Rust's `notes_before`. */
  async function notesBefore(
    c: Conv,
    earlier: AiEntryView[],
    move: Move | null,
    cameFrom: string | null,
    context: AiTurnContext,
  ): Promise<string> {
    const notes: Note[] = [];
    const screen = await screenNote(c, move, context);
    // Like Rust: the mode, unless it is the one the model was last told of; the first message
    // always names it.
    const permission: Note[] =
      notedPermission(earlier) === context.permission_mode
        ? []
        : [{ kind: "permission_mode", mode: context.permission_mode }];
    if (earlier.length === 0) return permission.map((n) => `${noteBlock(n)}\n\n`).join("") + screen;
    for (const e of [...earlier].reverse()) {
      if (e.role === "assistant") {
        if (e.interrupted) notes.push({ kind: "interrupted" });
        break;
      }
      if (
        e.role === "summary" ||
        (e.role === "user" && parseMessage(e.text).notes.some((n) => n.kind === "interrupted"))
      )
        break;
    }
    const hosts = (await deps.hosts?.()) ?? [];
    const place = move ?? c.view;
    const to =
      hosts.find((h) => h.id === place.host_id)?.name ??
      (place.quick_target ? formatTarget(place.quick_target) : place.local ? localName(place.local) : undefined);
    const moved = cameFrom !== null && to !== undefined && cameFrom !== to;
    if (moved) notes.push({ kind: "host_change", from: cameFrom, to });
    if (terminalBefore(earlier) === !connected(context))
      notes.push({ kind: "terminal_change", to: connected(context) ? "attached" : "detached" });
    const shellFrom = shellBefore(earlier);
    const shellTo = tabShell(context);
    if (!moved && shellFrom && shellTo && shellFrom !== shellTo)
      notes.push({ kind: "shell_change", from: shellFrom, to: shellTo });
    const providers = await deps.providers();
    const label = (providerId: string, modelId: string) => {
      const name = (
        providers.find((p) => p.id === providerId)?.models.find((m) => m.id === modelId)?.name ?? ""
      ).trim();
      return name && name !== modelId ? `${name} (${modelId})` : modelId;
    };
    const now = label(context.provider_id, context.model_id);
    for (const e of [...earlier].reverse()) {
      if (e.role === "assistant") {
        if (e.model_id !== context.model_id)
          notes.push({ kind: "model_change", from: label(e.provider_id, e.model_id), to: now });
        break;
      }
      if (e.role === "user" && parseMessage(e.text).notes.some((n) => n.kind === "model_change" && n.to === now)) break;
    }
    notes.push(...permission, ...pendingReverts(c.view.id, earlier));
    return notes.map((n) => `${noteBlock(n)}\n\n`).join("") + screen;
  }

  /** Like Rust's `screen_note`. */
  async function screenNote(c: Conv, move: Move | null, context: AiTurnContext): Promise<string> {
    if (!connected(context) || !context.screen) return "";
    const hosts = (await deps.hosts?.()) ?? [];
    const place = move ?? c.view;
    const host =
      hosts.find((h) => h.id === place.host_id)?.name ??
      (place.quick_target ? formatTarget(place.quick_target) : place.local ? localName(place.local) : "");
    const note = screenStateNote(host, context.screen);
    return note ? `${noteBlock(note)}\n\n` : "";
  }

  /** Like Rust's `current_notes`. */
  async function currentNotes(entries: AiEntryView[], context: AiTurnContext): Promise<string> {
    return (await mcpNote(entries, context)) + (await skillsNote(entries)) + (await setupNotes(entries, context));
  }

  /** Like Rust's `setup_notes`, with a shorter environment. */
  async function setupNotes(entries: AiEntryView[], context: AiTurnContext): Promise<string> {
    const host = ((await deps.hosts?.()) ?? []).find((h) => h.id === context.host_id);
    const name = host?.name ?? (context.target ? formatTarget(context.target) : (context.local?.device ?? null));
    const provider = (await deps.providers()).find((p) => p.id === context.provider_id);
    const model = provider?.models.find((m) => m.id === context.model_id);
    const lines = [
      `Today's date is ${new Date().toLocaleDateString("sv")} in the user's time zone, ${Intl.DateTimeFormat().resolvedOptions().timeZone}.`,
      `You are the model "${model?.name || context.model_id}" (${context.model_id}), which Hatoba asks for through the provider "${provider?.name ?? ""}".`,
    ];
    if (!context.tab)
      lines.push(
        ...(name ? [`This conversation is about the host "${name}".`] : []),
        `No session is open in this conversation, so ${TERMINAL_TOOLS} fail. Ask the user to open a session when an answer needs one of them.`,
      );
    else if (connected(context)) lines.push(`A session is open${name ? ` on the host "${name}"` : ""}.`);
    else
      lines.push(
        `This conversation's session${name ? ` on the host "${name}"` : ""} is not connected now, so ${TERMINAL_TOOLS} fail until the user reconnects it.`,
      );
    const instructions = (await deps.settings()).custom_instructions?.trim() || NO_INSTRUCTIONS;
    const noHostNotes = "There are no host notes from this message on. Earlier ones no longer apply.";
    const notes = host?.ai_notes.trim();
    return (
      unlessShown(entries, { kind: "environment", body: lines.join("\n") }, null) +
      unlessShown(entries, { kind: "user_instructions", body: instructions }, NO_INSTRUCTIONS) +
      unlessShown(
        entries,
        notes ? { kind: "host_notes", host: host?.name, body: notes } : { kind: "host_notes", body: noHostNotes },
        noHostNotes,
      )
    );
  }

  /** Like Rust's `mcp_note`, with the servers started first, as `offer` does. */
  async function mcpNote(entries: AiEntryView[], context: AiTurnContext): Promise<string> {
    const mcp = deps.mcp;
    if (!mcp) return "";
    const lines: string[] = [];
    let tools = 0;
    const servers = (await mcp.servers()).filter((x) => x.enabled && !context.disabled_mcp_servers.includes(x.id));
    const statuses = await Promise.all(
      servers.map(async (s) => {
        const status = await mcp.status(s.id);
        return status.state === "stopped" ? mcp.start(s.id) : status;
      }),
    );
    for (const [i, s] of servers.entries()) {
      const status = statuses[i];
      if (status.state !== "running" || status.tools.length === 0) continue;
      tools += status.tools.length;
      lines.push(
        `- ${s.name} (${status.tools.length === 1 ? "1 tool" : `${status.tools.length} tools`}): ${status.tools.map((x) => x.name).join(", ")}`,
      );
    }
    const none = "No MCP tools are available from this message on.";
    const body =
      tools === 0
        ? none
        : `The MCP tools you can call with call_mcp_tool from this message on, by server. This list replaces any earlier one. search_tools returns a tool's description and input schema, and finds the tools of a server that is listed by count only.\n${lines.join("\n")}`;
    return unlessShown(entries, { kind: "mcp_tools", servers: lines.length, tools, body }, none);
  }

  /** Like Rust's `skills_note`. */
  async function skillsNote(entries: AiEntryView[]): Promise<string> {
    const list = (await deps.skills?.()) ?? [];
    const none = "No skills are available from this message on.";
    const lines = list.map((x) => `\n- ${x.name}: ${x.description}`);
    const body =
      list.length === 0
        ? none
        : `The skills you can read with read_skill from this message on. This list replaces any earlier one.${lines.join("")}`;
    return unlessShown(entries, { kind: "skills", count: list.length, body }, none);
  }

  /** Like Rust's `unless_shown`. */
  function unlessShown(
    entries: AiEntryView[],
    note: Extract<Note, { kind: "mcp_tools" | "skills" | "environment" | "user_instructions" | "host_notes" }>,
    none: string | null,
  ): string {
    const shown = entries
      .flatMap((e) => (e.role === "user" || e.role === "summary" ? parseMessage(e.text).notes : []))
      .findLast((n) => n.kind === note.kind);
    if (note.body === (shown && "body" in shown ? shown.body : none)) return "";
    return `${noteBlock(note)}\n\n`;
  }

  /** Like Rust's `tab_shell`. */
  function tabShell(context: AiTurnContext): string | null {
    if (!context.tab || context.host_id || context.target) return null;
    return context.local?.shell ?? null;
  }

  function recordShell(entryId: string, context: AiTurnContext) {
    const shell = tabShell(context);
    if (shell) replyShell.set(entryId, shell);
  }

  /** Like Rust's `shell_before`. */
  function shellBefore(earlier: AiEntryView[]): string | null {
    for (const e of [...earlier].reverse()) {
      if (e.role === "assistant") {
        const terminal = replyTerminal.get(e.entry_id);
        const shell = replyShell.get(e.entry_id);
        if (shell || terminal !== false) return shell ?? null;
        continue;
      }
      if (e.role === "summary") return null;
      if (e.role !== "user") continue;
      const notes = parseMessage(e.text).notes;
      const shell = notes.find((n) => n.kind === "shell_change");
      if (shell?.kind === "shell_change") return shell.to;
      if (notes.some((n) => n.kind === "host_change")) return null;
    }
    return null;
  }

  /** Like Rust's `terminal_before`. */
  function terminalBefore(earlier: AiEntryView[]): boolean | undefined {
    for (const e of [...earlier].reverse()) {
      if (e.role === "assistant") return replyTerminal.get(e.entry_id);
      if (e.role !== "user") continue;
      const note = parseMessage(e.text).notes.find((n) => n.kind === "terminal_change");
      if (note?.kind === "terminal_change") return note.to === "attached";
    }
    return undefined;
  }

  /**
   * Like Rust's move in `open_turn`, decided by the panel's `moves` and `movedFrom` so the two
   * cannot disagree.
   */
  async function moveOf(c: Conv, context: AiTurnContext): Promise<Move | null> {
    const local = context.local;
    const tab: TabSource | null = context.host_id
      ? { hostId: context.host_id, target: null }
      : context.target
        ? { hostId: null, target: context.target }
        : local
          ? { hostId: null, target: null, local: { id: "", name: local.shell ?? "", kind: local.kind ?? "unix" } }
          : null;
    if (!tab || !moves(c.view, tab, local?.device)) return null;
    const hosts = (await deps.hosts?.()) ?? [];
    return {
      from: movedFrom(c.view, tab, hosts, local?.device)?.from ?? null,
      host_id: tab.hostId,
      quick_target: tab.target && recordedTarget(tab.target),
      local: tab.local && local ? local.device : null,
    };
  }

  /** Like Rust's `names_server`. */
  async function namesServer(c: Conv, move: Move | null, from: string): Promise<boolean> {
    const hosts = (await deps.hosts?.()) ?? [];
    const host = hosts.find((h) => h.id === (move ? move.host_id : c.view.host_id));
    const here = host ? recordedTarget(host) : move ? move.quick_target : c.view.quick_target;
    return !!here && (formatTarget(here) === from || hosts.some((h) => h.name === from && sameTarget(h, here)));
  }

  function storeResult(
    c: Conv,
    callId: string,
    status: AiToolStatus,
    content: string,
    edited: string | null,
    judged: boolean,
  ): ToolEntry {
    const text =
      edited && (status === "ok" || status === "error")
        ? `The user edited the arguments before the call ran; it ran with ${edited}\n\n${content}`
        : content;
    const auto = judged ? (verdicts.get(callId) ?? null) : null;
    verdicts.delete(callId);
    const entry: ToolEntry = {
      role: "tool",
      entry_id: newId(),
      created_at: Date.now(),
      tool_call_id: callId,
      status,
      content: text,
      auto,
    };
    store(c, entry);
    maybeContinue(c);
    return entry;
  }

  return {
    stopTurn,
    contextOf,
    summaryText,
    checkModel,
    startTurn,
    storeMessage,
    notesBefore,
    moveOf,
    namesServer,
    storeResult,
  };
}
