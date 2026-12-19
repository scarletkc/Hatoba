import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useVaultData } from "@/app/data";
import { useApp } from "@/app/store";
import { appError } from "@/ipc/api";
import type { HostView } from "@/ipc/types";
import { confirmMultilinePaste } from "./paste";
import { schemeFor, searchColors } from "./schemes";
import { serverListsOf } from "./history";
import { PathLister } from "./pathSuggest";
import { LiveSession } from "./session";
import { useTermSettings } from "./theme";

const resizeCallbacks = vi.hoisted(() => new Map<Element, () => void>());
const proposedDims = vi.hoisted(() => ({
  current: { cols: 80, rows: 24 } as { cols: number; rows: number } | undefined,
}));
const fitPropose = vi.hoisted(() => vi.fn(() => proposedDims.current));
const fitRun = vi.hoisted(() => vi.fn());

vi.hoisted(() => {
  Object.defineProperty(window, "matchMedia", {
    value: () => ({ matches: false, addEventListener() {} }),
    configurable: true,
  });
  class MockResizeObserver {
    private observed = new Set<Element>();
    constructor(private readonly cb: () => void) {}
    observe = vi.fn((el: Element) => {
      this.observed.add(el);
      resizeCallbacks.set(el, this.cb);
    });
    disconnect = vi.fn(() => {
      this.observed.forEach((el) => {
        if (resizeCallbacks.get(el) === this.cb) resizeCallbacks.delete(el);
      });
      this.observed.clear();
    });
  }
  Object.defineProperty(globalThis, "ResizeObserver", {
    value: MockResizeObserver,
    configurable: true,
  });
});

vi.mock("@xterm/xterm", () => ({
  Terminal: class {
    cols = 80;
    rows = 24;
    element: HTMLElement | null = null;
    textarea: HTMLTextAreaElement | null = null;
    private resizeListeners: Array<(size: { cols: number; rows: number }) => void> = [];
    loadAddon = vi.fn((addon: { _attachMockTerm?: (term: unknown) => void }) => {
      addon._attachMockTerm?.(this);
    });
    attachCustomKeyEventHandler = vi.fn();
    parser = { registerOscHandler: vi.fn() };
    onData = vi.fn();
    onBinary = vi.fn();
    onResize = vi.fn((cb: (size: { cols: number; rows: number }) => void) => {
      this.resizeListeners.push(cb);
    });
    onWriteParsed = vi.fn();
    onCursorMove = vi.fn();
    onScroll = vi.fn();
    open = vi.fn((el: HTMLElement) => {
      const root = document.createElement("div");
      el.appendChild(root);
      this.element = root;
    });
    write = vi.fn();
    paste = vi.fn();
    focus = vi.fn();
    dispose = vi.fn();
    resize = vi.fn((cols: number, rows: number) => {
      this.cols = cols;
      this.rows = rows;
      this.resizeListeners.forEach((cb) => cb({ cols, rows }));
    });
    options = {};
    buffer = { active: { viewportY: 0, cursorX: 0, cursorY: 0, baseY: 0, getLine: () => undefined } };
    scrollToLine = vi.fn();
    scrollToBottom = vi.fn();
  },
}));
vi.mock("@xterm/addon-fit", () => ({
  FitAddon: class {
    private term: { resize(cols: number, rows: number): void } | null = null;
    _attachMockTerm(term: { resize(cols: number, rows: number): void }) {
      this.term = term;
    }
    proposeDimensions = () => fitPropose();
    fit = () => {
      fitRun();
      const dims = proposedDims.current;
      if (dims && this.term) this.term.resize(dims.cols, dims.rows);
    };
  },
}));
vi.mock("@xterm/addon-webgl", () => ({
  WebglAddon: class {
    onContextLoss = vi.fn();
    dispose = vi.fn();
  },
}));
vi.mock("./paste", () => ({ confirmMultilinePaste: vi.fn(async () => true) }));
const writeClipboard = vi.hoisted(() => vi.fn(async (_text: string) => {}));
vi.mock("@/lib/clipboard", async (importActual) => ({
  ...(await importActual<typeof import("@/lib/clipboard")>()),
  writeClipboard,
}));
const toast = vi.hoisted(() => vi.fn());
vi.mock("@hatoba/ui", async (importActual) => ({ ...(await importActual<typeof import("@hatoba/ui")>()), toast }));
const writeText = vi.hoisted(() => vi.fn(async (_sid: string, _data: string) => {}));
const writeBytes = vi.hoisted(() => vi.fn(async (_sid: string, _data: number[]) => {}));
const suggestions = vi.hoisted(() => vi.fn());
const sshConnect = vi.hoisted(() => vi.fn(async () => "ssh-1"));
const sshDisconnect = vi.hoisted(() => vi.fn(async () => {}));
const sshResize = vi.hoisted(() => vi.fn(async () => {}));
const localOpen = vi.hoisted(() =>
  vi.fn(async (_id: string, _size: unknown, _onFrame: (frame: Uint8Array) => void) => "local-1"),
);
const localClose = vi.hoisted(() => vi.fn(async () => {}));
const localResize = vi.hoisted(() => vi.fn(async () => {}));
const telnetOpen = vi.hoisted(() => vi.fn(async () => "telnet-1"));
const telnetClose = vi.hoisted(() => vi.fn(async () => {}));
const telnetResize = vi.hoisted(() => vi.fn(async () => {}));
const serialOpen = vi.hoisted(() => vi.fn(async () => "serial-1"));
const serialClose = vi.hoisted(() => vi.fn(async () => {}));
const serialSendBreak = vi.hoisted(() => vi.fn(async () => {}));
vi.mock("@/ipc/api", async (importActual) => {
  const actual = await importActual<typeof import("@/ipc/api")>();
  const overrides: Record<string, unknown> = {
    ssh_write: writeText,
    ssh_write_bytes: writeBytes,
    ssh_suggestions: suggestions,
    ssh_connect: sshConnect,
    ssh_disconnect: sshDisconnect,
    ssh_resize: sshResize,
    local_open: localOpen,
    local_close: localClose,
    local_resize: localResize,
    telnet_open: telnetOpen,
    telnet_close: telnetClose,
    telnet_resize: telnetResize,
    serial_open: serialOpen,
    serial_close: serialClose,
    serial_send_break: serialSendBreak,
  };
  return {
    ...actual,
    api: new Proxy(actual.api, {
      get: (target, prop) =>
        typeof prop === "string" && prop in overrides ? overrides[prop] : Reflect.get(target, prop),
    }),
  };
});

