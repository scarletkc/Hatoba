import type { MessageKey, Params } from "@/i18n";
import type { AiAllowance, AiFilePreview, AiPermissionMode, AiSettingsView, McpToolInfo } from "@/ipc/types";
import { CALL_MCP_TOOL, parseArgs, proxyArguments, proxyCall, shownCall, splitMcpName } from "@/lib/ai/mcpCall";
import type { CallLimit } from "./batches";
import {
  allowancePrefixes,
  commandAllowed,
  readsOnlyCommand,
  savablePrefixes,
  type ShellDialect,
} from "./rules/commandRules";
import { parseSendKey, SEND_KEY_NOTATION, showTerminalInput, type SendKey } from "./terminal/sendKeys";
export { SEND_KEYS, keySequence, parseSendKey } from "./terminal/sendKeys";
export type { SendKey } from "./terminal/sendKeys";
export { CALL_MCP_TOOL, parseArgs, proxyArguments, proxyCall, shownCall, splitMcpName };

/**
 * MCP tools are `mcp__<server>__<tool>`, called through `call_mcp_tool`, or by their own names in the
 * conversations of older versions and by a model that goes on as those do.
 */
export const READ_TERMINAL = "read_terminal";
export const RUN_COMMAND = "run_command";
export const SEND_INPUT = "send_input";
export const READ_FILE = "read_file";
export const EDIT_FILE = "edit_file";
export const WRITE_FILE = "write_file";
export const GREP = "grep";
export const GLOB = "glob";
export const WEB_SEARCH = "web_search";
export const FETCH_URL = "fetch_url";
export const READ_SKILL = "read_skill";
export const SEARCH_TOOLS = "search_tools";
export const MEMORY = "memory";

export type ToolKind =
  | "read_terminal"
  | "run_command"
  | "send_input"
  | "read_file"
  | "edit_file"
  | "write_file"
  | "grep"
  | "glob"
  | "web_search"
  | "fetch_url"
  | "read_skill"
  | "search_tools"
  | "memory"
  | "mcp"
  | "unknown";

const BUILTIN: readonly string[] = [
  READ_TERMINAL,
  RUN_COMMAND,
  SEND_INPUT,
  READ_FILE,
  EDIT_FILE,
  WRITE_FILE,
  GREP,
  GLOB,
  WEB_SEARCH,
  FETCH_URL,
  READ_SKILL,
  SEARCH_TOOLS,
  MEMORY,
];

/** A `call_mcp_tool` call is an MCP call, approved as the tool it names. */
export function toolKind(name: string): ToolKind {
  if (BUILTIN.includes(name)) return name as ToolKind;
  if (name === CALL_MCP_TOOL || /^mcp__.+__.+/.test(name)) return "mcp";
  return "unknown";
}

/** `read_terminal` and `send_input` need the tab's xterm instance, so the frontend runs them. */
export function runsInFrontend(kind: ToolKind): boolean {
  return kind === "read_terminal" || kind === "send_input";
}

export function isFileTool(kind: ToolKind): kind is "read_file" | "edit_file" | "write_file" {
  return kind === "read_file" || kind === "edit_file" || kind === "write_file";
}

export function isSearchTool(kind: ToolKind): kind is "grep" | "glob" {
  return kind === "grep" || kind === "glob";
}

export function needsSession(kind: ToolKind): boolean {
  return (
    kind === "read_terminal" ||
    kind === "send_input" ||
    kind === "run_command" ||
    isFileTool(kind) ||
    isSearchTool(kind)
  );
}

/** `native`: web searches go to the chat provider's own search, which takes no such limit. */
export function limitOf(kind: ToolKind, native = false): CallLimit | null {
  if (kind === "run_command" || isFileTool(kind) || isSearchTool(kind)) return "channel";
  return kind === "web_search" && !native ? "search" : null;
}

export function searchesNatively(settings: AiSettingsView | null): boolean {
  return !!settings && settings.search_provider_id === null && settings.native_search;
}

export function concurrencySafe(
  kind: ToolKind,
  args: Record<string, unknown>,
  dialect: ShellDialect = "posix",
): boolean {
  switch (kind) {
    case "read_terminal":
    case "read_file":
    case "grep":
    case "glob":
    case "web_search":
    case "fetch_url":
    case "read_skill":
    case "search_tools":
      return true;
    case "run_command":
      return readsOnlyCommand(str(args.command), dialect, str(args.workdir));
    default:
      return false;
  }
}

/** Unknown tools never run, so never ask. */
export function needsApproval(kind: ToolKind, mode: AiPermissionMode): boolean {
  if (mode === "bypass") return false;
  return (
    kind === "run_command" ||
    kind === "send_input" ||
    kind === "edit_file" ||
    kind === "write_file" ||
    kind === "fetch_url" ||
    kind === "mcp"
  );
}

