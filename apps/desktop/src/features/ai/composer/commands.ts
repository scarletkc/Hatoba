import type { MessageKey } from "@/i18n";
import type { AiHostEntry, AiSkillCommand, McpPromptView, McpResourceView } from "@/ipc/types";

/** Named as Claude Code names the same features. */
export type BuiltinName = "btw" | "clear" | "compact" | "mcp" | "memory" | "model";

export interface BuiltinCommand {
  name: BuiltinName;
  aliases: readonly string[];
  args: MessageKey | null;
  argsRequired: boolean;
  description: MessageKey;
}

export const BUILTINS: readonly BuiltinCommand[] = [
  { name: "btw", aliases: [], args: "ai.cmd.btw.args", argsRequired: true, description: "ai.cmd.btw" },
  { name: "clear", aliases: ["new", "reset"], args: null, argsRequired: false, description: "ai.cmd.clear" },
  { name: "compact", aliases: [], args: "ai.cmd.compact.args", argsRequired: false, description: "ai.cmd.compact" },
  { name: "mcp", aliases: [], args: null, argsRequired: false, description: "ai.cmd.mcp" },
  { name: "memory", aliases: [], args: null, argsRequired: false, description: "ai.cmd.memory" },
  { name: "model", aliases: [], args: null, argsRequired: false, description: "ai.cmd.model" },
];

export function findBuiltin(name: string): BuiltinCommand | undefined {
  return BUILTINS.find((c) => c.name === name || c.aliases.includes(name));
}

export interface Trigger {
  sign: "/" | "@";
  start: number;
  end: number;
  query: string;
  quoted: boolean;
}

/**
 * A selection, as a caret that is not collapsed, opens nothing. A command's query is its whole word,
 * wherever the caret is in it, so that Enter runs the command the word names.
 */
export function triggerAt(text: string, caret: number, selectionEnd: number = caret): Trigger | null {
  if (caret !== selectionEnd) return null;
  const before = text.slice(0, caret);
  if (before.startsWith("/") && !/\s/.test(before)) {
    const word = /^\/\S*/.exec(text)![0];
    return { sign: "/", start: 0, end: word.length, query: word.slice(1), quoted: false };
  }
  const quoted = /(?:^|\s)@"([^"]*)$/.exec(before);
  if (quoted) return { sign: "@", start: caret - quoted[1].length - 2, end: caret, query: quoted[1], quoted: true };
  const plain = /(?:^|\s)@([^\s"]*)$/.exec(before);
  if (plain) return { sign: "@", start: caret - plain[1].length - 1, end: caret, query: plain[1], quoted: false };
  return null;
}

export function leadingCommand(text: string): { name: string; args: string } | null {
  const m = /^\/([^\s/]+)(?:\s+([\s\S]*))?$/.exec(text.trim());
  return m ? { name: m[1], args: (m[2] ?? "").trim() } : null;
}

/** After `/` alone the caret stays on the command's word, so the menu opens on it. */
export function commandDraft(draft: string, name: string | null): { text: string; caret: number } {
  const rest = (leadingCommand(draft)?.args ?? draft).trimStart();
  if (name === null) return { text: rest ? `/ ${rest}` : "/", caret: 1 };
  const head = `/${name} `;
  return { text: head + rest, caret: head.length };
}

/**
 * A word in double quotes may hold spaces, and the last argument takes the rest of the text as it was
 * written.
 */
export function promptArguments(args: string, names: readonly string[]): { name: string; value: string }[] {
  const out: { name: string; value: string }[] = [];
  let rest = args.trim();
  for (let i = 0; i < names.length && rest; i++) {
    if (i === names.length - 1) {
      const whole = /^"([^"]*)"$/.exec(rest);
      out.push({ name: names[i], value: whole ? whole[1] : rest });
      break;
    }
    const m = /^"([^"]*)"\s*|^(\S+)\s*/.exec(rest)!;
    out.push({ name: names[i], value: m[1] ?? m[2] });
    rest = rest.slice(m[0].length);
  }
  return out;
}