let session: LiveSession;
const extraSessions: LiveSession[] = [];
beforeEach(() => {
  vi.clearAllMocks();
  resizeCallbacks.clear();
  proposedDims.current = { cols: 80, rows: 24 };
  fitPropose.mockImplementation(() => proposedDims.current);
  writeText.mockResolvedValue(undefined);
  writeBytes.mockResolvedValue(undefined);
  sshConnect.mockResolvedValue("ssh-1");
  localOpen.mockResolvedValue("local-1");
  telnetOpen.mockResolvedValue("telnet-1");
  serialOpen.mockResolvedValue("serial-1");
  vi.mocked(confirmMultilinePaste).mockResolvedValue(true);
  useApp.setState({ phase: "unlocked" });
  useTermSettings.setState((s) => ({
    settings: { ...s.settings, confirm_multiline_paste: true, suggest_commands: true },
  }));
  session = new LiveSession("paste-test", { hostId: "host", target: null });
  session.status = "connected";
});
afterEach(async () => {
  await session.dispose();
  while (extraSessions.length > 0) await extraSessions.pop()!.dispose();
});

describe("terminal paste", () => {
  it.each(["echo hello\n", "echo hello\r\n", "echo hello\r", "echo hello\n\n", "echo hello\r\n\r\n"])(
    "trims single-line trailing newlines in %j without asking",
    async (text) => {
      await session.paste(text);
      expect(confirmMultilinePaste).not.toHaveBeenCalled();
      expect(session.term.paste).toHaveBeenCalledWith("echo hello");
    },
  );

  it("preserves a single line's whitespace", async () => {
    await session.paste("  echo hello  \r\n");
    expect(session.term.paste).toHaveBeenCalledWith("  echo hello  ");
  });

  it.each(["echo one\necho two", "echo one\r\necho two\r\n", "echo one\recho two\r", "\necho two"])(
    "confirms and preserves multi-line text %j",
    async (text) => {
      await session.paste(text);
      expect(confirmMultilinePaste).toHaveBeenCalledWith(text);
      expect(session.term.paste).toHaveBeenCalledWith(text);
    },
  );

  it("does not paste when the user rejects multiple lines", async () => {
    vi.mocked(confirmMultilinePaste).mockResolvedValue(false);
    await session.paste("echo one\necho two");
    expect(session.term.paste).not.toHaveBeenCalled();
    expect(session.term.focus).toHaveBeenCalled();
  });

  it("still trims a single line when confirmation is disabled", async () => {
    useTermSettings.setState((s) => ({ settings: { ...s.settings, confirm_multiline_paste: false } }));
    await session.paste("echo hello\n");
    expect(session.term.paste).toHaveBeenCalledWith("echo hello");
    await session.paste("echo one\necho two\n");
    expect(session.term.paste).toHaveBeenLastCalledWith("echo one\necho two\n");
    expect(confirmMultilinePaste).not.toHaveBeenCalled();
  });

  it.each(["", "\n", "\r\n", "\n\n"])("ignores empty or newline-only text %j", async (text) => {
    await session.paste(text);
    expect(confirmMultilinePaste).not.toHaveBeenCalled();
    expect(session.term.paste).not.toHaveBeenCalled();
  });

  it("does not paste after the vault locks during confirmation", async () => {
    vi.mocked(confirmMultilinePaste).mockImplementation(async () => {
      useApp.setState({ phase: "locked" });
      return true;
    });
    await session.paste("echo one\necho two");
    expect(session.term.paste).not.toHaveBeenCalled();
  });

  it("does not paste after disconnecting during confirmation", async () => {
    vi.mocked(confirmMultilinePaste).mockImplementation(async () => {
      session.status = "disconnected";
      return true;
    });
    await session.paste("echo one\necho two");
    expect(session.term.paste).not.toHaveBeenCalled();
  });
});

