import { Terminal } from "@xterm/xterm";
import { describe, expect, it, vi } from "vitest";

vi.hoisted(() => {
  Object.defineProperty(window, "matchMedia", {
    value: () => ({ matches: false, addEventListener() {} }),
    configurable: true,
  });
});

import { terminalText } from "./exportText";

async function terminal(output: string) {
  const term = new Terminal({ cols: 10, rows: 3, scrollback: 100, allowProposedApi: true });
  await new Promise<void>((done) => term.write(output, done));
  return term;
}

describe("terminalText", () => {
  it("has the scrollback and the screen without colors, with wrapped lines joined", async () => {
    const term = await terminal("one\r\n\x1b[31mtwo\x1b[0m\r\n\r\nabcdefghijklmno\r\nfive\r\n$ ");
    expect(term.buffer.normal.baseY).toBeGreaterThan(0);
    expect(terminalText(term)).toBe("one\ntwo\n\nabcdefghijklmno\nfive\n$\n");
  });

  it("adds no space where a wide character wraps, and keeps one that was written there", async () => {
    expect(terminalText(await terminal("123456789界"))).toBe("123456789界\n");
    expect(terminalText(await terminal("123456789 界"))).toBe("123456789 界\n");
  });

  it("puts a full-screen program's screen after the scrollback it covers", async () => {
    const term = await terminal("one\r\ntwo\r\nthree\r\n$ vim\x1b[?1049h\x1b[Hnotes");
    expect(terminalText(term)).toBe("one\ntwo\nthree\n$ vim\nnotes\n");
  });

  it("is empty for an empty terminal", async () => {
    expect(terminalText(await terminal(""))).toBe("");
  });
});