const SKILL_PLACEHOLDER = /(\\?)\$(?:ARGUMENTS(?:\[(\d+)\]|(?![A-Za-z0-9_]))|(\d+)(?![A-Za-z0-9_]))/g;

/**
 * Splits skill command arguments with shell-style quoting: single quotes keep everything literal,
 * double quotes keep spaces and allow `\"` and `\\`, and a backslash outside quotes escapes the
 * next character. Adjacent segments join into one argument, and an empty quoted string stays as `""`.
 */
export function splitSkillArguments(args: string): string[] {
  const out: string[] = [];
  let current = "";
  let inToken = false;
  let quote: "'" | '"' | null = null;
  for (let i = 0; i < args.length; i++) {
    const ch = args[i];
    if (quote === "'") {
      if (ch === "'") quote = null;
      else current += ch;
      continue;
    }
    if (quote === '"') {
      if (ch === '"') {
        quote = null;
      } else if (ch === "\\" && i + 1 < args.length && (args[i + 1] === '"' || args[i + 1] === "\\")) {
        current += args[++i];
      } else {
        current += ch;
      }
      continue;
    }
    if (/\s/.test(ch)) {
      if (inToken) {
        out.push(current);
        current = "";
        inToken = false;
      }
      continue;
    }
    inToken = true;
    if (ch === "'" || ch === '"') {
      quote = ch;
    } else if (ch === "\\" && i + 1 < args.length) {
      current += args[++i];
    } else {
      current += ch;
    }
  }
  if (inToken) out.push(current);
  return out;
}

/**
 * Fills `$ARGUMENTS`, `$ARGUMENTS[N]` and `$N` placeholders in a skill's `SKILL.md` from the text
 * after `/<name>`, matching Claude Code's skill argument rules. Single-pass so argument values are
 * never expanded again; `\$` keeps a placeholder's `$` literal; when text is present and no
 * placeholder receives it, appends `ARGUMENTS: <text>`.
 */
export function expandSkillArguments(text: string, args: string): string {
  const raw = args.trim();
  const parts = raw ? splitSkillArguments(raw) : [];
  let used = false;
  const expanded = text.replace(
    SKILL_PLACEHOLDER,
    (match, escape: string, bracketIdx: string | undefined, shortIdx: string | undefined) => {
      if (escape) return match.slice(1);
      const indexText = bracketIdx ?? shortIdx;
      if (indexText !== undefined) {
        const index = Number(indexText);
        if (index < parts.length) {
          used = true;
          return parts[index];
        }
        return match;
      }
      if (raw) used = true;
      return raw;
    },
  );
  if (raw && !used) {
    const base = expanded.trimEnd();
    return base ? `${base}\n\nARGUMENTS: ${raw}` : `ARGUMENTS: ${raw}`;
  }
  return expanded;
}

