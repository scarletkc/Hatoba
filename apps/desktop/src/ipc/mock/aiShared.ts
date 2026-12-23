import { blockTitle, parseMessage } from "@/lib/ai/attachments";
import { appError, type HatobaApi } from "../api";
import type {
  AiAutoVerdict,
  AiConversationView,
  AiEntryView,
  AiFinish,
  AiRetry,
  AiToolCall,
  AiTurnContext,
  AiTurnEvent,
  AppError,
  HostView,
  LocalShellKind,
  QuickTarget,
} from "../types";
import type { AiMemoryMock } from "./aiMemory";
import { mockLocale } from "./visitor";

export type AiApi = Pick<
  HatobaApi,
  | "ai_conversations_list"
  | "ai_conversation_get"
  | "ai_conversation_rename"
  | "ai_conversation_pin"
  | "ai_conversation_delete"
  | "ai_conversation_fork"
  | "ai_send"
  | "ai_retry"
  | "ai_tool_result"
  | "ai_tool_run"
  | "ai_judge"
  | "ai_file_preview"
  | "ai_file_changes"
  | "ai_file_change_diff"
  | "ai_file_revert"
  | "ai_session_server"
  | "ai_stop"
  | "ai_compact"
  | "ai_side_question"
  | "ai_side_stop"
  | "ai_suggest_message"
  | "ai_suggest_stop"
  | "ai_search"
  | "ai_edit_resend"
  | "ai_read_dropped_files"
>;

export interface AiMockDeps {
  providers: HatobaApi["ai_providers_list"];
  settings: HatobaApi["ai_settings_get"];
  hosts?: () => Promise<HostView[]>;
  sessionServer?: (sessionId: string) => string | null;
  mcp?: {
    servers: HatobaApi["mcp_servers_list"];
    status: HatobaApi["mcp_server_status"];
    start: HatobaApi["mcp_server_start"];
    toolInfo: HatobaApi["mcp_tool_info"];
  };
  memory?: AiMemoryMock["memory_tool"];
}

export type Assistant = Extract<AiEntryView, { role: "assistant" }>;
export type ToolEntry = Extract<AiEntryView, { role: "tool" }>;

export interface Conv {
  view: Omit<AiConversationView, "last_activity">;
  entries: AiEntryView[];
  runningUntil: number;
}

/** Like Rust's `EntryPlace`, which a user entry records and the view does not carry. */
export type Recorded = Pick<AiConversationView, "host_id" | "quick_target" | "origin" | "local">;

export const placeOf = (c: Recorded): Recorded => ({
  host_id: c.host_id,
  quick_target: c.quick_target,
  origin: c.origin,
  local: c.local,
});

export interface Move {
  from: string | null;
  host_id: string | null;
  quick_target: QuickTarget | null;
  local: string | null;
}

export interface Turn {
  convId: string;
  emit: (ev: AiTurnEvent) => void;
  context: AiTurnContext;
  ended: boolean;
  timers: Set<number>;
  sleepers: Set<() => void>;
  compacted: boolean;
  streamed: {
    provider_id: string;
    model_id: string;
    text: string;
    calls: AiToolCall[];
    servers: string[] | null;
  } | null;
}

export interface Plan {
  reasoning: string;
  text: string;
  calls: AiToolCall[];
  finish: AiFinish;
}

export const MIN = 60_000;
export const HOUR = 60 * MIN;
export const DAY = 24 * HOUR;
export const CUT_SHORT = "/srv/app/conf.d/cache.conf";
export const MAINTENANCE = "/srv/app/public/maintenance.html";
export const DISK_COMMAND: Record<LocalShellKind, string> = {
  unix: "df -h /",
  git_bash: "df -h /",
  wsl: "df -h /",
  powershell: "Get-PSDrive -PSProvider FileSystem | Format-Table Name, Used, Free",
  cmd: "dir C:\\ | findstr bytes",
};

export function chunks(text: string): string[] {
  const out: string[] = [];
  for (let i = 0; i < text.length;) {
    const n = 3 + Math.floor(Math.random() * 7);
    out.push(text.slice(i, i + n));
    i += n;
  }
  return out;
}

export function lastUser(c: Conv): { text: string; index: number } {
  for (let i = c.entries.length - 1; i >= 0; i--) {
    const e = c.entries[i];
    if (e.role === "user") return { text: e.text, index: i };
  }
  return { text: "", index: -1 };
}

export function titleOf(text: string): string {
  const { attachments, typed } = parseMessage(text);
  const block = attachments[0];
  const fallback = block ? blockTitle(block) : "";
  const line =
    typed
      .split(/\r?\n/)
      .find((l) => l.trim())
      ?.trim() ?? fallback;
  return [...line].slice(0, 60).join("");
}

