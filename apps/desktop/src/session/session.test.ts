import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useApp } from "@/app/store";
import { appError } from "@/ipc/api";
import { confirmMultilinePaste } from "./paste";
import { schemeFor, searchColors } from "./schemes";
import { serverListsOf } from "./history";
import { PathLister } from "./pathSuggest";
import { LiveSession } from "./session";
import { useTermSettings } from "./theme";

vi.hoisted(() => {
  Object.defineProperty(window, "matchMedia", {
    value: () => ({ matches: false, addEventListener() {} }),
    configurable: true,
  });
});

vi.mock("@xterm/xterm", () => ({
  Terminal: class {
    loadAddon = vi.fn();
    attachCustomKeyEventHandler = vi.fn();
    parser = { registerOscHandler: vi.fn() };
    onData = vi.fn();
    onBinary = vi.fn();
    onResize = vi.fn();
    onWriteParsed = vi.fn();
    onCursorMove = vi.fn();
    onScroll = vi.fn();
    paste = vi.fn();
    focus = vi.fn();
    dispose = vi.fn();
    options = {};
    buffer = { active: { viewportY: 0 } };
    scrollToLine = vi.fn();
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
const writeBytes = vi.hoisted(() => vi.fn(async () => {}));
const suggestions = vi.hoisted(() => vi.fn());
vi.mock("@/ipc/api", async (importActual) => {
  const actual = await importActual<typeof import("@/ipc/api")>();
  return {
    ...actual,
    api: new Proxy(actual.api, {
      get: (target, prop) =>
        prop === "ssh_write_bytes" ? writeBytes : prop === "ssh_suggestions" ? suggestions : Reflect.get(target, prop),
    }),
  };
});

let session: LiveSession;
const extraSessions: LiveSession[] = [];
beforeEach(() => {
  vi.clearAllMocks();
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
