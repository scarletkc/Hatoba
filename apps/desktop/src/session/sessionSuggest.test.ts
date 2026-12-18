import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { Terminal } from "@xterm/xterm";
import { useVaultData } from "@/app/data";
import { addToHistory, forgetHistory } from "./history";
import { SessionSuggestions, certainCellWidth, type Suggestion } from "./sessionSuggest";
import type { SuggestBuffer, SuggestCell, SuggestLine } from "./suggest";
import { useTermSettings } from "./theme";

vi.hoisted(() => {
  Object.defineProperty(window, "matchMedia", {
    value: () => ({ matches: false, addEventListener() {} }),
    configurable: true,
  });
});

/** Characters the tests type or draw, with the width a real xterm gives each. */
const MEASURED = [
  ...Array.from({ length: 0x7f - 0x20 }, (_, i) => String.fromCharCode(0x20 + i)),
  ..."你好世界",
  "\u{1F680}", // 🚀
  "\u0301", // combining acute accent
  "\u4dc0",
  "\u4dff",
  "\ufe10",
  "\ufe19",
  "\ufe50",
  "\ufe6f",
  "\u303f",
  "\u302a",
  "\u3099",
];
const widths = new Map<string, number>();
let xterm: Terminal;

function xtermWrite(data: string): Promise<void> {
  return new Promise((resolve) => xterm.write(data, resolve));
}

/** The column the cursor moves by when the text is written on an empty line. */
async function measure(text: string): Promise<number> {
  await xtermWrite("\r\x1b[2K" + text);
  return xterm.buffer.active.cursorX;
}

beforeAll(async () => {
  xterm = new Terminal({ cols: 40, rows: 4, allowProposedApi: true });
  const base = await measure("e");
  for (const ch of MEASURED) {
    // A combining mark is measured after a base character, as it is typed.
    widths.set(ch, /\p{M}/u.test(ch) ? (await measure("e" + ch)) - base : await measure(ch));
  }
});

afterAll(() => xterm.dispose());

function widthOf(ch: string): number {
  const width = widths.get(ch);
  if (width === undefined) throw new Error(`no measured width for U+${ch.codePointAt(0)!.toString(16)}`);
  return width;
}

function cellWidth(text: string): number {
  let width = 0;
  for (const ch of text) width += widthOf(ch);
  return width;
}

function makeLine(text: string, cols: number): SuggestLine {
  const cells: Array<{ chars: string; width: number }> = [];
  for (const ch of text) {
    const w = widthOf(ch);
    if (w === 0) {
      const last = cells.findLast((c) => c.width > 0);
      if (last) last.chars += ch;
      continue;
    }
    if (cells.length + w > cols) break;
    cells.push({ chars: ch, width: w });
    if (w === 2) cells.push({ chars: "", width: 0 });
  }
  while (cells.length < cols) cells.push({ chars: "", width: 1 });
  const cellAt = (x: number): SuggestCell => ({
    getChars: () => cells[x]?.chars ?? "",
    getWidth: () => cells[x]?.width ?? 1,
    isDim: () => 0,
    isFgPalette: () => false,
    getFgColor: () => 0,
  });
  return {
    isWrapped: false,
    length: cols,
    translateToString: (trimRight = false, start = 0, end = cols) => {
      let out = "";
      for (let x = start; x < Math.min(end, cols); x++) {
        const c = cells[x]!;
        if (c.width === 0) continue;
        out += c.chars === "" ? " " : c.chars;
      }
      return trimRight ? out.trimEnd() : out;
    },
    getCell: (x) => (x >= 0 && x < cols ? cellAt(x) : undefined),
  };
}

function makeKey(key: string, opts: Partial<KeyboardEvent> = {}): KeyboardEvent {
  return {
    type: "keydown",
    key,
    code: key === " " ? "Space" : key,
    ctrlKey: false,
    altKey: false,
    metaKey: false,
    shiftKey: false,
    isComposing: false,
    preventDefault: vi.fn(),
    ...opts,
  } as unknown as KeyboardEvent;
}