describe("a command picked from the list", () => {
  const LINES = "cd /srv\ngit pull";
  const inScreen = (type: "normal" | "alternate", bracketedPasteMode: boolean) =>
    Object.assign(session.term, {
      modes: { bracketedPasteMode, applicationCursorKeysMode: false },
      buffer: { active: { ...session.term.buffer.active, type } },
    });

  it("goes in without asking where the shell holds a paste", async () => {
    inScreen("normal", true);
    await session.acceptListed(LINES);
    expect(confirmMultilinePaste).not.toHaveBeenCalled();
    expect(session.term.paste).toHaveBeenCalledWith(LINES);
  });

  it.each([
    ["the shell has no bracketed paste", "normal", false],
    ["a full-screen program such as tmux answers for the shell", "alternate", true],
  ] as const)("asks about several lines where %s", async (_case, type, bracketed) => {
    inScreen(type, bracketed);
    vi.mocked(confirmMultilinePaste).mockResolvedValueOnce(false);
    await session.acceptListed(LINES);
    expect(confirmMultilinePaste).toHaveBeenCalledWith(LINES);
    expect(session.term.paste).not.toHaveBeenCalled();
    await session.acceptListed(LINES);
    expect(session.term.paste).toHaveBeenCalledWith(LINES);
  });

  it("stays out when the vault locks while it asks", async () => {
    inScreen("normal", false);
    vi.mocked(confirmMultilinePaste).mockImplementation(async () => {
      useApp.setState({ phase: "locked" });
      return true;
    });
    await session.acceptListed(LINES);
    expect(session.term.paste).not.toHaveBeenCalled();
  });

  it("is typed at a prompt and pasted into a full-screen program when it has one line", async () => {
    inScreen("normal", true);
    await session.acceptListed("df -h");
    expect(session.term.paste).not.toHaveBeenCalled();
    inScreen("alternate", false);
    await session.acceptListed("df -h");
    expect(session.term.paste).toHaveBeenCalledWith("df -h");
    expect(confirmMultilinePaste).not.toHaveBeenCalled();
  });
});

describe("a program's clipboard request", () => {
  const osc52 = (data: string) => {
    const [id, handler] = vi.mocked(session.term.parser.registerOscHandler).mock.calls[0]!;
    expect(id).toBe(52);
    return handler(data);
  };

  it("copies the text the program sends", () => {
    expect(osc52("c;aGVsbG8=")).toBe(true);
    expect(writeClipboard).toHaveBeenCalledWith("hello");
  });

  it("takes a query without touching the clipboard", () => {
    expect(osc52("c;?")).toBe(true);
    expect(writeClipboard).not.toHaveBeenCalled();
    expect(writeBytes).not.toHaveBeenCalled();
  });

  it("says so when the clipboard refuses the text", async () => {
    writeClipboard.mockRejectedValueOnce(new Error("denied"));
    void osc52("c;aGVsbG8=");
    await vi.waitFor(() => expect(toast).toHaveBeenCalledWith(expect.any(String), "error"));
  });
});

describe("terminal binary input", () => {
  const binaryInput = () => vi.mocked(session.term.onBinary).mock.calls[0]![0];

  it("sends a legacy mouse report as its bytes, not UTF-8", () => {
    session.sessionId = "sid";
    // A left-button press at column 101, row 10: the column byte is 32 + 101 = 133.
    binaryInput()("[M *");
    expect(writeBytes).toHaveBeenCalledWith("sid", [27, 91, 77, 32, 133, 42]);
  });

  it("sends nothing while not connected", () => {
    session.sessionId = "sid";
    session.status = "disconnected";
    binaryInput()("[M *");
    expect(writeBytes).not.toHaveBeenCalled();
  });
});

describe("terminal search", () => {
  it("redraws highlighted matches in a new scheme's colors", () => {
    const findNext = vi.spyOn(session.search, "findNext").mockReturnValue(true);
    const clear = vi.spyOn(session.search, "clearDecorations").mockImplementation(() => {});
    const pick = (dark_scheme: string) =>
      useTermSettings.setState((s) => ({ settings: { ...s.settings, theme: "dark", dark_scheme } }));
    pick("hatoba-dark");
    session.find("ops", "next");
    session.applySettings();
    expect(findNext).toHaveBeenCalledTimes(1);

    Object.assign(session.term.buffer.active, { viewportY: 120 });
    pick("dracula");
    session.applySettings();
    expect(clear).toHaveBeenCalled();
    expect(findNext).toHaveBeenLastCalledWith("ops", {
      incremental: true,
      decorations: searchColors(schemeFor("dark", "dracula")),
    });
    expect(session.term.scrollToLine).toHaveBeenCalledWith(120);

    session.endFind();
    pick("nord");
    session.applySettings();
    expect(findNext).toHaveBeenCalledTimes(2);
  });
});

