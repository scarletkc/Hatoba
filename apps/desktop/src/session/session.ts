import { FitAddon } from "@xterm/addon-fit";
import type { SearchAddon } from "@xterm/addon-search";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { WebglAddon } from "@xterm/addon-webgl";
import { Terminal, type ITerminalOptions } from "@xterm/xterm";
import { toast } from "@hatoba/ui";
import { hostById, serialHostById, telnetHostById, useVaultData } from "@/app/data";
import { errorMessage } from "@/app/errors";
import { isAppShortcut } from "@/app/shortcuts";
import { useApp } from "@/app/store";
import {
  isSshTab,
  useTabs,
  type LocalShell,
  type SerialSource,
  type TabSource,
  type TabStatus,
  type TelnetSource,
} from "@/app/tabs";
import { t } from "@/i18n";
import { api, toAppError } from "@/ipc/api";
import {
  FRAME_CLOSED,
  FRAME_DATA,
  FRAME_ERROR,
  FRAME_SESSION,
  FRAME_SKIPPED,
  type AppError,
  type AuthBanner,
  type HostView,
  type QuickTarget,
  type SessionStateEvent,
} from "@/ipc/types";
import { readClipboard, writeClipboard } from "@/lib/clipboard";
import { openExternal } from "@/lib/external";
import { isMac } from "@/lib/platform";
import { withHostCredentials, type Credentials } from "./credentials";
import { editSessionChanged } from "./edits";
import { SessionFinder } from "./find";
import { dropTabHistory, historyOwner } from "./history";
import { clearInfo, patchInfo } from "./info";
import { osc52Text } from "./osc52";
import { confirmMultilinePaste } from "./paste";
import { cancelSessionPrompts, cancelTabPrompts, pushAuthBanner, stopWaiting } from "./prompts";
import { useRecentTargets } from "./recent";
import { SessionSuggestions, type CellBox, type Suggestion } from "./sessionSuggest";
import { skippedNotice } from "./skipped";
import { sameTheme, terminalOptions, useTermSettings } from "./theme";
import { useTransfers } from "./transfers";

export type { CellBox, Credentials, Suggestion };

const decoder = new TextDecoder();

/** Output as text, or the number of bytes an SSH shell dropped at this point. */
export type TerminalOutput = string | { skipped: number };

const logged = new WeakSet<object>();

/** Errors that would repeat with every frame are logged once for each place they come from. */
function logOnce(source: object, error: unknown) {
  if (logged.has(source)) return;
  logged.add(source);
  console.error(error);
}

/**
 * Bytes acknowledged back to Rust in one IPC batch (1/8th of Rust's 2 MiB window, so idle
 * sessions leave >= 1.75 MiB of credit without sending an ACK per keystroke echo).
 */
export const OUTPUT_ACK_BATCH_BYTES = 256 * 1024;

class OutputCreditTracker {
  private sessionId: string | null = null;
  private pending = 0;

  constructor(private readonly batchBytes = OUTPUT_ACK_BATCH_BYTES) {}

  setSession(sid: string) {
    this.sessionId = sid;
    this.flush();
  }

  release(bytes: number) {
    if (bytes <= 0) return;
    this.pending += bytes;
    this.flush();
  }

  private flush() {
    if (this.sessionId === null || this.pending < this.batchBytes) return;
    const amount = this.pending;
    this.pending = 0;
    void api.terminal_ack(this.sessionId, amount).catch(() => {});
  }
}

const byTab = new Map<string, LiveSession>();
const bySession = new Map<string, LiveSession>();
const earlyEvents = new Map<string, SessionStateEvent[]>();

export function getSession(tabId: string): LiveSession | undefined {
  return byTab.get(tabId);
}

/**
 * Returns null when the tab is gone, so a late re-render of a closed tab can never resurrect (and
 * reconnect) a session.
 */
export function ensureSession(tabId: string): LiveSession | null {
  const existing = byTab.get(tabId);
  if (existing) return existing;
  const tab = useTabs.getState().tabs.find((x) => x.id === tabId);
  if (!tab) return null;
  const source: TabSource = tab.local
    ? { hostId: null, target: null, local: tab.local }
    : tab.telnet
      ? { hostId: null, target: null, telnet: tab.telnet }
      : tab.serial
        ? { hostId: null, target: null, serial: tab.serial }
        : tab.target !== null
          ? { hostId: null, target: tab.target }
          : { hostId: tab.hostId, target: null };
  const session = new LiveSession(tabId, source);
  byTab.set(tabId, session);
  return session;
}

export function hostSessionIds(hostId: string): string[] {
  return [...byTab.values()].flatMap((x) => (x.hostId === hostId && x.sessionId ? [x.sessionId] : []));
}

/**
 * A message the server sent while signing in. The tab connecting prints it in its terminal, as `ssh`
 * does, and it shows in a dialog while the server holds the login. One for a tab that has closed
 * cancels that tab's connection.
 */