function createHarness({ cols = 40, history = ["git status"] }: { cols?: number; history?: string[] } = {}) {
  let buffer: SuggestBuffer = {
    type: "normal",
    baseY: 0,
    viewportY: 0,
    cursorX: 2,
    cursorY: 0,
    getLine: (y) => (y === 0 ? makeLine("$ ", cols) : undefined),
  };
  let connected = true;
  const written: string[] = [];
  const pasted: string[] = [];
  const owner = { key: "tab:ghost-test", saved: false };
  for (const cmd of [...history].reverse()) addToHistory(owner, cmd);

  const term = {
    cols,
    rows: 24,
    modes: { applicationCursorKeysMode: false },
    buffer: {
      get active() {
        return buffer;
      },
    },
    focus: vi.fn(),
    paste: (text: string) => pasted.push(text),
  } as unknown as Terminal;

  const suggest: SessionSuggestions = new SessionSuggestions({
    tabId: "ghost-test",
    term,
    history: () => owner,
    isConnected: () => connected,
    isOpened: () => true,
    isDisposed: () => false,
    isSsh: () => false,
    sessionId: () => "sid-1",
    write: (data: string) => {
      written.push(data);
      suggest.onInput(data);
      suggest.afterInputSent(data);
    },
  });

  const rafQueue: FrameRequestCallback[] = [];
  const rafSpy = vi.spyOn(globalThis, "requestAnimationFrame").mockImplementation((cb) => {
    rafQueue.push(cb);
    return rafQueue.length;
  });
  const cafSpy = vi.spyOn(globalThis, "cancelAnimationFrame").mockImplementation(() => {});

  const flushFrame = () => {
    while (rafQueue.length > 0) rafQueue.shift()!(0);
  };

  const setScreen = (
    text: string,
    {
      cursorX = cellWidth(text),
      cursorY = 0,
      type = "normal" as "normal" | "alternate",
      baseY = 0,
      viewportY = 0,
    } = {},
  ) => {
    const line = makeLine(text, cols);
    buffer = {
      type,
      baseY,
      viewportY,
      cursorX,
      cursorY,
      getLine: (y) => (y === baseY + cursorY ? line : undefined),
    };
  };

  const type = (data: string) => {
    suggest.onInput(data);
    suggest.afterInputSent(data);
  };

  const echo = (text: string, opts?: Parameters<typeof setScreen>[1]) => {
    setScreen(text, opts);
    suggest.onWriteParsed();
  };

  return {
    suggest,
    written,
    pasted,
    type,
    echo,
    setScreen,
    flushFrame,
    setConnected: (next: boolean) => {
      connected = next;
    },
    cleanup: () => {
      suggest.dispose();
      rafSpy.mockRestore();
      cafSpy.mockRestore();
    },
  };
}