describe("what the server offers suggestions", () => {
  const connectAs = async (sid: string) => {
    const opened = session as unknown as { onConnected(sid: string, size: { cols: number; rows: number }): void };
    opened.onConnected(sid, { cols: 80, rows: 24 });
    await new Promise((resolve) => setTimeout(resolve, 0));
  };

  it("is read on each connection until the server refuses", async () => {
    suggestions.mockResolvedValue({ history: ["htop"], commands: ["ls"] });
    await connectAs("s1");
    expect(serverListsOf("paste-test").history).toEqual(["htop"]);
    suggestions.mockRejectedValue(appError("ssh", "the server refused to run the command", { ssh_kind: "channel" }));
    await connectAs("s2");
    expect(serverListsOf("paste-test").history).toEqual([]);
    await connectAs("s3");
    expect(suggestions.mock.calls).toEqual([["s1"], ["s2"]]);
  });

  it("is asked again after a timeout or a lost connection", async () => {
    suggestions.mockRejectedValue(appError("ssh", "the server did not answer in time", { ssh_kind: "other" }));
    await connectAs("s1");
    suggestions.mockRejectedValue(appError("ssh", "connection closed", { ssh_kind: "disconnected" }));
    await connectAs("s2");
    await connectAs("s3");
    expect(suggestions.mock.calls).toEqual([["s1"], ["s2"], ["s3"]]);
  });

  it("is not asked of a server that names another system", async () => {
    suggestions.mockResolvedValue(null);
    await connectAs("s1");
    await connectAs("s2");
    expect(suggestions.mock.calls).toEqual([["s1"]]);
  });

  it("lists paths unless the server names another system", async () => {
    const paths = vi.spyOn(PathLister.prototype, "connected");
    suggestions.mockRejectedValue(appError("ssh", "refused", { ssh_kind: "channel" }));
    await connectAs("s1");
    expect(paths).toHaveBeenLastCalledWith("s1");
    await connectAs("s2");
    expect(paths).toHaveBeenLastCalledWith("s2");
    session = new LiveSession("other-test", { hostId: "host", target: null });
    extraSessions.push(session);
    suggestions.mockResolvedValue(null);
    await connectAs("s3");
    expect(paths).toHaveBeenLastCalledWith(null);
    paths.mockRestore();
  });

  it("is not asked of a local shell or a Telnet server", async () => {
    const local = new LiveSession("local-test", { hostId: null, target: null, local: { id: "pwsh" } } as never);
    extraSessions.push(local);
    session = local;
    await connectAs("s1");
    const telnet = new LiveSession("telnet-test", { hostId: null, target: null, telnet: { hostId: "t" } } as never);
    extraSessions.push(telnet);
    session = telnet;
    await connectAs("s2");
    expect(suggestions).not.toHaveBeenCalled();
  });

  const pressListKey = (target: LiveSession) => {
    const handler = vi.mocked(target.term.attachCustomKeyEventHandler).mock.calls[0]![0];
    handler({
      type: "keydown",
      code: "Space",
      key: " ",
      ctrlKey: true,
      shiftKey: true,
      altKey: false,
      metaKey: false,
      isComposing: false,
      preventDefault: vi.fn(),
    } as unknown as KeyboardEvent);
  };

  it("defers fetching on connect when suggest_commands is off and drops stale lists on reconnect", async () => {
    suggestions.mockResolvedValue({ history: ["htop"], commands: ["ls"] });
    await connectAs("s1");
    expect(serverListsOf("paste-test").history).toEqual(["htop"]);

    useTermSettings.setState((s) => ({ settings: { ...s.settings, suggest_commands: false } }));
    suggestions.mockClear();
    await connectAs("s2");
    expect(suggestions).not.toHaveBeenCalled();
    expect(serverListsOf("paste-test").history).toEqual([]);

    // Unrelated settings updates do not trigger the fetch while suggest_commands stays off.
    useTermSettings.setState((s) => ({ settings: { ...s.settings, font_size: 16 } }));
    session.applySettings();
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(suggestions).not.toHaveBeenCalled();
  });

  it("fetches on first Ctrl+Shift+Space or listContext when suggest_commands is off and deduplicates per connection", async () => {
    useTermSettings.setState((s) => ({ settings: { ...s.settings, suggest_commands: false } }));
    suggestions.mockResolvedValue({ history: ["htop"], commands: ["ls"] });
    const paths = vi.spyOn(PathLister.prototype, "connected");

    await connectAs("s1");
    expect(suggestions).not.toHaveBeenCalled();
    expect(paths).toHaveBeenLastCalledWith(null);

    pressListKey(session);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(suggestions.mock.calls).toEqual([["s1"]]);
    expect(serverListsOf("paste-test").history).toEqual(["htop"]);
    expect(session.commandHistory()).toContain("htop");
    expect(paths).toHaveBeenLastCalledWith("s1");

    // Repeated opens or enabling suggest_commands on the same connection do not re-fetch.
    pressListKey(session);
    session.listContext();
    useTermSettings.setState((s) => ({ settings: { ...s.settings, suggest_commands: true } }));
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(suggestions.mock.calls).toEqual([["s1"]]);

    // Opening via listContext directly on a new connection fetches once.
    useTermSettings.setState((s) => ({ settings: { ...s.settings, suggest_commands: false } }));
    suggestions.mockClear();
    await connectAs("s2");
    expect(suggestions).not.toHaveBeenCalled();
    session.listContext();
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(suggestions.mock.calls).toEqual([["s2"]]);
    paths.mockRestore();
  });

  it("fetches and runs the path-suggestion OS check when suggest_commands is turned on", async () => {
    useTermSettings.setState((s) => ({ settings: { ...s.settings, suggest_commands: false } }));
    const paths = vi.spyOn(PathLister.prototype, "connected");
    suggestions.mockResolvedValue({ history: ["df -h"], commands: ["df"] });

    await connectAs("s1");
    expect(suggestions).not.toHaveBeenCalled();
    expect(paths).toHaveBeenLastCalledWith(null);

    useTermSettings.setState((s) => ({ settings: { ...s.settings, suggest_commands: true } }));
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(suggestions.mock.calls).toEqual([["s1"]]);
    expect(serverListsOf("paste-test").commands).toEqual(["df"]);
    expect(paths).toHaveBeenLastCalledWith("s1");

    // Other-OS server (returns null): turning suggest_commands on records otherSystem and keeps paths disabled.
    await session.dispose();
    useTermSettings.setState((s) => ({ settings: { ...s.settings, suggest_commands: false } }));
    session = new LiveSession("other-deferred", { hostId: "host", target: null });
    suggestions.mockReset();
    suggestions.mockResolvedValue(null);
    await connectAs("s2");
    expect(suggestions).not.toHaveBeenCalled();

    useTermSettings.setState((s) => ({ settings: { ...s.settings, suggest_commands: true } }));
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(suggestions.mock.calls).toEqual([["s2"]]);
    expect(paths).toHaveBeenLastCalledWith(null);

    // Refused exec stays remembered on reconnect even when suggest_commands starts off, and arms paths once enabled.
    await session.dispose();
    session = new LiveSession("refused-deferred", { hostId: "host", target: null });
    suggestions.mockReset();
    suggestions.mockRejectedValue(appError("ssh", "refused", { ssh_kind: "channel" }));
    await connectAs("s3");
    expect(suggestions.mock.calls).toEqual([["s3"]]);
    expect(paths).toHaveBeenLastCalledWith("s3");

    useTermSettings.setState((s) => ({ settings: { ...s.settings, suggest_commands: false } }));
    await connectAs("s4");
    expect(paths).toHaveBeenLastCalledWith(null);
    useTermSettings.setState((s) => ({ settings: { ...s.settings, suggest_commands: true } }));
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(suggestions.mock.calls).toEqual([["s3"]]);
    expect(paths).toHaveBeenLastCalledWith("s4");
    paths.mockRestore();
  });

  it("fetches independently per tab rather than caching per host", async () => {
    useTermSettings.setState((s) => ({ settings: { ...s.settings, suggest_commands: false } }));
    suggestions.mockResolvedValue({ history: ["htop"], commands: ["ls"] });
    const tabA = new LiveSession("tab-a", { hostId: "host", target: null });
    const tabB = new LiveSession("tab-b", { hostId: "host", target: null });
    extraSessions.push(tabA, tabB);
    (tabA as unknown as { onConnected(sid: string, size: { cols: number; rows: number }): void }).onConnected("sa", {
      cols: 80,
      rows: 24,
    });
    (tabB as unknown as { onConnected(sid: string, size: { cols: number; rows: number }): void }).onConnected("sb", {
      cols: 80,
      rows: 24,
    });
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(suggestions).not.toHaveBeenCalled();

    pressListKey(tabA);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(suggestions.mock.calls).toEqual([["sa"]]);

    pressListKey(tabB);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(suggestions.mock.calls).toEqual([["sa"], ["sb"]]);
  });
});