export function routeAuthBanner(ev: AuthBanner) {
  const sid = ev.session_id;
  if (sid !== null) {
    const tab = [...byTab.values()].find((x) => x.connectingAs(sid));
    if (!tab) {
      stopWaiting(ev.request_id);
      return;
    }
    tab.printBanner(ev.text);
  }
  pushAuthBanner(ev);
}

export function routeStateEvent(ev: SessionStateEvent) {
  const session = bySession.get(ev.session_id);
  if (session) {
    session.onState(ev);
    return;
  }
  const list = earlyEvents.get(ev.session_id) ?? [];
  list.push(ev);
  earlyEvents.set(ev.session_id, list.slice(-8));
  if (earlyEvents.size > 32) earlyEvents.delete(earlyEvents.keys().next().value!);
}

useTermSettings.subscribe(() => {
  if (byTab.size === 0) return;
  const opts = terminalOptions(useTermSettings.getState().settings);
  byTab.forEach((s) => s.applySettings(opts));
});

interface SessionIo {
  write(sid: string, data: string): Promise<void>;
  writeBytes(sid: string, data: number[]): Promise<void>;
  resize(sid: string, cols: number, rows: number): Promise<void>;
  close(sid: string): Promise<void>;
}

const SSH_IO: SessionIo = {
  write: (sid, data) => api.ssh_write(sid, data),
  writeBytes: (sid, data) => api.ssh_write_bytes(sid, data),
  resize: (sid, cols, rows) => api.ssh_resize(sid, cols, rows),
  close: (sid) => api.ssh_disconnect(sid),
};

const LOCAL_IO: SessionIo = {
  write: (sid, data) => api.local_write(sid, data),
  writeBytes: (sid, data) => api.local_write_bytes(sid, data),
  resize: (sid, cols, rows) => api.local_resize(sid, cols, rows),
  close: (sid) => api.local_close(sid),
};

const TELNET_IO: SessionIo = {
  write: (sid, data) => api.telnet_write(sid, data),
  writeBytes: (sid, data) => api.telnet_write_bytes(sid, data),
  resize: (sid, cols, rows) => api.telnet_resize(sid, cols, rows),
  close: (sid) => api.telnet_close(sid),
};

const SERIAL_IO: SessionIo = {
  write: (sid, data) => api.serial_write(sid, data),
  writeBytes: (sid, data) => api.serial_write_bytes(sid, data),
  // A serial line has no way to tell the device the window's size.
  resize: async () => {},
  close: (sid) => api.serial_close(sid),
};

type QueuedWrite =
  | {
      kind: "text";
      sid: string;
      data: string;
      waiters: { resolve: () => void; reject: (err: unknown) => void }[];
      signal?: AbortSignal;
      cleanup?: () => void;
    }
  | { kind: "bytes"; sid: string; data: number[] };

/**
 * React only attaches/detaches the DOM (so StrictMode's double mount and tab switches never
 * reconnect).
 */
export class LiveSession {
  readonly term: Terminal;
  private readonly finder: SessionFinder;
  readonly search: SearchAddon;
  private readonly fit = new FitAddon();
  private webgl: WebglAddon | null = null;

  sessionId: string | null = null;
  status: TabStatus = "connecting";

  private lastSessionId: string | null = null;
  private pendingSessionId: string | null = null;
  private creds: Credentials | null = null;
  private started = false;
  private opened = false;
  private disposed = false;
  private active = false;
  private needsFit = false;
  private gen = 0;
  private attempts = 0;
  private sent = { cols: 0, rows: 0 };
  private container: HTMLElement | null = null;
  private observer: ResizeObserver | null = null;
  private fitTimer: number | undefined;
  private readonly outputListeners = new Set<(output: TerminalOutput) => void>();
  private outputDecoder = new TextDecoder();
  private appliedOptions: ITerminalOptions;
  private writeQueue: QueuedWrite[] = [];
  private writing = false;
  private writeGen = 0;
  private readonly suggest: SessionSuggestions;
  readonly subscribeSuggestion: (listener: () => void) => () => void;
  readonly commandHistory: () => readonly string[];