export function snippetAround(text: string, q: string): string {
  const flat = text.replace(/\s+/g, " ").trim();
  const at = flat.toLowerCase().indexOf(q);
  const start = Math.max(0, at - 40);
  const end = Math.min(flat.length, Math.max(at, 0) + q.length + 100);
  return `${start > 0 ? "…" : ""}${flat.slice(start, end)}${end < flat.length ? "…" : ""}`;
}

export function createAiShared(deps: AiMockDeps) {
  const flags = new Set((new URLSearchParams(location.search).get("ai") ?? "").split(",").map((x) => x.trim()));
  const zh = mockLocale() === "zh-CN";
  const tw = mockLocale() === "zh-TW";
  const ja = mockLocale() === "ja";
  const say = (en: string, zhText: string, jaText: string, twText: string) =>
    zh ? zhText : tw ? twText : ja ? jaText : en;
  const sayZh = (en: string, zhText: string, twText: string) => (zh ? zhText : tw ? twText : en);
  const convs = new Map<string, Conv>();
  const turns = new Map<string, Turn>();
  const compacting = new Set<string>();
  const replyTerminal = new Map<string, boolean>();
  const replyShell = new Map<string, string>();
  const replyServers = new Map<string, string[]>();
  const cameFrom = new Map<string, Recorded>();
  /**
   * Like Rust's `AssistantEntry.interrupted`, which the view does not carry: replies the user
   * stopped.
   */
  const interrupted = new Set<string>();
  const sides = new Map<string, { question: number; stop: () => void }>();
  const verdicts = new Map<string, AiAutoVerdict>();
  let failed = false;

  /** The failures `?ai=retry` and `?ai=offline` put before the first request that asks. */
  const failures = (): AiRetry[] => {
    if (failed) return [];
    failed = true;
    if (flags.has("retry"))
      return [{ cause: "provider", status: 529, message: "Overloaded", wait_ms: 8000, attempt: 2, attempts: 10 }];
    if (flags.has("offline"))
      return [1, 2, 4, 8].map((s) => ({
        cause: "network",
        status: null,
        message: "could not connect to the server: failed to lookup address information: Name or service not known",
        wait_ms: s * 1000,
        attempt: null,
        attempts: 10,
      }));
    return [];
  };

  let lastMs = 0;
  let seq = 0;

  const newId = (ms = Date.now()) => {
    lastMs = Math.max(ms, lastMs + 1);
    return `${lastMs.toString(16).padStart(12, "0")}-7${(++seq).toString(16).padStart(5, "0")}`;
  };
  const fail = (code: AppError["code"], detail: string, extra: Partial<AppError> = {}): never => {
    throw appError(code, detail, extra);
  };
  const delay = (ms: number) => new Promise((r) => setTimeout(r, ms));

  function need(id: string): Conv {
    return convs.get(id) ?? fail("not_found", "conversation not found");
  }

  function view(c: Conv): AiConversationView {
    const last = c.entries.reduce((m, e) => Math.max(m, e.created_at), 0);
    return { ...c.view, last_activity: Math.max(c.view.updated_at, last) };
  }

  function answered(c: Conv): Set<string> {
    return new Set(c.entries.flatMap((e) => (e.role === "tool" ? [e.tool_call_id] : [])));
  }

  function unanswered(c: Conv): AiToolCall[] {
    const done = answered(c);
    return c.entries.flatMap((e) => (e.role === "assistant" ? e.tool_calls.filter((x) => !done.has(x.id)) : []));
  }

  function store(c: Conv, entry: AiEntryView) {
    c.entries.push(entry);
    turns.get(c.view.id)?.emit({ kind: "entry", entry });
  }

  function sleep(turn: Turn, ms: number): Promise<boolean> {
    return new Promise((resolve) => {
      if (turn.ended) return resolve(false);
      const wake = () => resolve(false);
      const t = window.setTimeout(() => {
        turn.timers.delete(t);
        turn.sleepers.delete(wake);
        resolve(!turn.ended);
      }, ms);
      turn.timers.add(t);
      turn.sleepers.add(wake);
    });
  }

  const call = (name: string, args: Record<string, unknown>): AiToolCall => ({
    id: `call_${(++seq).toString(36)}`,
    name,
    arguments: JSON.stringify(args),
  });

  function openCall(c: Conv, callId: string): AiToolCall {
    const newest = [...c.entries].reverse().find((e): e is Assistant => e.role === "assistant");
    const x = newest?.tool_calls.find((y) => y.id === callId) ?? fail("not_found", "tool call not found");
    if (answered(c).has(callId)) fail("invalid_input", "the tool call already has a result", { field: "tool_call_id" });
    return x;
  }

  return {
    deps,
    flags,
    say,
    sayZh,
    convs,
    turns,
    compacting,
    replyTerminal,
    replyShell,
    replyServers,
    cameFrom,
    interrupted,
    sides,
    verdicts,
    newId,
    fail,
    failures,
    delay,
    need,
    view,
    answered,
    unanswered,
    store,
    sleep,
    call,
    openCall,
  };
}

export type AiMockCtx = ReturnType<typeof createAiShared>;