export const MODE_ICON: Record<AiPermissionMode, string> = {
  manual: "shield-check",
  auto: "robot",
  bypass: "lightning",
};

const STRICTNESS: readonly AiPermissionMode[] = ["manual", "auto", "bypass"];

/**
 * The turn's requests named the mode it `started` in, so a switch to a less strict mode waits for the next
 * message, while a switch to a stricter one applies to the turn's next call.
 */
export function callMode(started: AiPermissionMode, now: AiPermissionMode): AiPermissionMode {
  return STRICTNESS[Math.min(STRICTNESS.indexOf(started), STRICTNESS.indexOf(now))] ?? "manual";
}

export interface AskInput {
  kind: ToolKind;
  mode: AiPermissionMode;
  allowed: boolean;
  mcp?: McpToolInfo | null;
}

/**
 * An approval the user chose wins, also over an MCP server's Always ask, since the user chose it on a card
 * of this very tool. An MCP call whose tool `mcp_tool_info` cannot name asks in every mode: nothing says
 * which server it would reach.
 */
export function mustAsk({ kind, mode, allowed, mcp }: AskInput): boolean {
  if (allowed) return false;
  if (kind !== "mcp") return needsApproval(kind, mode);
  if (!mcp) return true;
  return mode === "bypass" ? mcp.always_ask : !mcp.tool.always_allow;
}

/**
 * An MCP call's tool is kept by its server and the server's own tool name: the name the model calls depends
 * on the servers a request offered, so it can mean another server later.
 */
export type Scope =
  | { kind: "command"; prefixes: string[]; savable: boolean }
  | { kind: "domain"; domain: string }
  | { kind: "tool"; tool: ToolKind }
  | { kind: "mcp"; key: string };

export interface HostRef {
  host_id: string | null;
  target: string | null;
}

export function onHost(a: AiAllowance, host: HostRef | null): boolean {
  if (!host) return false;
  return host.host_id !== null ? a.host_id === host.host_id : a.host_id === null && a.target === host.target;
}

const str = (v: unknown) => (typeof v === "string" ? v : "");

export function urlDomain(url: string): string | null {
  try {
    const u = new URL(url.trim());
    return (u.protocol === "http:" || u.protocol === "https:") && u.hostname ? u.hostname.toLowerCase() : null;
  } catch {
    return null;
  }
}

export function allowanceScope(
  kind: ToolKind,
  args: Record<string, unknown>,
  mcp: McpToolInfo | null | undefined,
  dialect: ShellDialect = "posix",
): Scope | null {
  switch (kind) {
    case "run_command": {
      const prefixes = allowancePrefixes(str(args.command), dialect, str(args.workdir));
      return prefixes ? { kind: "command", prefixes, savable: savablePrefixes(prefixes) } : null;
    }
    case "fetch_url": {
      const domain = urlDomain(str(args.url));
      return domain ? { kind: "domain", domain } : null;
    }
    case "edit_file":
    case "write_file":
    case "send_input":
      return { kind: "tool", tool: kind };
    case "mcp":
      return mcp ? { kind: "mcp", key: `mcp:${mcp.server_id}:${mcp.tool.tool}` } : null;
    default:
      return null;
  }
}

export function grantKeys(scope: Scope): string[] {
  switch (scope.kind) {
    case "command":
      return scope.prefixes.map((p) => `run_command:${p}`);
    case "domain":
      return [`fetch_url:${scope.domain}`];
    case "tool":
      return [scope.tool];
    case "mcp":
      return [scope.key];
  }
}

/** An MCP tool's Always allow is its server's setting, not one of these. */
export function savedFor(scope: Scope, host: HostRef | null): AiAllowance[] {
  switch (scope.kind) {
    case "command":
      return host && scope.savable ? scope.prefixes.map((value) => ({ kind: "command", ...host, value })) : [];
    case "tool":
      return host ? [{ kind: "tool", ...host, value: scope.tool }] : [];
    case "domain":
      return [{ kind: "domain", host_id: null, target: null, value: scope.domain }];
    case "mcp":
      return [];
  }
}

/** An MCP tool's Always allow is in `mcp`, and `mustAsk` reads it. */
export function callAllowed(
  kind: ToolKind,
  args: Record<string, unknown>,
  mcp: McpToolInfo | null | undefined,
  grants: readonly string[],
  saved: readonly AiAllowance[],
  host: HostRef | null,
  dialect: ShellDialect = "posix",
): boolean {
  switch (kind) {
    case "run_command": {
      const here = grants.flatMap((g) => (g.startsWith("run_command:") ? [g.slice("run_command:".length)] : []));
      const device = saved.filter((a) => a.kind === "command" && onHost(a, host)).map((a) => a.value);
      return commandAllowed(str(args.command), [...here, ...device], dialect, str(args.workdir));
    }
    case "fetch_url": {
      const domain = urlDomain(str(args.url));
      return (
        !!domain &&
        (grants.includes(`fetch_url:${domain}`) || saved.some((a) => a.kind === "domain" && a.value === domain))
      );
    }
    case "edit_file":
    case "write_file":
    case "send_input":
      return grants.includes(kind) || saved.some((a) => a.kind === "tool" && a.value === kind && onHost(a, host));
    case "mcp":
      return !!mcp && grants.includes(`mcp:${mcp.server_id}:${mcp.tool.tool}`);
    default:
      return false;
  }
}