  constructor(
    readonly tabId: string,
    private source: TabSource,
  ) {
    this.appliedOptions = terminalOptions(useTermSettings.getState().settings);
    this.term = new Terminal({
      ...this.appliedOptions,
      allowProposedApi: true, // search decorations
      scrollOnUserInput: true,
      macOptionIsMeta: true,
      // xterm takes Shift elsewhere: the drag selects here, not in a program that tracks the mouse.
      macOptionClickForcesSelection: true,
    });
    this.finder = new SessionFinder(tabId, this.term);
    this.search = this.finder.addon;
    this.suggest = new SessionSuggestions({
      tabId,
      term: this.term,
      history: () => this.history,
      isConnected: () => this.status === "connected",
      isOpened: () => this.opened,
      isDisposed: () => this.disposed,
      isActive: () => this.active,
      isSsh: () => isSshTab(this.source),
      sessionId: () => this.sessionId,
      write: (data) => this.write(data),
    });
    this.subscribeSuggestion = this.suggest.subscribe;
    this.commandHistory = this.suggest.commandHistory;
    this.term.loadAddon(this.fit);
    this.term.loadAddon(this.search);
    this.term.loadAddon(
      new WebLinksAddon((event, uri) => {
        // Links open on Ctrl+click only, so a stray click while selecting never navigates.
        if (event.ctrlKey || event.metaKey) void openExternal(uri);
      }),
    );
    this.term.attachCustomKeyEventHandler(this.handleKey);
    // A program copies with OSC 52 where it cannot reach this computer's clipboard.
    this.term.parser.registerOscHandler(52, (data) => {
      const text = osc52Text(data);
      if (text !== null) void writeClipboard(text).catch(() => toast(t("clipboard.unavailable"), "error"));
      return true;
    });
    this.term.onData((data) => this.write(data));
    this.term.onBinary((data) => this.writeBinary(data));
    this.term.onResize(() => {
      this.sendResize();
      this.suggest.schedule();
    });
    this.term.onWriteParsed(() => this.suggest.onWriteParsed());
    this.term.onCursorMove(() => this.suggest.schedule());
    this.term.onScroll(() => this.suggest.schedule());
  }

  private get history() {
    return historyOwner(this.tabId, this.source);
  }

  get suggestion(): Suggestion | null {
    return this.suggest.current;
  }

  get hostId(): string | null {
    return this.source.hostId;
  }

  get target(): QuickTarget | null {
    return this.source.target;
  }

  get local(): LocalShell | null {
    return this.source.local ?? null;
  }

  get telnet(): TelnetSource | null {
    return this.source.telnet ?? null;
  }

  get serial(): SerialSource | null {
    return this.source.serial ?? null;
  }

  private get io(): SessionIo {
    const { local, telnet, serial } = this.source;
    return local ? LOCAL_IO : telnet ? TELNET_IO : serial ? SERIAL_IO : SSH_IO;
  }

  /** A quick connection whose target is now a saved host connects as that host from here on. */
  adoptHost(host: HostView) {
    // The tab's own history goes; the host's history takes over.
    dropTabHistory(this.tabId);
    this.source = { hostId: host.id, target: null };
    useTabs.getState().adoptHost(this.tabId, host.id, host.name);
  }

  attach(container: HTMLElement) {
    if (this.disposed) return;
    this.container = container;
    if (!this.opened) {
      this.term.open(container);
      this.opened = true;
      // Capture phase: we own pasting so multi-line content can be confirmed first.
      this.term.element?.addEventListener("paste", this.onPasteEvent, true);
      // No suggestion while an input method composes.
      this.term.textarea?.addEventListener("compositionstart", this.suggest.onComposition);
      this.term.textarea?.addEventListener("compositionend", this.suggest.onComposition);
      void document.fonts?.ready.then(() => this.fitWhenActive());
    } else if (this.term.element && this.term.element.parentElement !== container) {
      container.appendChild(this.term.element);
    }
    this.observer?.disconnect();
    this.observer = new ResizeObserver(() => this.scheduleFit());
    this.observer.observe(container);
    // Measure before the first connect (attach runs before setActive); later hidden re-attaches wait until shown.
    if (!this.started || this.active) this.fitNow();
    else this.needsFit = true;
    if (this.active) this.loadWebgl();
    if (!this.started) void this.start();
  }

  detach(container: HTMLElement) {
    if (this.container !== container) return;
    this.observer?.disconnect();
    this.observer = null;
    this.container = null;
    if (this.fitTimer !== undefined) {
      window.clearTimeout(this.fitTimer);
      this.fitTimer = undefined;
      this.needsFit = true;
    }
  }

  /** Only the visible terminal pays for a WebGL context and reflows on resize. */
  setActive(active: boolean) {
    this.active = active;
    if (this.disposed) return;
    this.suggest.onActiveChange(active);
    if (!this.opened) return;
    if (active) {
      this.loadWebgl();
      if (this.needsFit) this.fitNow();
      this.term.focus();
    } else {
      if (this.fitTimer !== undefined) {
        window.clearTimeout(this.fitTimer);
        this.fitTimer = undefined;
        this.needsFit = true;
      }
      this.unloadWebgl();
    }
  }

  focus() {
    this.term.focus();
  }

  applySettings(next = terminalOptions(useTermSettings.getState().settings)) {
    if (this.disposed) return;
    const prev = this.appliedOptions;
    const patch: Partial<ITerminalOptions> = {};
    for (const key of Object.keys(next) as (keyof ITerminalOptions)[]) {
      if (key === "theme") continue;
      if (next[key] !== prev[key]) (patch as Record<string, unknown>)[key] = next[key];
    }
    const themeChanged = !sameTheme(prev.theme, next.theme);
    if (themeChanged) patch.theme = next.theme;
    this.appliedOptions = themeChanged ? next : { ...next, theme: prev.theme };
    if (Object.keys(patch).length > 0) Object.assign(this.term.options, patch);
    this.suggest.schedule();
    const layoutChanged =
      patch.fontFamily !== undefined || patch.fontSize !== undefined || patch.lineHeight !== undefined;
    if (layoutChanged) {
      if (this.active) {
        requestAnimationFrame(() => this.fitWhenActive());
      } else {
        this.needsFit = true;
      }
    }
    if (themeChanged) this.finder.redrawOnSchemeChange();
  }

