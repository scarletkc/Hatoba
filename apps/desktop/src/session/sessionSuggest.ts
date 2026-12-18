import type { Terminal } from "@xterm/xterm";
import { useVaultData } from "@/app/data";
import { api, toAppError } from "@/ipc/api";
import {
  addToHistory,
  dropServerLists,
  dropTabHistory,
  historyOf,
  listedHistory,
  onHistoryChange,
  removeFromHistory,
  serverListsOf,
  setServerLists,
  type HistoryOwner,
} from "./history";
import { getInfo, patchInfo } from "./info";
import { PathLister } from "./pathSuggest";
import { InputTracker, commandNameFor, nextWord, suggestionFor } from "./suggest";
import { useTermSettings } from "./theme";

export interface Suggestion {
  rest: string;
  x: number;
  y: number;
}

export interface CellBox {
  left: number;
  top: number;
  width: number;
  height: number;
  screenRight: number;
}

export interface SuggestHost {
  readonly tabId: string;
  readonly term: Terminal;
  history(): HistoryOwner;
  isConnected(): boolean;
  isOpened(): boolean;
  isDisposed(): boolean;
  isActive?(): boolean;
  isSsh(): boolean;
  sessionId(): string | null;
  write(data: string): void;
}

/**
 * The two-cell ranges of xterm's Unicode 6 width table (`UnicodeV6.ts`), which the terminal uses
 * because no other Unicode version is loaded. U+303F and the combining marks U+302A-302F and
 * U+3099-309A sit inside U+2E80-A4CF but are not wide.
 */
const WIDE_V6: ReadonlyArray<readonly [number, number]> = [
  [0x1100, 0x115f],
  [0x2329, 0x232a],
  [0x2e80, 0x3029],
  [0x3030, 0x303e],
  [0x3040, 0x3098],
  [0x309b, 0xa4cf],
  [0xac00, 0xd7a3],
  [0xf900, 0xfaff],
  [0xfe10, 0xfe19],
  [0xfe30, 0xfe6f],
  [0xff00, 0xff60],
  [0xffe0, 0xffe6],
];

/**
 * Cells the terminal will give the text, or null when that is not certain before the echo: any
 * character but printable ASCII and the wide ranges above, such as emoji, combining marks, joiners
 * and variation selectors.
 */
export function certainCellWidth(text: string): number | null {
  let width = 0;
  for (const ch of text) {
    const code = ch.codePointAt(0)!;
    if (code >= 0x20 && code < 0x7f) width += 1;
    else if (WIDE_V6.some(([from, to]) => code >= from && code <= to)) width += 2;
    else return null;
  }
  return width;
}

interface PendingEcho {
  baseTyped: string;
  pending: string;
  suggestion: Suggestion;
}

export class SessionSuggestions {
  private readonly tracker = new InputTracker();
  current: Suggestion | null = null;
  private readonly listeners = new Set<() => void>();
  private frame = 0;
  private composing = false;
  /** Input went to the shell and its echo has not come back: the screen does not show it yet. */
  private awaitingEcho = false;
  /** Remaining ghost text kept drawn shifted right while a matching typed prefix echoes. */
  private pendingEcho: PendingEcho | null = null;
  /** → or End pressed on that ghost: it is accepted once the echo lands where the ghost is drawn. */
  private acceptOnEcho: "rest" | "word" | null = null;
  private readonly stopHistory: () => void;
  private readonly stopSettings: () => void;
  private asksServer = true;
  /** The server names a system that is not asked, through SFTP neither. */
  private otherSystem = false;
  /** Connection waiting for first use before requesting server lists and the OS check. */
  private serverListsPending: string | null = null;
  private readonly paths = new PathLister(() => this.schedule());