/** None when it carries a refusal, so no path grants a tool from a card that showed no change. */
export function allowanceOf(decision: {
  allow?: "conversation" | "always";
  refusal?: string;
}): "conversation" | "always" | undefined {
  return decision.refusal === undefined ? decision.allow : undefined;
}

export function mcpOffResult(serverName: string): string {
  return `The MCP server "${serverName}" was switched off for this conversation, so the tool did not run.`;
}

const TOOL_LABEL: Record<Exclude<ToolKind, "mcp" | "unknown">, MessageKey> = {
  read_terminal: "ai.tool.read_terminal",
  run_command: "ai.tool.run_command",
  send_input: "ai.tool.send_input",
  read_file: "ai.tool.read_file",
  edit_file: "ai.tool.edit_file",
  write_file: "ai.tool.write_file",
  grep: "ai.tool.grep",
  glob: "ai.tool.glob",
  web_search: "ai.tool.web_search",
  fetch_url: "ai.tool.fetch_url",
  read_skill: "ai.tool.read_skill",
  search_tools: "ai.tool.search_tools",
  memory: "ai.tool.memory",
};

/** A `call_mcp_tool` call shows as the tool it names: pass it through `shownCall` first. */
export function toolLabel(t: (key: MessageKey, params?: Params) => string, name: string, json?: string): string {
  const kind = toolKind(name);
  if (name === CALL_MCP_TOOL) return name;
  if (kind === "memory" && json !== undefined) {
    const action = parseArgs(json)?.action;
    if (action === "save") return t("ai.tool.memory.save");
    if (action === "read") return t("ai.tool.memory.read");
    if (action === "edit") return t("ai.tool.memory.edit");
    if (action === "delete") return t("ai.tool.memory.delete");
  }
  if (kind === "mcp") {
    const [server, tool] = splitMcpName(name) ?? ["", name];
    return t("ai.tool.mcp", { server, tool });
  }
  return kind === "unknown" ? name : t(TOOL_LABEL[kind]);
}

export type Parsed<T> = { ok: true; value: T } | { ok: false; error: string };

export function callFileChange(name: string, json: string): AiFilePreview | null {
  const kind = toolKind(name);
  if (kind !== "edit_file" && kind !== "write_file") return null;
  const args = parseArgs(json);
  if (!args) return null;
  const text = (v: unknown) => (typeof v === "string" ? v : "");
  // Whether write_file created the file is not in its arguments, so the content shows as added, without "new file".
  const [before, after] =
    kind === "edit_file" ? [text(args.old_string), text(args.new_string)] : ["", text(args.content)];
  return { path: text(args.path), before, after, error: null, crlf: false };
}

function intArg(v: unknown, fallback: number, min: number, max: number): number | null {
  if (v === undefined || v === null || v === "") return fallback;
  const n = typeof v === "number" ? v : typeof v === "string" && v.trim() !== "" ? Number(v) : NaN;
  if (!Number.isFinite(n)) return null;
  return Math.min(max, Math.max(min, Math.floor(n)));
}

export const READ_TERMINAL_MAX_LINES = 1000;

export interface ReadTerminalArgs {
  lines: number | null;
  waitSeconds: number;
}

export function parseReadTerminal(json: string): Parsed<ReadTerminalArgs> {
  const args = parseArgs(json);
  if (!args) return { ok: false, error: "The arguments are not a JSON object." };
  const waitSeconds = intArg(args.wait_seconds, 0, 0, SEND_INPUT_MAX_WAIT);
  if (waitSeconds === null) return { ok: false, error: '"wait_seconds" must be an integer.' };
  if (args.lines === undefined || args.lines === null || args.lines === "")
    return { ok: true, value: { lines: null, waitSeconds } };
  const lines = intArg(args.lines, 1, 1, READ_TERMINAL_MAX_LINES);
  if (lines === null) return { ok: false, error: '"lines" must be an integer.' };
  return { ok: true, value: { lines, waitSeconds } };
}

export const SEND_INPUT_DEFAULT_WAIT = 10;
export const SEND_INPUT_MAX_WAIT = 120;

export interface SendInputArgs {
  text: string;
  keys: SendKey[];
  waitSeconds: number;
}