  private scheduleFit() {
    if (!this.active) {
      this.needsFit = true;
      return;
    }
    window.clearTimeout(this.fitTimer);
    this.fitTimer = window.setTimeout(() => {
      this.fitTimer = undefined;
      this.fitWhenActive();
    }, 50);
  }

  private fitWhenActive() {
    if (this.disposed) return;
    if (!this.active) {
      this.needsFit = true;
      return;
    }
    this.fitNow();
  }

  fitNow() {
    window.clearTimeout(this.fitTimer);
    this.fitTimer = undefined;
    if (this.disposed || !this.opened) return;
    if (!this.container?.clientWidth) {
      this.needsFit = true;
      return;
    }
    const dims = this.fit.proposeDimensions();
    if (!dims || !Number.isFinite(dims.cols) || !Number.isFinite(dims.rows)) {
      this.needsFit = true;
      return;
    }
    this.needsFit = false;
    if (dims.cols !== this.term.cols || dims.rows !== this.term.rows) this.fit.fit();
  }

  private loadWebgl() {
    if (this.webgl || !this.opened) return;
    const gl = new WebglAddon();
    try {
      gl.onContextLoss(() => {
        gl.dispose();
        if (this.webgl === gl) this.webgl = null; // falls back to the DOM renderer
      });
      this.term.loadAddon(gl);
      this.webgl = gl;
    } catch {
      gl.dispose();
    }
  }

  private unloadWebgl() {
    this.webgl?.dispose();
    this.webgl = null;
  }

  setCredentials(creds: Credentials | null) {
    this.creds = creds;
  }

  private get isConnecting(): boolean {
    return this.status === "connecting";
  }

  private setStatus(status: TabStatus) {
    this.status = status;
    useTabs.getState().update(this.tabId, { status, sessionId: this.sessionId });
  }

  private async start() {
    this.started = true;
    const creds = this.creds;
    this.creds = null;
    await this.connect(creds);
  }

  private async connect(creds: Credentials | null) {
    const gen = ++this.gen;
    this.attempts++;
    patchInfo(this.tabId, { error: null, errorAt: null, reason: null, latencyMs: null, attempts: this.attempts });
    this.sessionId = null;
    this.pendingSessionId = null;
    this.outputDecoder = new TextDecoder();
    this.suggest.resetPrompt();
    this.term.write("\x1b[?25h"); // show the cursor again (hidden while failed / disconnected)
    this.setStatus("connecting");
    const source = this.source;
    if (source.local) {
      await this.startLocal(gen, source.local);
      return;
    }
    if (source.telnet) {
      await this.startTelnet(gen, source.telnet);
      return;
    }
    if (source.serial) {
      await this.startSerial(gen, source.serial);
      return;
    }

    let sentSize = { cols: this.term.cols, rows: this.term.rows };
    let credits = new OutputCreditTracker();
    const result = await withHostCredentials(
      {
        host: () => hostById(this.hostId),
        initial: creds,
        tabId: this.tabId,
        stale: () => gen !== this.gen || this.disposed,
      },
      ({ password, passphrase }) => {
        sentSize = { cols: this.term.cols, rows: this.term.rows };
        const options = { cols: sentSize.cols, rows: sentSize.rows, password, passphrase };
        credits = new OutputCreditTracker();
        const currentCredits = credits;
        const onFrame = (frame: Uint8Array) => this.onFrame(frame, gen, currentCredits);
        // A quick connection asks for its password while authenticating (an `ssh://auth-prompt`).
        return source.target !== null
          ? api.ssh_connect_target(source.target, options, onFrame)
          : api.ssh_connect(source.hostId, options, onFrame);
      },
    );
    if (!result.ok) {
      if (gen !== this.gen || this.disposed) return;
      this.fail(result.error);
      return;
    }
    const sid = result.value;
    if (gen !== this.gen || this.disposed) {
      void api.ssh_disconnect(sid).catch(() => {});
      return;
    }
    credits.setSession(sid);
    this.onConnected(sid, sentSize);
  }

  private startLocal(gen: number, shell: LocalShell) {
    return this.openPlain(
      gen,
      (size, onFrame) => api.local_open(shell.id, size, onFrame),
      (sid) => api.local_close(sid),
    );
  }

  private startTelnet(gen: number, telnet: TelnetSource) {
    return this.openPlain(
      gen,
      (size, onFrame) =>
        telnet.hostId !== null
          ? api.telnet_open(telnet.hostId, size, onFrame)
          : api.telnet_open_target(telnet.address, telnet.port, size, onFrame),
      (sid) => api.telnet_close(sid),
    );
  }

