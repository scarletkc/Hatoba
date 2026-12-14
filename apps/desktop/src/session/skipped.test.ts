import { Terminal } from "@xterm/xterm";
import { describe, expect, it } from "vitest";
import { skippedNotice } from "./skipped";

const NOTICE = "── Skipped 4.2 MB of output ──";
const SKIPPED = 4_404_019;

/** Bytes as written, one per character, for escape sequences and cut characters. */
function raw(s: string): Uint8Array {
  return Uint8Array.from(s, (c) => c.charCodeAt(0));
}

function utf8(s: string): Uint8Array {
  return new TextEncoder().encode(s);
}

/** Writes frames as a tab does: output and the notice as bytes, through xterm's UTF-8 decoder. */
async function render(...frames: Uint8Array[]): Promise<{ term: Terminal; titles: string[] }> {
  const term = new Terminal({ cols: 60, rows: 10, allowProposedApi: true });
  const titles: string[] = [];
  term.onTitleChange((title) => titles.push(title));
  for (const frame of frames) await new Promise<void>((resolve) => term.write(frame, resolve));
  return { term, titles };
}

function rows(term: Terminal): string[] {
  const out: string[] = [];
  for (let y = 0; y <= term.buffer.active.cursorY; y++) {
    out.push(term.buffer.active.getLine(y)?.translateToString(true) ?? "");
  }
  return out;
}

function hasDefaultAttributes(term: Terminal, y: number, length: number): boolean {
  const line = term.buffer.active.getLine(y)!;
  for (let x = 0; x < length; x++) if (!line.getCell(x)!.isAttributeDefault()) return false;
  return true;
}

describe("the notice of skipped output in xterm", () => {
  // The output before the drop ends inside a sequence or a character, styled.
  it.each([
    ["a CSI sequence", raw("\x1b[1;31mbefore\x1b[?10")],
    ["an OSC title", raw("\x1b[1;31mbefore\x1b]0;my ti")],
    ["a UTF-8 character", raw("\x1b[1;31mbefore\xe6\x97")],
  ])("leaves the parser in its ground state after %s", async (_, before) => {
    const { term, titles } = await render(before, skippedNotice(SKIPPED), utf8("line\r\n"));
    expect(rows(term)).toEqual(["before", NOTICE, "line", ""]);
    expect(hasDefaultAttributes(term, 2, 4)).toBe(true);
    expect(term.buffer.active.type).toBe("normal");
    expect(titles).toEqual([]);
    term.dispose();
  });

  // The streams of `output_resumes_after_a_cut_escape_sequence` and `..._character` in
  // crates/hatoba-ssh/src/shell.rs, with what Rust resumes them with after dropping `cut` bytes.
  it.each([
    ["a CSI sequence", raw("\x1b[?1049hline\r\n"), 5, utf8("line\r\n"), "line"],
    ["an OSC title", raw("\x1b]0;my title\x07line\r\n"), 6, utf8("line\r\n"), "line"],
    ["a UTF-8 character", utf8("日本\r\n"), 1, utf8("本\r\n"), "本"],
  ])("resumes on text after %s cut at its start", async (_, stream, cut, resumed, text) => {
    // Unchanged, the rest of the stream would print, or decode to U+FFFD for the assistant.
    const rest = stream.subarray(cut);
    const garbage = (await render(utf8("before"), skippedNotice(SKIPPED), rest)).term;
    const printed = rows(garbage)[2];
    expect(printed !== text || new TextDecoder().decode(rest).startsWith("\uFFFD")).toBe(true);
    garbage.dispose();

    const { term } = await render(utf8("before"), skippedNotice(SKIPPED), resumed);
    expect(rows(term)).toEqual(["before", NOTICE, text, ""]);
    expect(hasDefaultAttributes(term, 2, text.length)).toBe(true);
    expect(new TextDecoder().decode(resumed)).not.toContain("\uFFFD");
    term.dispose();
  });
});
