import { describe, expect, it, vi } from "vitest";
import { writeClipboard } from "./clipboard";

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