  private startSerial(gen: number, serial: SerialSource) {
    return this.openPlain(
      gen,
      (_size, onFrame) => api.serial_open(serial.hostId, onFrame),
      (sid) => api.serial_close(sid),
    );
  }

  /** A session of any kind but SSH, which asks for nothing on the way; closed at once if the tab moved on. */
  private async openPlain(
    gen: number,
    open: (size: { cols: number; rows: number }, onFrame: (frame: Uint8Array) => void) => Promise<string>,
    close: (sid: string) => Promise<unknown>,
  ) {
    const sentSize = { cols: this.term.cols, rows: this.term.rows };
    const credits = new OutputCreditTracker();
    try {
      const sid = await open(sentSize, (frame) => this.onFrame(frame, gen, credits));
      if (gen !== this.gen || this.disposed) {
        void close(sid).catch(() => {});
        return;
      }
      credits.setSession(sid);
      this.onConnected(sid, sentSize);
    } catch (e) {
      if (gen !== this.gen || this.disposed) return;
      this.fail(toAppError(e));
    }
  }

  private onConnected(sid: string, sentSize: { cols: number; rows: number }) {
    this.releaseSession();
    this.sessionId = sid;
    this.lastSessionId = sid;
    this.sent = sentSize;
    bySession.set(sid, this);
    this.setStatus("connected");
    if (!this.local) {
      // Saves of the tab's edited files that waited for the connection upload.
      editSessionChanged(this.tabId, sid);
      // A saved host's last connected time and server OS; a quick connection's recent targets.
      if (this.target) void useRecentTargets.getState().load();
      else
        void useVaultData
          .getState()
          .reloadHosts()
          .catch(() => {});
    }
    this.sendResize(); // the view may have been resized while connecting
    this.suggest.onConnected(sid);
    const early = earlyEvents.get(sid);
    earlyEvents.delete(sid);
    early?.forEach((ev) => this.onState(ev));
    if (this.active && this.status === "connected") this.term.focus();
  }

  connectingAs(sid: string): boolean {
    return this.isConnecting && this.pendingSessionId === sid;
  }

  printBanner(text: string) {
    const atLineStart = this.term.buffer.active.cursorX === 0;
    this.term.write(`${atLineStart ? "" : "\r\n"}${text.replaceAll("\n", "\r\n")}\r\n`);
  }

  private get programName(): string {
    const { local, telnet, serial } = this.source;
    return local ? local.name : telnet ? "telnet" : serial ? "serial" : "ssh";
  }

  private fail(err: AppError) {
    patchInfo(this.tabId, { error: err, errorAt: Date.now() });
    const atLineStart = this.term.buffer.active.cursorX === 0;
    this.term.write(`${atLineStart ? "" : "\r\n"}${this.programName}: ${err.detail}\r\n\x1b[?25l`);
    this.setStatus("failed");
  }

  private markDisconnected(reason: string | null) {
    if (this.status === "disconnected") {
      // The state event may come after the "closed" frame, which has no reason.
      if (reason) patchInfo(this.tabId, { reason });
      return;
    }
    if (this.status !== "connected") return;
    const sid = this.sessionId;
    this.sessionId = null;
    this.clearPendingWrites("the session is not connected");
    if (sid) useTransfers.getState().purge(sid);
    patchInfo(this.tabId, { reason });
    this.term.write("\x1b[?25l");
    this.setStatus("disconnected");
    this.suggest.schedule();
  }

  onState(ev: SessionStateEvent) {
    if (this.disposed) return;
    if (ev.latency_ms != null) patchInfo(this.tabId, { latencyMs: ev.latency_ms });
    if (ev.state === "disconnected" || ev.state === "failed") {
      // A shell that exits cleanly closes its tab, as in other terminals; one that fails stays open with its
      // status, to read what it printed and restart it.
      const exitedCleanly = ev.end?.kind === "exited" && ev.end.status === 0;
      if (this.local && exitedCleanly && this.lastSessionId === ev.session_id) {
        useTabs.getState().closeTab(this.tabId);
        void this.dispose();
        return;
      }
      this.markDisconnected(this.reasonFrom(ev));
    }
  }

  private reasonFrom(ev: SessionStateEvent): string | null {
    const clean = (s: string) => s.replace(/[。.]\s*$/, "");
    if (ev.error) return ev.error.ssh_kind === "disconnected" ? null : clean(errorMessage(t, ev.error));
    const { end } = ev;
    switch (end?.kind) {
      case "exited":
        return end.status === 0 ? t("terminal.sessionEnded") : t("terminal.exitStatus", { code: end.status });
      case "signal":
        return t("terminal.exitSignal", { signal: end.name });
      case "server":
        return end.message
          ? t("terminal.serverEndedSaying", { message: clean(end.message) })
          : t("terminal.serverEnded");
      default:
        return null;
    }
  }

