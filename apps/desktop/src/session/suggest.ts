import type { SnippetView } from "@/ipc/types";

export interface SuggestCell {
  getChars(): string;
  getWidth(): number;
  isDim(): number;
  isFgPalette(): boolean;
  getFgColor(): number;
}

export interface SuggestLine {
  readonly isWrapped: boolean;
  readonly length: number;
  translateToString(trimRight?: boolean, startColumn?: number, endColumn?: number): string;
  getCell(x: number): SuggestCell | undefined;
}

export interface SuggestBuffer {
  readonly type: "normal" | "alternate";
  readonly baseY: number;
  readonly viewportY: number;
  readonly cursorX: number;
  readonly cursorY: number;
  getLine(y: number): SuggestLine | undefined;
}

export const HISTORY_LIMIT = 1000;
export const COMMAND_MAX_CHARS = 4096;

const PROMPT_END = /[$#%>❯]\s*$/u;
const PROMPT_IN_LINE = /^[^$#%>❯]*[$#%>❯] ?/u;
/**
 * A program asking for a secret, such as `Token> `, whose answer may be echoed: no prompt. A folder of
 * that name at the end of a path, as in PowerShell's `PS C:\token> `, is not one.
 */
const SECRET_PROMPT =
  /(?<![\\/:])(?:(?<![\p{L}\p{N}])(?:password|passphrase|passcode|pass|token|secret|otp|pin|key)|密码|密碼|口令|パスワード)\s*>\s*$/iu;

export function keepsCommand(command: string): boolean {
  return command.trim() !== "" && !/^\s/.test(command) && command.length <= COMMAND_MAX_CHARS;
}

export function withCommand(list: readonly string[], command: string): string[] {
  if (!keepsCommand(command)) return [...list];
  return [command, ...list.filter((c) => c !== command)].slice(0, HISTORY_LIMIT);
}

/** The first word of a prompt, which stays the same in prompts that change with the directory. */
function firstWord(prompt: string): string {
  return prompt.trim().split(/\s+/u)[0] ?? "";
}

/**
 * It ends with a prompt character, or it starts with the same word as the line Enter was last pressed
 * on, as oh-my-zsh's default `➜  dir git:(main) ✗ ` does. A program's question for a secret, such as
 * `Token> `, is none.
 */
export function isPrompt(prompt: string, lastWord: string | null): boolean {
  if (prompt.trim() === "" || SECRET_PROMPT.test(prompt)) return false;
  return PROMPT_END.test(prompt) || (lastWord !== null && firstWord(prompt) === lastWord);
}

function cursorLine(buf: SuggestBuffer): { first: number; cursor: number; last: number } {
  const cursor = buf.baseY + buf.cursorY;
  let first = cursor;
  while (first > 0 && buf.getLine(first)?.isWrapped) first--;
  let last = cursor;
  while (buf.getLine(last + 1)?.isWrapped) last++;
  return { first, cursor, last };
}

export function textBeforeCursor(buf: SuggestBuffer): string {
  const { first, cursor } = cursorLine(buf);
  let text = "";
  // Trimmed, as a wide character that doesn't fit and wraps leaves an empty cell behind.
  for (let y = first; y < cursor; y++) text += buf.getLine(y)?.translateToString(true) ?? "";
  return text + (buf.getLine(cursor)?.translateToString(false, 0, buf.cursorX) ?? "");
}

/** Cells drawn as a shell's own suggestion: dim (PSReadLine), or in palette colour 8 (fish, zsh-autosuggestions). */
function looksSuggested(cell: SuggestCell): boolean {
  return cell.isDim() !== 0 || (cell.isFgPalette() && cell.getFgColor() === 8);
}

/**
 * A right prompt (zsh's `RPROMPT`), set apart by spaces and ending at the right edge of the cursor's
 * row, counts as nothing.
 */
export function textAfterCursor(buf: SuggestBuffer): { text: string; suggested: boolean } {
  const { cursor, last } = cursorLine(buf);
  if (last === cursor) {
    const rest = buf.getLine(cursor)?.translateToString(false, buf.cursorX) ?? "";
    if (/^\s{2,}\S/u.test(rest) && rest.trimEnd().length >= rest.length - 2) return { text: "", suggested: false };
  }
  let text = "";
  let suggested = true;
  for (let y = cursor; y <= last; y++) {
    const line = buf.getLine(y);
    if (!line) continue;
    const from = y === cursor ? buf.cursorX : 0;
    for (let x = from; x < line.length; x++) {
      const cell = line.getCell(x);
      if (!cell || cell.getWidth() === 0) continue;
      const chars = cell.getChars();
      if (chars !== "" && chars !== " " && !looksSuggested(cell)) suggested = false;
    }
    text += line.translateToString(true, from);
  }
  text = text.trimEnd();
  return { text, suggested: text !== "" && suggested };
}

/**
 * The rest is typed, not pasted, so a command with a Tab or a line break suggests nothing: the shell would
 * complete or run it.
 */
export function suggestionFor(typed: string, history: readonly string[]): string | null {
  if (typed === "") return null;
  const hit = history.find((c) => c.length > typed.length && c.startsWith(typed) && !/[\t\r\n]/.test(c));
  return hit === undefined ? null : hit.slice(typed.length);
}

/** A word that already is a command suggests no longer name, or `ls` would suggest `lsblk`. */
export function commandNameFor(typed: string, commands: readonly string[]): string | null {
  if (typed === "" || /\s/u.test(typed)) return null;
  let best: string | null = null;
  for (const name of commands) {
    if (name === typed) return null;
    if (name.startsWith(typed) && (best === null || name.length < best.length)) best = name;
  }
  return best === null ? null : best.slice(typed.length);
}

/** The items with a text that starts with the filter, then those that contain it. */
function matches<T>(filter: string, items: readonly T[], textsOf: (item: T) => readonly string[]): T[] {
  const needle = filter.toLocaleLowerCase();
  const starts: T[] = [];
  const contains: T[] = [];
  for (const item of items) {
    const texts = textsOf(item).map((text) => text.toLocaleLowerCase());
    if (texts.some((text) => text.startsWith(needle))) starts.push(item);
    else if (texts.some((text) => text.includes(needle))) contains.push(item);
  }
  return [...starts, ...contains];
}

export function listMatches(filter: string, history: readonly string[]): string[] {
  return matches(filter, history, (c) => [c]);
}

/** A command of several lines as one, with a mark where each line ends. */
export function oneLine(command: string): string {
  return command.replace(/\s*\n\s*/g, " ⏎ ");
}

export function snippetMatches(filter: string, snippets: readonly SnippetView[]): SnippetView[] {
  return matches(filter, snippets, (x) => [x.name, x.command, ...x.tags]);
}

export function nextWord(rest: string): string {
  // A backslash stays with what it escapes, as in the rest of a file name with spaces.
  return /^\s*(?:\\.|[^\s\\]|\\$)+/u.exec(rest)?.[0] ?? rest;
}

export function eraseKeys(typed: string): string {
  return "\x7f".repeat(Array.from(typed).length);
}

export interface EnterResult {
  command: string | null;
}

/**
 * The prompt is the text before the cursor when the first key is pressed after the previous Enter; the
 * input is what follows it on the cursor's line, which survives the shell drawing the line again
 * (Ctrl+L, a Tab completion list).
 */
export class InputTracker {
  private prompt: string | null = null;
  private lastWord: string | null = null;

  reset() {
    this.prompt = null;
  }

  onInput(data: string, buf: SuggestBuffer): EnterResult {
    if (buf.type === "alternate") {
      this.prompt = null;
      return { command: null };
    }
    if (data === "\r") {
      // Reading the input first may find the prompt again on the line.
      const typed = this.typed(buf);
      const prompt = this.prompt ?? textBeforeCursor(buf);
      const atPrompt = isPrompt(prompt, this.lastWord);
      this.lastWord = firstWord(prompt) || null;
      this.prompt = null;
      return { command: atPrompt && typed !== null && keepsCommand(typed) ? typed : null };
    }
    if (data === "\x03" || data.includes("\r") || data.includes("\n")) {
      // Ctrl+C, or a paste of several lines: the shell runs them, or holds them over lines this does not follow.
      this.prompt = null;
      return { command: null };
    }
    this.prompt ??= textBeforeCursor(buf);
    return { command: null };
  }

  typed(buf: SuggestBuffer): string | null {
    const before = this.beforeCursor(buf);
    if (before === null) return null;
    const after = textAfterCursor(buf);
    return after.suggested ? before : before + after.text;
  }

  clearKeys(buf: SuggestBuffer, right: string): string {
    if (buf.type === "alternate" || this.prompt === null) return "";
    const before = this.beforeCursor(buf);
    if (before === null || !isPrompt(this.prompt, this.lastWord)) return "";
    const after = textAfterCursor(buf);
    // The shell's own suggestion goes with the input's last character; → could take it.
    if (after.suggested || after.text === "") return eraseKeys(before);
    return right.repeat(Array.from(after.text).length) + eraseKeys(before + after.text);
  }

  typedAtEnd(buf: SuggestBuffer): string | null {
    if (buf.type === "alternate" || this.prompt === null) return null;
    const before = this.beforeCursor(buf);
    if (before === null || !isPrompt(this.prompt, this.lastWord) || textAfterCursor(buf).text !== "") return null;
    return before;
  }

  /**
   * When the line does not start with the prompt taken at the first key, as when that key was typed
   * before the shell drew its prompt, the prompt is found again on the line: up to its first prompt
   * character.
   */
  private beforeCursor(buf: SuggestBuffer): string | null {
    if (this.prompt === null) return null;
    const line = textBeforeCursor(buf);
    if (this.prompt.trim() !== "" && line.startsWith(this.prompt)) return line.slice(this.prompt.length);
    const found = PROMPT_IN_LINE.exec(line)?.[0];
    if (found === undefined) return null;
    this.prompt = found;
    return line.slice(found.length);
  }
}