export function mentionText(target: string): string {
  return /[\s"]/.test(target) ? `@"${target.replace(/"/g, "")}" ` : `@${target} `;
}

export function replaceTrigger(text: string, trigger: Trigger, insert: string): { text: string; caret: number } {
  const after = text.slice(trigger.end);
  // A quoted mention runs to its closing quote when no space comes before it, an unclosed one to the next space.
  const closed = trigger.quoted ? /^[^"\s]*"/.exec(after) : null;
  const word = closed ? closed[0] : /^\S*/.exec(after)![0];
  let rest = after.slice(word.length);
  if (insert.endsWith(" ") && rest.startsWith(" ")) rest = rest.slice(1);
  return { text: text.slice(0, trigger.start) + insert + rest, caret: trigger.start + insert.length };
}

export interface PromptCommand {
  serverId: string;
  server: string;
  prompt: McpPromptView;
  command: string;
}

/** The longest MCP tool name both protocols accept, which prompt commands keep to as well. */
const MAX_NAME = 64;

const cleanName = (part: string) => part.trim().replace(/[^A-Za-z0-9_-]/gu, "_");

/** Named as Rust's `tool_names` names MCP tools. */
export function commandNames(servers: readonly (readonly [string, readonly string[]])[]): string[][] {
  const bases = servers.map(([server, names]) =>
    names.map((name) => `mcp__${cleanName(server)}__${cleanName(name)}`.slice(0, MAX_NAME)),
  );
  const unsuffixed = new Set(bases.flat());
  const taken = new Set<string>();
  return bases.map((list) =>
    list.map((base) => {
      let name = base;
      for (let n = 2; taken.has(name); n++) {
        const suffix = `_${n}`;
        const candidate = base.slice(0, MAX_NAME - suffix.length) + suffix;
        if (!unsuffixed.has(candidate) && !taken.has(candidate)) name = candidate;
      }
      taken.add(name);
      return name;
    }),
  );
}

export type CommandItem =
  | { kind: "builtin"; name: string; command: BuiltinCommand }
  | { kind: "skill"; name: string; skill: AiSkillCommand }
  | { kind: "prompt"; name: string; prompt: PromptCommand };

function rank(name: string, q: string): number | null {
  const n = name.toLowerCase();
  if (n.startsWith(q)) return 0;
  return n.includes(q) ? 1 : null;
}

export function commandItems(
  query: string,
  skills: readonly AiSkillCommand[],
  prompts: readonly PromptCommand[],
): CommandItem[] {
  const q = query.toLowerCase();
  const items: { item: CommandItem; rank: number; group: number }[] = [];
  for (const command of BUILTINS) {
    const r = Math.min(...[command.name, ...command.aliases].map((n) => rank(n, q) ?? Infinity));
    if (r !== Infinity) items.push({ item: { kind: "builtin", name: command.name, command }, rank: r, group: 0 });
  }
  for (const skill of skills) {
    // A skill named like a built-in command is run by the built-in, so the menu leaves it out.
    if (findBuiltin(skill.name)) continue;
    const r = rank(skill.name, q);
    if (r !== null) items.push({ item: { kind: "skill", name: skill.name, skill }, rank: r, group: 1 });
  }
  for (const prompt of prompts) {
    const r = Math.min(rank(prompt.command, q) ?? Infinity, rank(prompt.prompt.name, q) ?? Infinity);
    if (r !== Infinity) items.push({ item: { kind: "prompt", name: prompt.command, prompt }, rank: r, group: 2 });
  }
  return items.sort((a, b) => a.rank - b.rank || a.group - b.group).map((x) => x.item);
}

export function runsAtOnce(item: CommandItem): boolean {
  if (item.kind === "builtin") return !item.command.argsRequired;
  if (item.kind === "prompt") return !item.prompt.prompt.arguments.some((a) => a.required);
  return true;
}

/** A path without `/` lists the home directory too, which the host's scripts take relative paths from. */
export function splitPath(query: string): { dir: string; leaf: string } {
  const at = query.lastIndexOf("/");
  if (at < 0) return { dir: "", leaf: query };
  return { dir: query.slice(0, at + 1), leaf: query.slice(at + 1) };
}

export function listPath(dir: string): string {
  return dir === "" ? "~" : dir;
}

export function pathItems(entries: readonly AiHostEntry[], leaf: string): AiHostEntry[] {
  const q = leaf.toLowerCase();
  const shown = entries.filter((e) => leaf.startsWith(".") || !e.name.startsWith("."));
  const starts = shown.filter((e) => e.name.toLowerCase().startsWith(q));
  const contains = q
    ? shown.filter((e) => !e.name.toLowerCase().startsWith(q) && e.name.toLowerCase().includes(q))
    : [];
  return [...starts, ...contains];
}

export interface ResourceItem {
  serverId: string;
  server: string;
  resource: McpResourceView;
}

/** As Claude Code writes it. */
export function resourceTarget(r: ResourceItem): string {
  return `${r.server}:${r.resource.uri}`;
}

export function resourceItems(resources: readonly ResourceItem[], query: string): ResourceItem[] {
  const q = query.toLowerCase();
  return resources.filter((r) =>
    [resourceTarget(r), r.resource.name, r.resource.title ?? ""].some((s) => s.toLowerCase().includes(q)),
  );
}

export function listingText(entries: readonly AiHostEntry[]): string {
  return entries.map((e) => (e.dir ? `${e.name}/` : e.name)).join("\n");
}