  private onFrame(frame: Uint8Array, gen: number, credits: OutputCreditTracker) {
    if (frame.length === 0) return;
    if (frame[0] === FRAME_SESSION) {
      const sid = decoder.decode(frame.subarray(1));
      credits.setSession(sid);
      if (gen === this.gen && !this.disposed) this.pendingSessionId = sid;
      return;
    }
    if (gen !== this.gen || this.disposed) {
      // Frames dropped here never reach xterm, so return their credits immediately.
      if (frame[0] === FRAME_DATA && frame.length > 1) credits.release(frame.length - 1);
      return;
    }
    // `@tauri-apps/api` advances a channel's index only after `onmessage` returns, so an uncaught
    // throw here stalls every later frame on the tab.
    try {
      switch (frame[0]) {
        case FRAME_DATA:
          if (frame.length > 1) {
            const data = frame.subarray(1);
            const len = data.length;
            if (this.outputListeners.size > 0) this.emitOutput(this.outputDecoder.decode(data, { stream: true }));
            let released = false;
            const release = () => {
              if (released) return;
              released = true;
              credits.release(len);
            };
            try {
              this.term.write(data, release);
            } catch {
              release();
            }
          }
          break;
        case FRAME_CLOSED:
          this.markDisconnected(null);
          break;
        case FRAME_ERROR:
          this.term.write(`\r\n\x1b[31m${decoder.decode(frame.subarray(1))}\x1b[0m\r\n`);
          break;
        case FRAME_SKIPPED: {
          const bytes = Number(decoder.decode(frame.subarray(1)));
          // A character the drop cut would come out as U+FFFD.
          this.outputDecoder.decode();
          if (this.outputListeners.size > 0) this.emitOutput({ skipped: bytes });
          this.term.write(skippedNotice(bytes));
          break;
        }
      }
    } catch (e) {
      logOnce(this, e);
    }
  }

  /** A listener that throws gets later output all the same, and costs the terminal nothing. */
  private emitOutput(output: TerminalOutput) {
    this.outputListeners.forEach((listener) => {
      try {
        listener(output);
      } catch (e) {
        logOnce(listener, e);
      }
    });
  }

  private releaseSession() {
    if (this.lastSessionId) {
      bySession.delete(this.lastSessionId);
      earlyEvents.delete(this.lastSessionId);
      this.lastSessionId = null;
    }
  }

  /** Always user-initiated, never an automatic loop. */
  async reconnect(collect: () => Promise<Credentials | null>) {
    if (this.disposed || this.isConnecting) return;
    const { hostId, telnet, serial } = this.source;
    const missing =
      (hostId !== null && !hostById(hostId)) ||
      (!!telnet && telnet.hostId !== null && !telnetHostById(telnet.hostId)) ||
      (!!serial && !serialHostById(serial.hostId));
    if (missing) {
      toast(t("terminal.hostMissing"), "error");
      return;
    }
    const creds = await collect();
    if (!creds || this.disposed || this.isConnecting) return;
    const old = this.sessionId;
    this.gen++; // drop frames and results from the old connection
    this.clearPendingWrites("the session is reconnecting");
    if (old) {
      this.sessionId = null;
      useTransfers.getState().purge(old);
      void this.io.close(old).catch(() => {});
    }
    this.releaseSession();
    const atLineStart = this.term.buffer.active.cursorX === 0;
    const line = t(this.local ? "terminal.local.restarting" : "terminal.reconnecting");
    this.term.write(`${atLineStart ? "" : "\r\n"}\x1b[90m── ${line} ──\x1b[0m\r\n`);
    await this.connect(creds);
  }

  /** The signal some devices take as a request for their boot loader or password recovery. */
  async sendBreak() {
    const sid = this.sessionId;
    if (!this.serial || !sid) return;
    try {
      await api.serial_send_break(sid);
    } catch (e) {
      toast(errorMessage(t, e), "error");
    }
  }

  async disconnect() {
    const sid = this.sessionId;
    if (!sid) return;
    this.gen++;
    this.markDisconnected(null);
    await this.io.close(sid).catch(() => {});
  }

  async dispose() {
    if (this.disposed) return;
    this.disposed = true;
    // Host-key, login and secret prompts of an attempt still in progress would outlive the tab.
    cancelTabPrompts(this.tabId);
    if (this.isConnecting && this.pendingSessionId) cancelSessionPrompts(this.pendingSessionId);
    this.gen++;
    const sid = this.sessionId;
    this.sessionId = null;
    this.clearPendingWrites("the session closed");
    const closing = sid ? this.io.close(sid).catch(() => {}) : null;
    if (sid) useTransfers.getState().purge(sid);
    this.releaseSession();
    window.clearTimeout(this.fitTimer);
    this.fitTimer = undefined;
    this.suggest.dispose();
    this.observer?.disconnect();
    this.term.element?.removeEventListener("paste", this.onPasteEvent, true);
    this.unloadWebgl();
    this.term.dispose();
    byTab.delete(this.tabId);
    clearInfo(this.tabId);
    await closing;
  }

