import { afterEach, describe, expect, it, vi } from "vitest";
import type { MenuRow } from "@hatoba/ui";

const clipboard = vi.hoisted(() => ({ written: [] as string[], text: "pasted" }));
const terminal = vi.hoisted(() => ({
  status: "connected",
  selection: true,
  copied: 0,
  pasted: 0,
  element: null as HTMLElement | null,
}));

vi.mock("@/lib/clipboard", () => ({
  writeClipboard: async (text: string) => void clipboard.written.push(text),
  readClipboard: async () => clipboard.text,
}));
vi.mock("./tabs", () => ({
  useTabs: { getState: () => ({ active: "t1", tabs: [{ id: "t1", status: terminal.status }] }) },
}));
vi.mock("@/session/session", () => ({
  getSession: (id: string) =>
    id === "t1"
      ? {
          term: {
            get element() {
              return terminal.element;
            },
            hasSelection: () => terminal.selection,
            selectAll: () => {},
          },
          copySelection: async () => void terminal.copied++,
          pasteFromClipboard: async () => void terminal.pasted++,
          focus: () => {},
        }
      : undefined,
}));

import { appEditEntries } from "./appMenuEdit";

// jsdom has no editing commands. The page has something to undo and nothing to redo.
const pageHistory = { undo: true, redo: false };
document.queryCommandEnabled = (command: string) => pageHistory[command as keyof typeof pageHistory];

const t = (key: string) => key;
const rows = (target: Element | null) => appEditEntries(target, t, "windows");
const states = (entries: MenuRow[]) =>
  entries.flatMap((e) =>
    "onSelect" in e ? [`${e.label}${e.shortcut ? ` ${e.shortcut}` : ""}${e.disabled ? " (off)" : ""}`] : [],
  );
const run = (entries: MenuRow[], label: string) => {
  const item = entries.find((e) => "onSelect" in e && e.label === label);
  if (!item || !("onSelect" in item)) throw new Error(label);
  item.onSelect();
};

afterEach(() => {
  document.body.innerHTML = "";
  clipboard.written = [];
  terminal.copied = terminal.pasted = 0;
  terminal.status = "connected";
  terminal.element = null;
  window.getSelection()?.removeAllRanges();
});

describe("appEditEntries", () => {
  it("edits the field that had the focus, with Windows' keys", async () => {
    document.body.innerHTML = `<input value="hello world" />`;
    const field = document.querySelector("input")!;
    field.setSelectionRange(0, 5);
    const entries = rows(field);
    expect(states(entries)).toEqual([
      "appMenu.undo Ctrl+Z",
      "appMenu.redo Ctrl+Y (off)",
      "edit.cut Ctrl+X",
      "edit.copy Ctrl+C",
      "edit.paste Ctrl+V",
      "edit.selectAll Ctrl+A",
    ]);
    run(entries, "edit.copy");
    await Promise.resolve();
    expect(clipboard.written).toEqual(["hello"]);

    const exec = vi.fn(() => true);
    document.execCommand = exec;
    field.blur();
    run(entries, "appMenu.undo");
    expect(document.activeElement).toBe(field);
    expect(exec).toHaveBeenCalledWith("undo");

    pageHistory.undo = false;
    expect(states(rows(field))[0]).toBe("appMenu.undo Ctrl+Z (off)");
    pageHistory.undo = true;
  });

  it("gives Linux its redo key, and leaves a read-only field to copying", () => {
    document.body.innerHTML = `<textarea readonly>text</textarea>`;
    const field = document.querySelector("textarea")!;
    field.setSelectionRange(0, 4);
    expect(states(appEditEntries(field, t, "linux"))).toEqual([
      "appMenu.undo Ctrl+Z (off)",
      "appMenu.redo Ctrl+Shift+Z (off)",
      "edit.cut Ctrl+X (off)",
      "edit.copy Ctrl+C",
      "edit.paste Ctrl+V (off)",
      "edit.selectAll Ctrl+A",
    ]);
  });

  it("copies and pastes in the terminal with its own keys, and pastes only while connected", () => {
    document.body.innerHTML = `<div class="xterm"><textarea class="xterm-helper-textarea"></textarea></div>`;
    terminal.element = document.querySelector<HTMLElement>(".xterm");
    const helper = document.querySelector("textarea")!;
    const entries = rows(helper);
    expect(states(entries)).toEqual([
      "appMenu.undo (off)",
      "appMenu.redo (off)",
      "edit.cut (off)",
      "edit.copy Ctrl+Shift+C",
      "edit.paste Ctrl+Shift+V",
      "edit.selectAll",
    ]);
    run(entries, "edit.copy");
    run(entries, "edit.paste");
    expect([terminal.copied, terminal.pasted]).toEqual([1, 1]);

    terminal.status = "connecting";
    terminal.selection = false;
    expect(states(rows(helper))).toContain("edit.copy Ctrl+Shift+C (off)");
    expect(states(rows(helper))).toContain("edit.paste Ctrl+Shift+V (off)");
    terminal.selection = true;
  });

  it("copies text selected on the page, and keeps the rest in the menu, off", async () => {
    document.body.innerHTML = `<p>Some output</p><button>Other</button>`;
    expect(states(rows(document.querySelector("button")))).toEqual([
      "appMenu.undo Ctrl+Z (off)",
      "appMenu.redo Ctrl+Y (off)",
      "edit.cut Ctrl+X (off)",
      "edit.copy Ctrl+C (off)",
      "edit.paste Ctrl+V (off)",
      "edit.selectAll Ctrl+A (off)",
    ]);
    window.getSelection()!.selectAllChildren(document.querySelector("p")!);
    const entries = rows(document.querySelector("button"));
    expect(states(entries)).toContain("edit.copy Ctrl+C");
    run(entries, "edit.copy");
    await Promise.resolve();
    expect(clipboard.written).toEqual(["Some output"]);
  });
});