export function parseSendInput(json: string): Parsed<SendInputArgs> {
  const args = parseArgs(json);
  if (!args) return { ok: false, error: "The arguments are not a JSON object." };
  if (args.text !== undefined && args.text !== null && typeof args.text !== "string")
    return { ok: false, error: '"text" must be a string.' };
  const text = typeof args.text === "string" ? args.text : "";
  const keys: SendKey[] = [];
  if (args.key !== undefined && args.key !== null && args.key !== "") {
    const key = parseSendKey(args.key);
    if (key === null)
      return { ok: false, error: `Unsupported key ${JSON.stringify(args.key)}. A key is ${SEND_KEY_NOTATION}.` };
    keys.push(key);
  }
  if (args.keys !== undefined && args.keys !== null) {
    if (!Array.isArray(args.keys)) return { ok: false, error: '"keys" must be an array.' };
    for (const value of args.keys) {
      const key = parseSendKey(value);
      if (key === null)
        return { ok: false, error: `Unsupported key ${JSON.stringify(value)}. A key is ${SEND_KEY_NOTATION}.` };
      keys.push(key);
    }
  }
  if (!text && !keys.length)
    return {
      ok: false,
      error:
        'Nothing to send: give "text", "keys", or both. To wait for more output, call read_terminal with wait_seconds.',
    };
  const waitSeconds = intArg(args.wait_seconds, SEND_INPUT_DEFAULT_WAIT, 1, SEND_INPUT_MAX_WAIT);
  if (waitSeconds === null) return { ok: false, error: '"wait_seconds" must be an integer.' };
  return { ok: true, value: { text, keys, waitSeconds } };
}

export function callSummary(name: string, json: string): string {
  const args = parseArgs(json) ?? {};
  const str = (v: unknown) => (typeof v === "string" ? v : v === undefined || v === null ? "" : JSON.stringify(v));
  switch (toolKind(name)) {
    case "run_command":
      return firstLine(str(args.command));
    case "send_input":
      return [
        showTerminalInput(str(args.text)).replace(/\n/g, "⏎"),
        ...[args.key, ...(Array.isArray(args.keys) ? args.keys : [])].filter(Boolean).map((k) => `[${str(k)}]`),
      ]
        .filter(Boolean)
        .join(" ");
    case "web_search":
      return str(args.query);
    case "fetch_url":
      return str(args.url);
    case "read_skill":
      return [str(args.name), str(args.path)].filter(Boolean).join(" / ");
    case "search_tools":
      return str(args.query);
    case "memory":
      return str(args.name);
    case "read_file":
      return args.offset !== undefined && args.offset !== null
        ? `${str(args.path)}:${str(args.offset)}`
        : str(args.path);
    case "edit_file":
    case "write_file":
      return firstLine(str(args.path));
    case "grep":
      return [str(args.pattern), str(args.path), str(args.glob)].filter(Boolean).join(" · ");
    case "glob":
      return [str(args.pattern), str(args.path)].filter(Boolean).join(" · ");
    case "read_terminal":
      return args.lines !== undefined ? str(args.lines) : "";
    default: {
      const text = json.trim();
      return text === "{}" ? "" : firstLine(text);
    }
  }
}

function firstLine(s: string): string {
  const lines = s.split(/\r?\n/);
  return lines.length > 1 ? `${lines[0]} …` : lines[0];
}

const HIDDEN = /[\u0000-\u0009\u000b-\u001f\u007f-\u009f\u061c\u200b-\u200f\u202a-\u202e\u2060-\u2069\ufeff]/g;

const SHOWN: Record<string, string> = { "\t": "\\t", "\r": "\\r" };

export interface ShownText {
  lines: string[];
  escaped: boolean;
}

/**
 * The input of a call for the approval card, where nothing may hide: a tab, a carriage return or an
 * escape sequence typed into the shell, or a bidirectional override that shows the text in another
 * order than it runs, each shows as an escape (`\t`, `\r`, `\x1b`, `\u{202e}`), as command lines do in
 * Settings → AI (`formatCommandLine`).
 */
export function shownText(text: string): ShownText {
  let escaped = false;
  const shown = text.replace(HIDDEN, (c) => {
    escaped = true;
    const code = c.charCodeAt(0);
    return SHOWN[c] ?? (code <= 0xff ? `\\x${code.toString(16).padStart(2, "0")}` : `\\u{${code.toString(16)}}`);
  });
  return { lines: shown.split("\n"), escaped };
}

export function prettyArgs(json: string): string {
  try {
    return JSON.stringify(JSON.parse(json), null, 2);
  } catch {
    return json;
  }
}

export function exitStatusOf(content: string): number | null {
  const m = /exit (?:status|code)\s*[:=]?\s*(-?\d+)/i.exec(content.slice(0, 400));
  return m ? Number(m[1]) : null;
}