  private clearPendingWrites(reason: string) {
    this.writeGen++;
    this.writing = false;
    const dropped = this.writeQueue.splice(0);
    if (dropped.length === 0) return;
    const err = toAppError(new Error(reason));
    for (const item of dropped) {
      if (item.kind === "text") {
        item.cleanup?.();
        item.waiters.forEach((w) => w.reject(err));
      }
    }
  }

  private isWritableSession(sid: string): boolean {
    if (this.disposed) return false;
    if (this.status === "connected" && this.sessionId === sid) return true;
    return !!this.local && this.isConnecting && this.pendingSessionId === sid;
  }

  private enqueueText(
    sid: string,
    data: string,
    waiter?: { resolve: () => void; reject: (err: unknown) => void },
    signal?: AbortSignal,
  ) {
    const last = this.writeQueue[this.writeQueue.length - 1];
    // Never merge past a trailing Escape: Telnet's line editor reads ESC+char in one chunk as Alt.
    if (
      this.writing &&
      last?.kind === "text" &&
      last.sid === sid &&
      !signal &&
      !last.signal &&
      !last.data.endsWith("\x1b")
    ) {
      last.data += data;
      if (waiter) last.waiters.push(waiter);
    } else {
      const item: Extract<QueuedWrite, { kind: "text" }> = {
        kind: "text",
        sid,
        data,
        waiters: waiter ? [waiter] : [],
        signal,
      };
      if (signal) {
        const onAbort = () => {
          const idx = this.writeQueue.indexOf(item);
          if (idx < 0) return;
          this.writeQueue.splice(idx, 1);
          item.cleanup?.();
          const err = toAppError(new Error("aborted"));
          item.waiters.forEach((w) => w.reject(err));
        };
        signal.addEventListener("abort", onAbort, { once: true });
        item.cleanup = () => signal.removeEventListener("abort", onAbort);
      }
      this.writeQueue.push(item);
    }
    this.flushWrites();
  }

  private flushWrites() {
    if (this.writing) return;
    while (this.writeQueue.length > 0) {
      const next = this.writeQueue.shift()!;
      if (next.kind === "text") {
        next.cleanup?.();
        if (next.signal?.aborted) {
          const err = toAppError(new Error("aborted"));
          next.waiters.forEach((w) => w.reject(err));
          continue;
        }
      }
      if (!this.isWritableSession(next.sid)) {
        if (next.kind === "text" && next.waiters.length > 0) {
          const err = toAppError(new Error("the session is not connected"));
          next.waiters.forEach((w) => w.reject(err));
        }
        continue;
      }
      this.writing = true;
      const gen = this.writeGen;
      const op = next.kind === "text" ? this.io.write(next.sid, next.data) : this.io.writeBytes(next.sid, next.data);
      op.then(
        () => {
          if (next.kind === "text") next.waiters.forEach((w) => w.resolve());
        },
        (err) => {
          if (next.kind === "text") next.waiters.forEach((w) => w.reject(err));
        },
      ).finally(() => {
        if (gen !== this.writeGen) return;
        this.writing = false;
        this.flushWrites();
      });
      return;
    }
  }

  private write(data: string) {
    let sid = this.status === "connected" ? this.sessionId : null;
    // ConPTY waits for the answer to its cursor position request before it starts the shell, and xterm
    // answers once it parses the request, which can be before local_open resolves.
    if (this.local && this.isConnecting) sid = this.pendingSessionId;
    if (!sid) return;
    // Enter at a prompt adds the command, read from the screen before the shell answers.
    this.suggest.onInput(data);
    this.enqueueText(sid, data);
    this.suggest.afterInputSent(data);
  }

  /**
   * xterm's binary input: legacy mouse reports, one character per byte. Their coordinates go above
   * 0x7F, so they are sent as bytes rather than as text, which would be UTF-8 encoded.
   */
  private writeBinary(data: string) {
    const sid = this.sessionId;
    if (!sid || this.status !== "connected") return;
    const bytes = Array.from({ length: data.length }, (_, i) => data.charCodeAt(i) & 0xff);
    this.writeQueue.push({ kind: "bytes", sid, data: bytes });
    this.flushWrites();
  }

  sendInput(data: string, signal?: AbortSignal): Promise<void> {
    if (signal?.aborted) return Promise.reject(toAppError(new Error("aborted")));
    const sid = this.sessionId;
    if (!sid || this.status !== "connected")
      return Promise.reject(toAppError(new Error("the session is not connected")));
    this.term.scrollToBottom();
    return new Promise<void>((resolve, reject) => this.enqueueText(sid, data, { resolve, reject }, signal));
  }

  onOutput(listener: (output: TerminalOutput) => void): () => void {
    this.outputListeners.add(listener);
    return () => {
      this.outputListeners.delete(listener);
    };
  }