  constructor(private readonly host: SuggestHost) {
    this.stopHistory = onHistoryChange(() => this.schedule());
    this.stopSettings = useTermSettings.subscribe((st, prev) => {
      if (st.settings.suggest_commands && !prev.settings.suggest_commands) this.ensureServerLists();
    });
  }

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };

  /** The same list until it changes. */
  commandHistory = (): readonly string[] => listedHistory(this.host.tabId, this.host.history());

  onComposition = (e: CompositionEvent) => {
    this.composing = e.type === "compositionstart";
    if (this.composing) {
      this.dropPendingEcho();
      this.setCurrent(null);
    }
    this.schedule();
  };

  resetPrompt() {
    this.tracker.reset();
    this.dropPendingEcho();
    this.awaitingEcho = false;
    this.setCurrent(null);
  }

  onConnected(sid: string) {
    historyOf(this.host.history()); // Read before the first suggestion is needed.
    // The previous connection's: the host may since name another server.
    dropServerLists(this.host.tabId);
    this.paths.connected(null);
    this.serverListsPending = sid;
    if (useTermSettings.getState().settings.suggest_commands) this.ensureServerLists();
  }

  onWriteParsed() {
    if (this.pendingEcho) {
      const { baseTyped, pending, suggestion } = this.pendingEcho;
      const buf = this.host.term.buffer.active;
      const eligible =
        this.host.isConnected() &&
        !this.composing &&
        useTermSettings.getState().settings.suggest_commands &&
        buf.type === "normal" &&
        buf.viewportY === buf.baseY;
      const typed = eligible ? this.tracker.typedAtEnd(buf) : null;
      if (typed !== null && typed.startsWith(baseTyped) && buf.cursorY === suggestion.y) {
        const echoed = typed.slice(baseTyped.length);
        if (echoed === pending && buf.cursorX === suggestion.x) {
          // Real echo matched the optimistic prefix: commit and allow accepting.
          const accept = this.acceptOnEcho;
          this.dropPendingEcho();
          this.awaitingEcho = false;
          if (accept) this.host.write(accept === "word" ? nextWord(suggestion.rest) : suggestion.rest);
          this.schedule();
          return;
        }
        if (echoed.length > 0 && echoed.length < pending.length && pending.startsWith(echoed)) {
          const remaining = pending.slice(echoed.length);
          if (buf.cursorX + certainCellWidth(remaining)! === suggestion.x) {
            this.pendingEcho = { baseTyped: typed, pending: remaining, suggestion };
            this.schedule();
            return;
          }
        }
      }
      // Echo diverged from the optimistic prefix: clear stale ghost before recomputing.
      this.dropPendingEcho();
      this.setCurrent(null);
    }
    this.awaitingEcho = false;
    this.schedule();
  }

  onInput(data: string) {
    const { command } = this.tracker.onInput(data, this.host.term.buffer.active);
    if (command !== null) addToHistory(this.host.history(), command);
  }

  afterInputSent(data: string) {
    // Until the shell echoes the input, a suggestion read from the screen would be stale: another → would
    // type the same rest again. Keep a matching typed prefix drawn shifted right, but accept only once echoed.
    this.awaitingEcho = true;
    const optimistic = this.advanceGhost(data);
    this.acceptOnEcho = null;
    if (optimistic) {
      this.pendingEcho = optimistic;
      this.setCurrent(optimistic.suggestion);
    } else {
      this.dropPendingEcho();
      this.setCurrent(null);
    }
    this.schedule();
  }

  private setCurrent(next: Suggestion | null) {
    const now = this.current;
    if (next?.rest === now?.rest && next?.x === now?.x && next?.y === now?.y) return;
    this.current = next;
    this.listeners.forEach((listener) => listener());
  }

  private dropPendingEcho() {
    this.pendingEcho = null;
    this.acceptOnEcho = null;
  }

  private advanceGhost(data: string): PendingEcho | null {
    const shown = this.current;
    if (!shown || this.composing || !useTermSettings.getState().settings.suggest_commands) return null;
    const width = certainCellWidth(data);
    if (!width) return null;
    if (!shown.rest.startsWith(data) || data.length >= shown.rest.length) return null;

    let baseTyped: string;
    let pending: string;
    if (this.pendingEcho) {
      baseTyped = this.pendingEcho.baseTyped;
      pending = this.pendingEcho.pending + data;
    } else {
      const buf = this.host.term.buffer.active;
      if (buf.type === "alternate" || buf.viewportY !== buf.baseY) return null;
      if (buf.cursorX !== shown.x || buf.cursorY !== shown.y) return null;
      const typed = this.tracker.typedAtEnd(buf);
      if (!typed) return null;
      baseTyped = typed;
      pending = data;
    }

    const nextX = shown.x + width;
    if (this.host.term.cols > 0 && nextX >= this.host.term.cols) return null;
    return {
      baseTyped,
      pending,
      suggestion: { rest: shown.rest.slice(data.length), x: nextX, y: shown.y },
    };
  }

  private isActive(): boolean {
    return this.host.isActive ? this.host.isActive() : true;
  }

  onActiveChange(active: boolean) {
    if (active) {
      this.schedule();
    } else {
      cancelAnimationFrame(this.frame);
      this.frame = 0;
      if (!this.acceptOnEcho) this.dropPendingEcho();
    }
  }

  schedule() {
    if (this.host.isDisposed() || !this.isActive() || this.frame) return;
    this.frame = requestAnimationFrame(() => {
      this.frame = 0;
      this.setCurrent(this.compute());
    });
  }

  private ensureServerLists() {
    const sid = this.serverListsPending;
    if (!sid || this.host.isDisposed()) return;
    if (!this.host.isConnected() || sid !== this.host.sessionId()) {
      this.serverListsPending = null;
      return;
    }
    this.serverListsPending = null;
    if (!this.host.isSsh() || this.otherSystem) return;
    if (!this.asksServer) {
      this.paths.connected(sid);
      return;
    }
    // The answer tells whether the server is one to list paths on as well.
    api.ssh_suggestions(sid).then(
      (lists) => {
        if (this.host.isDisposed() || sid !== this.host.sessionId()) return;
        if (lists) {
          this.paths.connected(sid);
          setServerLists(this.host.tabId, lists);
        } else {
          this.otherSystem = true;
        }
      },
      (e: unknown) => {
        if (this.host.isDisposed() || sid !== this.host.sessionId()) return;
        // A refusal stays for the tab; a timeout or a lost connection says nothing about the next connection.
        if (toAppError(e).ssh_kind === "channel") this.asksServer = false;
        this.paths.connected(sid);
        this.schedule();
      },
    );
  }

  private compute(): Suggestion | null {
    if (
      this.host.isDisposed() ||
      !this.isActive() ||
      !this.host.isOpened() ||
      !this.host.isConnected() ||
      this.composing ||
      !useTermSettings.getState().settings.suggest_commands
    ) {
      this.dropPendingEcho();
      return null;
    }
    this.ensureServerLists();
    const buf = this.host.term.buffer.active;
    if (buf.type === "alternate" || buf.viewportY !== buf.baseY) {
      this.dropPendingEcho();
      return null;
    }
    if (this.awaitingEcho) {
      const pending = this.pendingEcho;
      if (
        !pending ||
        buf.cursorY !== pending.suggestion.y ||
        buf.cursorX + certainCellWidth(pending.pending)! !== pending.suggestion.x ||
        (this.host.term.cols > 0 && pending.suggestion.x >= this.host.term.cols)
      ) {
        this.dropPendingEcho();
        return null;
      }
      return pending.suggestion;
    }
    const typed = this.tracker.typedAtEnd(buf);
    if (!typed) return null;
    const server = serverListsOf(this.host.tabId);
    const rest =
      suggestionFor(typed, historyOf(this.host.history())) ??
      suggestionFor(
        typed,
        useVaultData.getState().snippets.map((x) => x.command),
      ) ??
      suggestionFor(typed, server.history) ??
      commandNameFor(typed, server.commands) ??
      this.paths.rest(typed);
    return rest === null ? null : { rest, x: buf.cursorX, y: buf.cursorY };
  }

  cellBox(x: number, y: number): CellBox | null {
    const screen = this.host.term.element?.querySelector<HTMLElement>(".xterm-screen");
    if (!screen || !this.host.term.cols || !this.host.term.rows) return null;
    const r = screen.getBoundingClientRect();
    const width = r.width / this.host.term.cols;
    const height = r.height / this.host.term.rows;
    return { left: r.left + x * width, top: r.top + y * height, width, height, screenRight: r.right };
  }

  listContext(): { typed: string; cursor: CellBox | null } {
    this.ensureServerLists();
    const buf = this.host.term.buffer.active;
    return { typed: this.tracker.typedAtEnd(buf) ?? "", cursor: this.cellBox(buf.cursorX, buf.cursorY) };
  }

  acceptListed(command: string) {
    const right = this.host.term.modes.applicationCursorKeysMode ? "\x1bOC" : "\x1b[C";
    const clear = this.tracker.clearKeys(this.host.term.buffer.active, right);
    // Typed, a Tab would ask the shell to complete and a line break would run the line; a shell takes both as
    // text in a bracketed paste. An editor takes typed keys as its own commands.
    if (/[\t\r\n]/.test(command) || this.host.term.buffer.active.type === "alternate") {
      if (clear) this.host.write(clear);
      this.host.term.paste(command);
    } else this.host.write(clear + command);
    this.host.term.focus();
  }

  removeListed(command: string) {
    removeFromHistory(this.host.tabId, this.host.history(), command);
  }

  handleKey(e: KeyboardEvent, mac: boolean): boolean {
    if (e.isComposing) return false;
    const down = e.type === "keydown";
    const listKey =
      e.code === "Space" && e.shiftKey && !e.altKey && (mac ? e.metaKey && !e.ctrlKey : e.ctrlKey && !e.metaKey);
    if (listKey) {
      e.preventDefault();
      if (down && this.host.isConnected()) {
        this.ensureServerLists();
        patchInfo(this.host.tabId, { suggestTick: getInfo(this.host.tabId).suggestTick + 1 });
      }
      return true;
    }
    const shown = this.current;
    if (!shown || (e.key !== "ArrowRight" && e.key !== "End")) return false;
    if (this.awaitingEcho && !this.pendingEcho) return false;
    const plain = !e.ctrlKey && !e.altKey && !e.metaKey && !e.shiftKey;
    const word =
      e.key === "ArrowRight" && !e.shiftKey && !e.metaKey && (mac ? e.altKey && !e.ctrlKey : e.ctrlKey && !e.altKey);
    if (!plain && !word) return false;
    e.preventDefault();
    if (!down) return true;
    // Drawn ahead of the echo, the ghost is accepted when the echo lands; sent on, the key would only move
    // the shell's cursor.
    if (this.awaitingEcho) this.acceptOnEcho = word ? "word" : "rest";
    else this.host.write(word ? nextWord(shown.rest) : shown.rest);
    return true;
  }

  dispose() {
    cancelAnimationFrame(this.frame);
    this.dropPendingEcho();
    this.stopHistory();
    this.stopSettings();
    if (!this.host.history().saved) dropTabHistory(this.host.tabId);
    dropServerLists(this.host.tabId);
    this.serverListsPending = null;
    this.paths.connected(null);
  }
}