describe("hidden tab resize", () => {
  const opened: LiveSession[] = [];
  let container: HTMLDivElement;

  const makeContainer = (width = 1000) => {
    const el = document.createElement("div");
    Object.defineProperty(el, "clientWidth", { value: width, configurable: true });
    document.body.appendChild(el);
    return el;
  };

  const openAttached = async (tabId: string, source: ConstructorParameters<typeof LiveSession>[1]) => {
    const s = new LiveSession(tabId, source);
    opened.push(s);
    s.attach(container);
    await Promise.resolve();
    await Promise.resolve();
    s.setActive(true);
    fitPropose.mockClear();
    fitRun.mockClear();
    sshResize.mockClear();
    localResize.mockClear();
    telnetResize.mockClear();
    return s;
  };

  beforeEach(() => {
    vi.useFakeTimers();
    suggestions.mockResolvedValue(null);
    container = makeContainer(1000);
  });

  afterEach(async () => {
    while (opened.length > 0) {
      await opened.pop()!.dispose();
    }
    container.remove();
    vi.useRealTimers();
  });

  it("defers container resizes while hidden and fits once on re-activation", async () => {
    const s = await openAttached("ssh-hide", { hostId: "host", target: null });
    s.setActive(false);

    proposedDims.current = { cols: 64, rows: 24 };
    resizeCallbacks.get(container)?.();
    proposedDims.current = { cols: 72, rows: 28 };
    resizeCallbacks.get(container)?.();
    vi.advanceTimersByTime(200);

    expect(fitPropose).not.toHaveBeenCalled();
    expect(fitRun).not.toHaveBeenCalled();
    expect(sshResize).not.toHaveBeenCalled();

    s.setActive(true);
    expect(fitPropose).toHaveBeenCalledTimes(1);
    expect(fitRun).toHaveBeenCalledTimes(1);
    expect(sshResize).toHaveBeenCalledTimes(1);
    expect(sshResize).toHaveBeenCalledWith("ssh-1", 72, 28);
  });

  it("sends a serial tab no size, and Break only while it is open", async () => {
    const s = await openAttached("serial-break", { hostId: null, target: null, serial: { hostId: "s1" } });
    expect(serialOpen).toHaveBeenCalledWith("s1", expect.any(Function));
    proposedDims.current = { cols: 90, rows: 30 };
    resizeCallbacks.get(container)?.();
    vi.advanceTimersByTime(200);
    expect(fitRun).toHaveBeenCalled();
    expect(sshResize).not.toHaveBeenCalled();

    await s.sendBreak();
    expect(serialSendBreak).toHaveBeenCalledWith("serial-1");
    await s.disconnect();
    await s.sendBreak();
    expect(serialSendBreak).toHaveBeenCalledTimes(1);
  });

  it("sends no resize on hidden local and telnet tabs until re-activated", async () => {
    const local = await openAttached("local-hide", {
      hostId: null,
      target: null,
      local: { id: "bash", name: "Bash", kind: "unix" },
    });
    local.setActive(false);

    proposedDims.current = { cols: 60, rows: 20 };
    resizeCallbacks.get(container)?.();
    vi.advanceTimersByTime(200);
    expect(localResize).not.toHaveBeenCalled();

    local.setActive(true);
    expect(localResize).toHaveBeenCalledTimes(1);
    expect(localResize).toHaveBeenCalledWith("local-1", 60, 20);

    proposedDims.current = { cols: 80, rows: 24 };
    const telnet = await openAttached("telnet-hide", {
      hostId: null,
      target: null,
      telnet: { hostId: "t1" },
    });
    telnet.setActive(false);

    proposedDims.current = { cols: 90, rows: 30 };
    resizeCallbacks.get(container)?.();
    vi.advanceTimersByTime(200);
    expect(telnetResize).not.toHaveBeenCalled();

    telnet.setActive(true);
    expect(telnetResize).toHaveBeenCalledTimes(1);
    expect(telnetResize).toHaveBeenCalledWith("telnet-1", 90, 30);
  });

  it("does not reflow or resize when returning to the original size after visiting Home", async () => {
    const s = await openAttached("home-roundtrip", { hostId: "host", target: null });
    s.setActive(false);

    // Home rail narrows .body, then unmounts when returning to the tab.
    proposedDims.current = { cols: 62, rows: 24 };
    resizeCallbacks.get(container)?.();
    vi.advanceTimersByTime(200);
    expect(fitRun).not.toHaveBeenCalled();
    expect(sshResize).not.toHaveBeenCalled();

    proposedDims.current = { cols: 80, rows: 24 };
    s.setActive(true);
    expect(fitPropose).toHaveBeenCalledTimes(1);
    expect(fitRun).not.toHaveBeenCalled();
    expect(sshResize).not.toHaveBeenCalled();
  });

  it("skips fitNow on re-activation when nothing changed while hidden", async () => {
    const s = await openAttached("no-resize", { hostId: "host", target: null });
    s.setActive(false);
    s.setActive(true);

    expect(fitPropose).not.toHaveBeenCalled();
    expect(fitRun).not.toHaveBeenCalled();
    expect(sshResize).not.toHaveBeenCalled();
  });

  it("cancels a pending resize timer when hidden and applies it when shown again", async () => {
    const s = await openAttached("pending-timer", { hostId: "host", target: null });

    proposedDims.current = { cols: 96, rows: 30 };
    resizeCallbacks.get(container)?.();
    vi.advanceTimersByTime(20);
    s.setActive(false);
    vi.advanceTimersByTime(200);

    expect(fitRun).not.toHaveBeenCalled();
    expect(sshResize).not.toHaveBeenCalled();

    s.setActive(true);
    expect(fitRun).toHaveBeenCalledTimes(1);
    expect(sshResize).toHaveBeenCalledTimes(1);
    expect(sshResize).toHaveBeenCalledWith("ssh-1", 96, 30);
  });

  it("defers font and settings fits while hidden until re-activation", async () => {
    let resolveFonts!: () => void;
    const fontsReady = new Promise<void>((res) => {
      resolveFonts = res;
    });
    const prevFonts = Object.getOwnPropertyDescriptor(document, "fonts");
    Object.defineProperty(document, "fonts", { value: { ready: fontsReady }, configurable: true });
    try {
      const s = await openAttached("fonts-settings", { hostId: "host", target: null });
      s.setActive(false);

      proposedDims.current = { cols: 70, rows: 22 };
      resolveFonts();
      await Promise.resolve();
      await Promise.resolve();
      s.applySettings();
      vi.advanceTimersByTime(200);

      expect(fitRun).not.toHaveBeenCalled();
      expect(sshResize).not.toHaveBeenCalled();

      s.setActive(true);
      expect(fitRun).toHaveBeenCalledTimes(1);
      expect(sshResize).toHaveBeenCalledTimes(1);
      expect(sshResize).toHaveBeenCalledWith("ssh-1", 70, 22);
    } finally {
      if (prevFonts) Object.defineProperty(document, "fonts", prevFonts);
      else Reflect.deleteProperty(document, "fonts");
    }
  });

  it("measures initial size on first attach before setActive, but defers hidden re-attach", async () => {
    proposedDims.current = { cols: 120, rows: 40 };
    const s = new LiveSession("initial-measure", { hostId: "host", target: null });
    opened.push(s);
    s.attach(container);
    await Promise.resolve();
    await Promise.resolve();

    expect(sshConnect).toHaveBeenCalledWith(
      "host",
      { cols: 120, rows: 40, password: null, passphrase: null },
      expect.any(Function),
    );

    s.setActive(true);
    s.setActive(false);
    fitPropose.mockClear();
    fitRun.mockClear();
    sshResize.mockClear();

    s.detach(container);
    proposedDims.current = { cols: 90, rows: 30 };
    s.attach(container);
    expect(fitPropose).not.toHaveBeenCalled();
    expect(fitRun).not.toHaveBeenCalled();
    expect(sshResize).not.toHaveBeenCalled();

    s.setActive(true);
    expect(fitRun).toHaveBeenCalledTimes(1);
    expect(sshResize).toHaveBeenCalledWith("ssh-1", 90, 30);
  });
});