  private sendResize() {
    const sid = this.sessionId;
    if (!sid || this.status !== "connected") return;
    const { cols, rows } = this.term;
    if (cols === this.sent.cols && rows === this.sent.rows) return;
    this.sent = { cols, rows };
    void this.io.resize(sid, cols, rows).catch(() => {});
  }

  async copySelection(clearAfter = false): Promise<boolean> {
    const text = this.term.getSelection();
    if (!text) return false;
    try {
      await writeClipboard(text);
    } catch {
      toast(t("clipboard.unavailable"), "error");
      return false;
    }
    if (clearAfter) this.term.clearSelection();
    return true;
  }

  async pasteFromClipboard() {
    try {
      await this.paste(await readClipboard());
    } catch {
      toast(t("clipboard.unavailable"), "error");
    }
  }

  async paste(text: string) {
    const trimmed = text.replace(/[\r\n]+$/, "");
    if (!/[\r\n]/.test(trimmed)) text = trimmed;
    if (!text || this.status !== "connected") return;
    if (!(await this.mayPaste(text))) return;
    this.term.paste(text);
    this.term.focus();
  }

  private async mayPaste(text: string): Promise<boolean> {
    if (/[\r\n]/.test(text) && useTermSettings.getState().settings.confirm_multiline_paste) {
      const ok = await confirmMultilinePaste(text);
      if (!ok) {
        this.term.focus();
        return false;
      }
    }
    // Reading the clipboard or confirming can outlast the session, or the vault being unlocked.
    return this.status === "connected" && useApp.getState().phase === "unlocked";
  }

  private onPasteEvent = (e: ClipboardEvent) => {
    e.preventDefault();
    e.stopPropagation();
    void this.paste(e.clipboardData?.getData("text/plain") ?? "");
  };

  /** Right click should go to the remote app, not to us, while it tracks the mouse (vim, tmux…). */
  get remoteTracksMouse(): boolean {
    return this.term.modes.mouseTrackingMode !== "none";
  }

  find(query: string, direction: "next" | "prev", incremental = false): boolean {
    return this.finder.find(query, direction, incremental);
  }

  endFind() {
    this.finder.end();
  }

  requestFind() {
    this.finder.request();
  }

  cellBox(x: number, y: number): CellBox | null {
    return this.suggest.cellBox(x, y);
  }

  listContext(): { typed: string; cursor: CellBox | null } {
    return this.suggest.listContext();
  }

  /**
   * Without bracketed paste the shell runs each line of a snippet as it arrives, so it is asked about as a paste is.
   * In a full-screen program the mode says nothing about the shell: tmux turns it on for itself and leaves the
   * markers out for a shell that has no such mode.
   */
  async acceptListed(command: string) {
    const held = this.term.modes.bracketedPasteMode && this.term.buffer.active.type !== "alternate";
    if (!held && !(await this.mayPaste(command))) return;
    this.suggest.acceptListed(command);
  }

  removeListed(command: string) {
    this.suggest.removeListed(command);
  }

  /**
   * Returning false leaves the key to the browser / app. Plain Ctrl+letter always reaches the remote;
   * app shortcuts (Ctrl+Shift+…) never do.
   */
  private handleKey = (e: KeyboardEvent): boolean => {
    const platform = useApp.getState().info.platform;
    if (isAppShortcut(e, platform)) return false;
    if (this.suggest.handleKey(e, isMac(platform))) return false;
    const down = e.type === "keydown";
    const key = e.key.length === 1 ? e.key.toLowerCase() : e.key;

    if (isMac(platform)) {
      if (!e.metaKey || e.ctrlKey || e.altKey) return true;
      if (key === "c") {
        if (down) void this.copySelection();
        return false;
      }
      if (key === "v") return false; // the native paste event does the work
      if (key === "f") {
        if (down) this.requestFind();
        return false;
      }
      if (key === "k" && !e.shiftKey) {
        // matchShortcut leaves ⌘K to the terminal while it has focus; elsewhere, and with Shift, it
        // searches hosts.
        if (down) this.term.clear();
        return false;
      }
      return true;
    }

    if (e.ctrlKey && !e.altKey && !e.metaKey) {
      if (key === "c" && !e.shiftKey) {
        // With a selection Ctrl+C copies; otherwise it is ^C for the remote.
        if (!this.term.hasSelection()) return true;
        if (down) void this.copySelection(true);
        return false;
      }
      if (key === "c" && e.shiftKey) {
        e.preventDefault(); // Ctrl+Shift+C opens the inspector in some webviews
        if (down) void this.copySelection();
        return false;
      }
      if (key === "v") return false; // Ctrl+V / Ctrl+Shift+V: the native paste event does the work
      if (key === "f" && e.shiftKey) {
        e.preventDefault();
        if (down) this.requestFind();
        return false;
      }
      if (key === "Insert" && !e.shiftKey) {
        if (down) void this.copySelection();
        return false;
      }
    }
    if (key === "Insert" && e.shiftKey && !e.ctrlKey && !e.altKey) return false;
    return true;
  };
}