describe("SessionSuggestions ghost text while echoing", () => {
  let cleanup: (() => void) | null = null;

  beforeEach(() => {
    forgetHistory();
    useTermSettings.setState((s) => ({ settings: { ...s.settings, suggest_commands: true } }));
  });

  afterEach(() => {
    cleanup?.();
    cleanup = null;
  });

  it("keeps remaining ghost text shifted right while a matching prefix echoes without blinking to null", () => {
    const h = createHarness({ history: ["git status"] });
    cleanup = h.cleanup;

    // Type 'g' and let it echo so the first suggestion appears.
    h.type("g");
    h.echo("$ g");
    h.flushFrame();
    expect(h.suggest.current).toEqual({ rest: "it status", x: 3, y: 0 });

    const seen: Array<Suggestion | null> = [];
    h.suggest.subscribe(() => seen.push(h.suggest.current));

    // Type 'i' before echo arrives: ghost shifts right instead of clearing to null.
    h.type("i");
    expect(h.suggest.current).toEqual({ rest: "t status", x: 4, y: 0 });
    h.flushFrame();
    expect(h.suggest.current).toEqual({ rest: "t status", x: 4, y: 0 });

    // Real echo of 'i' arrives: stays identical without extra flicker or notification.
    h.echo("$ gi");
    h.flushFrame();
    expect(h.suggest.current).toEqual({ rest: "t status", x: 4, y: 0 });
    expect(seen).toEqual([{ rest: "t status", x: 4, y: 0 }]);
  });

  it("keeps ArrowRight and End pressed before the echo and accepts once it lands", () => {
    const h = createHarness({ history: ["git status"] });
    cleanup = h.cleanup;

    h.type("g");
    h.echo("$ g");
    h.flushFrame();
    expect(h.suggest.current).toEqual({ rest: "it status", x: 3, y: 0 });

    // Type 'i': the ghost stays drawn; the key neither reaches the shell nor accepts yet.
    h.type("i");
    expect(h.suggest.current).toEqual({ rest: "t status", x: 4, y: 0 });
    expect(h.suggest.handleKey(makeKey("ArrowRight"), false)).toBe(true);
    expect(h.suggest.handleKey(makeKey("ArrowRight"), false)).toBe(true);
    expect(h.written).toEqual([]);

    // Once 'i' echoes, the rest is sent once.
    h.echo("$ gi");
    expect(h.written).toEqual(["t status"]);

    // End, and Ctrl+ArrowRight for a word, the same way.
    h.echo("$ g");
    h.flushFrame();
    h.type("i");
    expect(h.suggest.handleKey(makeKey("End"), false)).toBe(true);
    h.echo("$ gi");
    expect(h.written).toEqual(["t status", "t status"]);

    h.echo("$ g");
    h.flushFrame();
    h.type("i");
    expect(h.suggest.handleKey(makeKey("ArrowRight", { ctrlKey: true }), false)).toBe(true);
    h.echo("$ gi");
    expect(h.written).toEqual(["t status", "t status", "t"]);
    expect(h.suggest.current).toEqual({ rest: " status", x: 5, y: 0 });
  });

  it("drops a key pressed before the echo when the echo differs or more is typed, not on a partial echo", () => {
    const h = createHarness({ history: ["git status", "gX other"] });
    cleanup = h.cleanup;

    h.type("g");
    h.echo("$ g");
    h.flushFrame();

    h.type("i");
    expect(h.suggest.handleKey(makeKey("ArrowRight"), false)).toBe(true);
    h.echo("$ gX");
    expect(h.written).toEqual([]);
    h.flushFrame();
    expect(h.suggest.current).toEqual({ rest: " other", x: 4, y: 0 });

    h.echo("$ g");
    h.flushFrame();
    h.type("i");
    expect(h.suggest.handleKey(makeKey("ArrowRight"), false)).toBe(true);
    h.type("t");
    h.echo("$ git");
    h.flushFrame();
    expect(h.written).toEqual([]);
    expect(h.suggest.current).toEqual({ rest: " status", x: 5, y: 0 });

    // A partial echo keeps it waiting for the rest.
    h.echo("$ g");
    h.flushFrame();
    h.type("i");
    h.type("t");
    expect(h.suggest.handleKey(makeKey("ArrowRight"), false)).toBe(true);
    h.echo("$ gi");
    expect(h.written).toEqual([]);
    h.echo("$ git");
    expect(h.written).toEqual([" status"]);

    // With no ghost drawn the key goes to the shell.
    h.type("x");
    expect(h.suggest.current).toBeNull();
    expect(h.suggest.handleKey(makeKey("ArrowRight"), false)).toBe(false);
  });

  it("handles multiple keystrokes in flight with partial echoes and interleaved typing", () => {
    const h = createHarness({ history: ["git status"] });
    cleanup = h.cleanup;

    h.type("g");
    h.echo("$ g");
    h.flushFrame();

    h.type("i");
    h.type("t");
    h.type(" ");
    expect(h.suggest.current).toEqual({ rest: "status", x: 6, y: 0 });

    // Partial echo 'i' arrives first: must stay waiting for 't ' and keep ghost at x=6.
    h.echo("$ gi");
    h.flushFrame();
    expect(h.suggest.current).toEqual({ rest: "status", x: 6, y: 0 });

    // User types 's' before 't ' finishes echoing.
    h.type("s");
    expect(h.suggest.current).toEqual({ rest: "tatus", x: 7, y: 0 });

    // 't ' echoes, then 's' echoes.
    h.echo("$ git ");
    h.flushFrame();
    expect(h.suggest.current).toEqual({ rest: "tatus", x: 7, y: 0 });
    expect(h.written).toEqual([]);

    h.echo("$ git s");
    h.flushFrame();
    expect(h.suggest.current).toEqual({ rest: "tatus", x: 7, y: 0 });
    expect(h.suggest.handleKey(makeKey("ArrowRight"), false)).toBe(true);
    expect(h.written).toEqual(["tatus"]);
  });

  it("shifts remaining ghost text on word accept and holds a second accept until echoed", () => {
    const h = createHarness({ history: ["git commit -m fix"] });
    cleanup = h.cleanup;

    h.type("g");
    h.echo("$ g");
    h.flushFrame();
    expect(h.suggest.current).toEqual({ rest: "it commit -m fix", x: 3, y: 0 });

    expect(h.suggest.handleKey(makeKey("ArrowRight", { ctrlKey: true }), false)).toBe(true);
    expect(h.written).toEqual(["it"]);
    expect(h.suggest.current).toEqual({ rest: " commit -m fix", x: 5, y: 0 });

    // Second Ctrl+Right before 'it' echoes waits for the echo.
    expect(h.suggest.handleKey(makeKey("ArrowRight", { ctrlKey: true }), false)).toBe(true);
    expect(h.written).toEqual(["it"]);

    h.echo("$ git");
    expect(h.written).toEqual(["it", " commit"]);
    expect(h.suggest.current).toEqual({ rest: " -m fix", x: 12, y: 0 });
  });

  it("clears ghost text on non-matching chars, control chars, or completing the full rest", () => {
    const h = createHarness({ history: ["git"] });
    cleanup = h.cleanup;

    h.type("g");
    h.echo("$ g");
    h.flushFrame();
    expect(h.suggest.current).toEqual({ rest: "it", x: 3, y: 0 });

    // Non-matching char clears immediately.
    h.type("x");
    expect(h.suggest.current).toBeNull();

    // Restore to "$ gi" with rest "t".
    h.echo("$ gi");
    h.flushFrame();
    expect(h.suggest.current).toEqual({ rest: "t", x: 4, y: 0 });

    // Completing the entire suggestion leaves nothing to draw.
    h.type("t");
    expect(h.suggest.current).toBeNull();

    // Control character clears immediately.
    h.echo("$ g");
    h.flushFrame();
    expect(h.suggest.current).toEqual({ rest: "it", x: 3, y: 0 });
    h.type("\x7f");
    expect(h.suggest.current).toBeNull();
  });

  it("reconciles cleanly on onWriteParsed when echo diverges", () => {
    const h = createHarness({ history: ["git status", "gX other"] });
    cleanup = h.cleanup;

    h.type("g");
    h.echo("$ g");
    h.flushFrame();
    expect(h.suggest.current).toEqual({ rest: "it status", x: 3, y: 0 });

    h.type("i");
    expect(h.suggest.current).toEqual({ rest: "t status", x: 4, y: 0 });

    // Server echoes 'X' instead of 'i': stale optimistic ghost clears synchronously before rAF.
    h.echo("$ gX");
    expect(h.suggest.current).toBeNull();
    expect(h.suggest.handleKey(makeKey("ArrowRight"), false)).toBe(false);

    // Next frame computes the real suggestion for "$ gX".
    h.flushFrame();
    expect(h.suggest.current).toEqual({ rest: " other", x: 4, y: 0 });
  });

  it("reconciles when server outputs without echoing the pending character", () => {
    const h = createHarness({ history: ["git status"] });
    cleanup = h.cleanup;

    h.type("g");
    h.echo("$ g");
    h.flushFrame();

    h.type("i");
    expect(h.suggest.current).toEqual({ rest: "t status", x: 4, y: 0 });

    // E.g. server rang BEL without echoing 'i': screen still says "$ g".
    h.echo("$ g");
    expect(h.suggest.current).toBeNull();
    h.flushFrame();
    expect(h.suggest.current).toEqual({ rest: "it status", x: 3, y: 0 });
  });

  it("shifts wide CJK characters by two cells and reconciles on width mismatch", () => {
    const h = createHarness({ history: ["echo 你好世界"] });
    cleanup = h.cleanup;

    h.type("echo ");
    h.echo("$ echo ");
    h.flushFrame();
    expect(h.suggest.current).toEqual({ rest: "你好世界", x: 7, y: 0 });

    h.type("你");
    expect(h.suggest.current).toEqual({ rest: "好世界", x: 9, y: 0 });

    // Real echo advances cursorX to 9: commits cleanly.
    h.echo("$ echo 你");
    h.flushFrame();
    expect(h.suggest.current).toEqual({ rest: "好世界", x: 9, y: 0 });
    expect(h.suggest.handleKey(makeKey("ArrowRight"), false)).toBe(true);
    expect(h.written).toEqual(["好世界"]);

    // If a terminal reports a different cursor column than predicted, reconcile on onWriteParsed.
    h.echo("$ echo ");
    h.flushFrame();
    h.type("你");
    expect(h.suggest.current).toEqual({ rest: "好世界", x: 9, y: 0 });
    h.echo("$ echo 你", { cursorX: 8 });
    expect(h.suggest.current).toBeNull();
    h.flushFrame();
    expect(h.suggest.current).toEqual({ rest: "好世界", x: 8, y: 0 });
  });

  it("clears ghost text at the right edge, on scrollback, on compositionstart, and when suggestions turn off", () => {
    const h = createHarness({ cols: 10, history: ["abcdefg"] });
    cleanup = h.cleanup;

    h.type("abcdef");
    h.echo("$ abcdef");
    h.flushFrame();
    expect(h.suggest.current).toEqual({ rest: "g", x: 8, y: 0 });

    // Another command reaching right edge (x = 9, cols = 10 -> nextX = 10 >= 10).
    addToHistory({ key: "tab:ghost-test", saved: false }, "abcdefxyz");
    h.echo("$ abcdefx");
    h.flushFrame();
    expect(h.suggest.current).toEqual({ rest: "yz", x: 9, y: 0 });
    h.type("y");
    expect(h.suggest.current).toBeNull();

    // Scrollback clears optimistic ghost.
    h.echo("$ abc");
    h.flushFrame();
    expect(h.suggest.current).toEqual({ rest: "defxyz", x: 5, y: 0 });
    h.type("d");
    expect(h.suggest.current).toEqual({ rest: "efxyz", x: 6, y: 0 });
    h.setScreen("$ abc", { baseY: 5, viewportY: 2 });
    h.suggest.schedule();
    h.flushFrame();
    expect(h.suggest.current).toBeNull();

    // IME compositionstart clears optimistic ghost immediately.
    h.echo("$ abc");
    h.flushFrame();
    h.type("d");
    expect(h.suggest.current).toEqual({ rest: "efxyz", x: 6, y: 0 });
    h.suggest.onComposition({ type: "compositionstart" } as CompositionEvent);
    expect(h.suggest.current).toBeNull();
    h.suggest.onComposition({ type: "compositionend" } as CompositionEvent);

    // Turning suggest_commands off clears optimistic ghost.
    h.echo("$ abc");
    h.flushFrame();
    h.type("d");
    expect(h.suggest.current).toEqual({ rest: "efxyz", x: 6, y: 0 });
    useTermSettings.setState((s) => ({ settings: { ...s.settings, suggest_commands: false } }));
    h.suggest.schedule();
    h.flushFrame();
    expect(h.suggest.current).toBeNull();
  });

  it("gives a width only where xterm's Unicode 6 table does, and the same one", () => {
    expect(xterm.unicode.activeVersion).toBe("6");
    // The table itself is not public; the measured cases below go through the public API.
    const unicode = (xterm as unknown as { _core: { unicodeService: { wcwidth(cp: number): number } } })._core
      .unicodeService;
    for (let cp = 0; cp <= 0xffff; cp++) {
      const ours = certainCellWidth(String.fromCharCode(cp));
      const theirs = unicode.wcwidth(cp);
      if (ours !== null) expect(ours, `U+${cp.toString(16)}`).toBe(theirs);
      else expect(theirs, `U+${cp.toString(16)}`).not.toBe(2);
    }
  });

  it.each(["\u4dc0", "\u4dff", "\ufe10", "\ufe19", "\ufe50", "\ufe6f"])(
    "shifts the ghost past %s by the cells xterm gives it",
    (ch) => {
      const h = createHarness({ history: [`echo ${ch}x`] });
      cleanup = h.cleanup;

      h.type("echo ");
      h.echo("$ echo ");
      h.flushFrame();
      expect(h.suggest.current).toEqual({ rest: `${ch}x`, x: 7, y: 0 });

      h.type(ch);
      expect(h.suggest.current).toEqual({ rest: "x", x: 7 + widthOf(ch), y: 0 });
      h.echo(`$ echo ${ch}`);
      h.flushFrame();
      expect(h.suggest.current).toEqual({ rest: "x", x: 7 + widthOf(ch), y: 0 });
    },
  );

  it.each([
    ["an emoji", "echo ", "\u{1F680}", " done"],
    ["a combining mark", "echo cafe", "\u0301", " ok"],
    ["U+303F", "echo ", "\u303f", " x"],
    ["U+302A", "echo \u4e16", "\u302a", " x"],
    ["U+3099", "echo \u4e16", "\u3099", " x"],
  ])("waits for the echo before moving the ghost past %s", (_, before, ch, after) => {
    const h = createHarness({ history: [before + ch + after] });
    cleanup = h.cleanup;
    const x = 2 + cellWidth(before);

    h.type(before);
    h.echo("$ " + before);
    h.flushFrame();
    expect(h.suggest.current).toEqual({ rest: ch + after, x, y: 0 });

    h.type(ch);
    expect(h.suggest.current).toBeNull();
    h.echo("$ " + before + ch);
    h.flushFrame();
    expect(h.suggest.current).toEqual({ rest: after, x: x + widthOf(ch), y: 0 });
  });

  it("skips scheduling and computing while the tab is inactive, and recomputes on activation", () => {
    let active = false;
    const owner = { key: "tab:inactive-test", saved: false };
    addToHistory(owner, "git status");
    let buffer: SuggestBuffer = {
      type: "normal",
      baseY: 0,
      viewportY: 0,
      cursorX: 2,
      cursorY: 0,
      getLine: (y) => (y === 0 ? makeLine("$ ", 40) : undefined),
    };
    const term = {
      cols: 40,
      rows: 24,
      modes: { applicationCursorKeysMode: false },
      buffer: {
        get active() {
          return buffer;
        },
      },
      focus: vi.fn(),
    } as unknown as Terminal;
    const rafQueue: FrameRequestCallback[] = [];
    const rafSpy = vi.spyOn(globalThis, "requestAnimationFrame").mockImplementation((cb) => {
      rafQueue.push(cb);
      return rafQueue.length;
    });
    const cafSpy = vi.spyOn(globalThis, "cancelAnimationFrame").mockImplementation(() => {});
    const suggest = new SessionSuggestions({
      tabId: "inactive-test",
      term,
      history: () => owner,
      isConnected: () => true,
      isOpened: () => true,
      isDisposed: () => false,
      isActive: () => active,
      isSsh: () => false,
      sessionId: () => "sid-inactive",
      write: () => {},
    });
    cleanup = () => {
      suggest.dispose();
      forgetHistory();
      rafSpy.mockRestore();
      cafSpy.mockRestore();
    };

    suggest.onInput("git");
    buffer = { ...buffer, cursorX: 5, getLine: (y) => (y === 0 ? makeLine("$ git", 40) : undefined) };
    suggest.onWriteParsed();
    expect(rafQueue).toHaveLength(0);
    expect(suggest.current).toBeNull();

    active = true;
    suggest.onActiveChange(true);
    expect(rafQueue).toHaveLength(1);
    rafQueue.shift()!(0);
    expect(suggest.current).toEqual({ rest: " status", x: 5, y: 0 });

    suggest.schedule();
    expect(rafQueue).toHaveLength(1);
    active = false;
    suggest.onActiveChange(false);
    expect(cafSpy).toHaveBeenCalled();
  });

  it("preserves an already-accepted completion when the tab becomes inactive before echo arrives", () => {
    let active = true;
    const written: string[] = [];
    const owner = { key: "tab:accept-inactive", saved: false };
    addToHistory(owner, "git status");
    let buffer: SuggestBuffer = {
      type: "normal",
      baseY: 0,
      viewportY: 0,
      cursorX: 2,
      cursorY: 0,
      getLine: (y) => (y === 0 ? makeLine("$ ", 40) : undefined),
    };
    const term = {
      cols: 40,
      rows: 24,
      modes: { applicationCursorKeysMode: false },
      buffer: {
        get active() {
          return buffer;
        },
      },
      focus: vi.fn(),
    } as unknown as Terminal;
    const rafQueue: FrameRequestCallback[] = [];
    const rafSpy = vi.spyOn(globalThis, "requestAnimationFrame").mockImplementation((cb) => {
      rafQueue.push(cb);
      return rafQueue.length;
    });
    const cafSpy = vi.spyOn(globalThis, "cancelAnimationFrame").mockImplementation(() => {});
    const suggest = new SessionSuggestions({
      tabId: "accept-inactive",
      term,
      history: () => owner,
      isConnected: () => true,
      isOpened: () => true,
      isDisposed: () => false,
      isActive: () => active,
      isSsh: () => false,
      sessionId: () => "sid-accept-inactive",
      write: (data) => written.push(data),
    });
    cleanup = () => {
      suggest.dispose();
      forgetHistory();
      rafSpy.mockRestore();
      cafSpy.mockRestore();
    };

    // Show initial suggestion " status" after "$ git".
    suggest.onInput("git");
    buffer = { ...buffer, cursorX: 5, getLine: (y) => (y === 0 ? makeLine("$ git", 40) : undefined) };
    suggest.onWriteParsed();
    rafQueue.shift()!(0);
    expect(suggest.current).toEqual({ rest: " status", x: 5, y: 0 });

    // Type space and press ArrowRight to accept before space echoes.
    suggest.onInput(" ");
    suggest.afterInputSent(" ");
    const keyEvent = new KeyboardEvent("keydown", { key: "ArrowRight" });
    expect(suggest.handleKey(keyEvent, true)).toBe(true);

    // Switch away to another tab before the space echoes.
    active = false;
    suggest.onActiveChange(false);

    // Echo arrives while inactive: accepted completion still fires.
    buffer = { ...buffer, cursorX: 6, getLine: (y) => (y === 0 ? makeLine("$ git ", 40) : undefined) };
    suggest.onWriteParsed();
    expect(written).toEqual(["status"]);
  });
});