describe("FIFO write queue, outputDecoder reset, and option diffing", () => {
  it("serializes writes in FIFO order, coalesces queued text, and rejects pending sendInput on disconnect", async () => {
    const resolvers: (() => void)[] = [];
    const sent: Array<["text", string] | ["bytes", number[]]> = [];
    writeText.mockImplementation((_sid: string, data: string) => {
      sent.push(["text", data]);
      return new Promise<void>((r) => resolvers.push(r));
    });
    writeBytes.mockImplementation((_sid: string, data: number[]) => {
      sent.push(["bytes", data]);
      return new Promise<void>((r) => resolvers.push(r));
    });

    const onData = vi.mocked(session.term.onData).mock.calls[0][0];
    const onBinary = vi.mocked(session.term.onBinary).mock.calls[0][0];
    session.sessionId = "ssh-q";
    session.status = "connected";

    onData("a");
    onData("b");
    onData("c");
    onBinary("\x01\x02");
    const pendingSend = session.sendInput("d");

    // Only the first write is in flight until it settles.
    expect(sent).toEqual([["text", "a"]]);

    resolvers.shift()!();
    await Promise.resolve();
    await Promise.resolve();
    expect(sent).toEqual([
      ["text", "a"],
      ["text", "bc"],
    ]);

    resolvers.shift()!();
    await Promise.resolve();
    await Promise.resolve();
    expect(sent).toEqual([
      ["text", "a"],
      ["text", "bc"],
      ["bytes", [1, 2]],
    ]);

    // Disconnect while binary write is in flight: queued sendInput rejects instead of hanging.
    const disconnecting = session.disconnect();
    await expect(pendingSend).rejects.toMatchObject({ detail: expect.stringContaining("not connected") });
    resolvers.shift()!();
    await disconnecting;
  });

  it("does not stall writes after reconnect when an old session's write never settles", async () => {
    const resolvers: (() => void)[] = [];
    const sent: Array<[string, string]> = [];
    writeText.mockImplementation((sid: string, data: string) => {
      sent.push([sid, data]);
      return new Promise<void>((r) => resolvers.push(r));
    });

    const onData = vi.mocked(session.term.onData).mock.calls[0][0];
    session.sessionId = "ssh-old";
    session.status = "connected";
    onData("stuck");
    expect(sent).toEqual([["ssh-old", "stuck"]]);

    // Reconnect while the old write is still hanging.
    useVaultData.setState({ hosts: [{ id: "host" } as HostView] });
    sshConnect.mockResolvedValueOnce("ssh-new");
    suggestions.mockResolvedValue({ history: [], commands: [] });
    await session.reconnect(async () => ({ password: null, passphrase: null }));
    expect(session.sessionId).toBe("ssh-new");

    onData("fresh");
    expect(sent).toEqual([
      ["ssh-old", "stuck"],
      ["ssh-new", "fresh"],
    ]);

    // Settling the old hung write must not clear the new session's in-flight lock.
    onData("queued");
    resolvers[0]();
    await Promise.resolve();
    await Promise.resolve();
    expect(sent).toEqual([
      ["ssh-old", "stuck"],
      ["ssh-new", "fresh"],
    ]);

    resolvers[1]();
    await Promise.resolve();
    await Promise.resolve();
    expect(sent).toEqual([
      ["ssh-old", "stuck"],
      ["ssh-new", "fresh"],
      ["ssh-new", "queued"],
    ]);
    resolvers[2]();
  });

  it("drops a queued sendInput when its AbortSignal aborts before the write starts", async () => {
    const resolvers: (() => void)[] = [];
    const sent: string[] = [];
    writeText.mockImplementation((_sid: string, data: string) => {
      sent.push(data);
      return new Promise<void>((r) => resolvers.push(r));
    });

    const onData = vi.mocked(session.term.onData).mock.calls[0][0];
    session.sessionId = "ssh-abort";
    session.status = "connected";

    onData("in-flight");
    onData("user-queued");
    const ctrl = new AbortController();
    const abortedSend = session.sendInput("rm -rf /tmp/test\r", ctrl.signal);

    ctrl.abort();
    await expect(abortedSend).rejects.toMatchObject({ detail: expect.stringContaining("aborted") });

    resolvers.shift()!();
    await Promise.resolve();
    await Promise.resolve();
    resolvers.shift()?.();
    await Promise.resolve();
    await Promise.resolve();
    expect(sent).toEqual(["in-flight", "user-queued"]);
  });

  it("does not coalesce a standalone Escape with the next keystroke during a backlog", async () => {
    const resolvers: (() => void)[] = [];
    const sent: string[] = [];
    writeText.mockImplementation((_sid: string, data: string) => {
      sent.push(data);
      return new Promise<void>((r) => resolvers.push(r));
    });

    const onData = vi.mocked(session.term.onData).mock.calls[0][0];
    session.sessionId = "telnet-esc";
    session.status = "connected";

    onData("busy");
    onData("\x1b");
    onData("a");
    onData("b");

    while (resolvers.length > 0) {
      resolvers.shift()!();
      await Promise.resolve();
      await Promise.resolve();
    }
    expect(sent).toEqual(["busy", "\x1b", "ab"]);
  });

  it("resets outputDecoder on reconnect so truncated UTF-8 bytes do not corrupt the new session", async () => {
    const frames: Array<(frame: Uint8Array) => void> = [];
    localOpen.mockImplementation(async (_id, _size, onFrame: (f: Uint8Array) => void) => {
      frames.push(onFrame);
      return `local-${frames.length}`;
    });

    const container = document.createElement("div");
    Object.defineProperty(container, "clientWidth", { value: 600, configurable: true });
    document.body.appendChild(container);
    const s = new LiveSession("utf8-reset", {
      hostId: null,
      target: null,
      local: { id: "sh", name: "sh", kind: "unix" },
    });
    extraSessions.push(s);
    const output: string[] = [];
    s.onOutput((chunk) => {
      if (typeof chunk === "string") output.push(chunk);
    });

    s.attach(container);
    await Promise.resolve();
    await Promise.resolve();
    // Send leading 2 bytes of 3-byte UTF-8 character '中' (E4 B8 AD) right before disconnect.
    frames[0](new Uint8Array([0, 0xe4, 0xb8]));

    await s.reconnect(async () => ({ password: null, passphrase: null }));
    frames[1](new Uint8Array([0, 0x41])); // 'A'

    expect(output.at(-1)).toBe("A");
    container.remove();
  });

  it("only assigns changed xterm options in applySettings so unchanged themes do not rebuild the glyph atlas", () => {
    const writes: string[] = [];
    const target = { ...session.term.options };
    session.term.options = new Proxy(target, {
      set(obj, prop, value) {
        writes.push(String(prop));
        (obj as Record<string | symbol, unknown>)[prop] = value;
        return true;
      },
    });

    // Toggling an unrelated setting (suggest_commands) writes zero xterm options.
    useTermSettings.setState((st) => ({ settings: { ...st.settings, suggest_commands: false } }));
    session.applySettings();
    expect(writes).toEqual([]);

    // Changing only font_size writes only fontSize, leaving theme untouched.
    useTermSettings.setState((st) => ({ settings: { ...st.settings, font_size: st.settings.font_size + 2 } }));
    session.applySettings();
    expect(writes).toEqual(["fontSize"]);
  });
});
