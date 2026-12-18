import { afterEach, describe, expect, it, vi } from "vitest";
import { readClipboard, writeClipboard } from "./clipboard";

const native = vi.hoisted(() => ({ enabled: false, readText: vi.fn<() => Promise<string>>() }));
vi.mock("@/ipc/api", () => ({ isTauri: () => native.enabled }));
vi.mock("@tauri-apps/plugin-clipboard-manager", () => ({ readText: native.readText }));

describe("copying in a browser", () => {
  const refuse = () =>
    vi.stubGlobal("navigator", { clipboard: { writeText: () => Promise.reject(new Error("denied")) } });

  it("falls back to a selected textarea and gives the focus back unnoticed", async () => {
    refuse();
    const field = document.body.appendChild(document.createElement("input"));
    field.focus();
    const blur = vi.fn();
    field.addEventListener("blur", blur);
    let copied = "";
    document.execCommand = vi.fn(() => {
      const ta = document.querySelector("textarea")!;
      // A browser's select() focuses the textarea; jsdom's doesn't.
      ta.focus();
      copied = ta.value;
      return true;
    });

    await writeClipboard("ssh-ed25519 AAAA");

    expect(copied).toBe("ssh-ed25519 AAAA");
    expect(document.querySelector("textarea")).toBeNull();
    expect(document.activeElement).toBe(field);
    expect(blur).not.toHaveBeenCalled();
    field.remove();
    vi.unstubAllGlobals();
  });

  it("fails when the fallback can't copy either", async () => {
    refuse();
    document.execCommand = vi.fn(() => false);
    await expect(writeClipboard("text")).rejects.toThrow();
    vi.unstubAllGlobals();
  });
});

describe("pasting in the app", () => {
  afterEach(() => {
    native.enabled = false;
  });

  it("reads a clipboard without text as empty", async () => {
    native.enabled = true;
    // What arboard says of an empty clipboard, and of one that holds only an image or files.
    native.readText.mockRejectedValue(
      "The clipboard contents were not available in the requested format or the clipboard is empty.",
    );
    await expect(readClipboard()).resolves.toBe("");
  });

  it("fails when another program holds the clipboard", async () => {
    native.enabled = true;
    const held = "The native clipboard is not accessible due to being held by another party.";
    native.readText.mockRejectedValue(held);
    await expect(readClipboard()).rejects.toBe(held);
  });
});