describe("SessionSuggestions with snippets", () => {
  let cleanup: (() => void) | null = null;

  beforeEach(() => {
    forgetHistory();
    useTermSettings.setState((s) => ({ settings: { ...s.settings, suggest_commands: true } }));
    useVaultData.setState({
      snippets: [
        { id: "a", name: "Pull", command: "git pull --ff-only", tags: [] },
        { id: "b", name: "Disk", command: "df -h", tags: [] },
      ],
    });
  });

  afterEach(() => {
    cleanup?.();
    cleanup = null;
    useVaultData.setState({ snippets: [] });
  });

  const typed = (h: ReturnType<typeof createHarness>, text: string) => {
    h.type(text);
    h.echo(`$ ${text}`);
    h.flushFrame();
  };

  it("suggests a snippet only where the history has no match", () => {
    const h = createHarness({ history: ["git status"] });
    cleanup = h.cleanup;
    typed(h, "g");
    expect(h.suggest.current?.rest).toBe("it status");
    h.type("\x7f");
    h.echo("$ ");
    typed(h, "d");
    expect(h.suggest.current?.rest).toBe("f -h");
  });

  it("puts a command of one line in place of the typed text as keys", () => {
    const h = createHarness();
    cleanup = h.cleanup;
    typed(h, "ab");
    h.suggest.acceptListed("df -h");
    expect(h.written).toEqual(["\x7f\x7fdf -h"]);
    expect(h.pasted).toEqual([]);
  });

  it("pastes a command of several lines after clearing the typed text, so the shell runs none of them", () => {
    const h = createHarness();
    cleanup = h.cleanup;
    typed(h, "ab");
    h.suggest.acceptListed("cd /srv\ngit pull");
    expect(h.written).toEqual(["\x7f\x7f"]);
    expect(h.pasted).toEqual(["cd /srv\ngit pull"]);
  });
});
