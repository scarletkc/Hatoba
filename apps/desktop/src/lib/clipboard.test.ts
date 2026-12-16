import { beforeEach, describe, expect, it, vi } from "vitest";
import capabilities from "../../src-tauri/capabilities/default.json";
import { openExternal, writeClipboard } from "./clipboard";

const native = vi.hoisted(() => ({ enabled: false, openUrl: vi.fn() }));
vi.mock("@/ipc/api", () => ({ isTauri: () => native.enabled }));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: native.openUrl }));

beforeEach(() => {
  native.enabled = false;
  vi.clearAllMocks();
});

describe("terminal links", () => {
  it("allows only HTTP and HTTPS in the native opener scope", () => {
    const permission = capabilities.permissions.find(
      (p) => typeof p !== "string" && p.identifier === "opener:allow-open-url",
    );
    expect(typeof permission !== "string" && permission?.allow.map((entry) => entry.url).sort()).toEqual([
      "http://*",
      "https://*",
    ]);
  });

  it.each(["http://localhost:3000", "http://192.168.1.10", "https://example.com"])(
    "opens %s with the native opener",
    async (uri) => {
      native.enabled = true;
      await openExternal(uri);
      expect(native.openUrl).toHaveBeenCalledWith(uri);
    },
  );

  it.each(["file:///tmp/test", "javascript:alert(1)", "ssh://example.com", "ftp://example.com"])(
    "does not open %s",
    async (uri) => {
      native.enabled = true;
      await openExternal(uri);
      expect(native.openUrl).not.toHaveBeenCalled();
    },
  );

  it("opens browser links without access to the originating window", async () => {
    const open = vi.spyOn(window, "open").mockReturnValue(null);
    await openExternal("http://localhost:3000");
    expect(open).toHaveBeenCalledWith("http://localhost:3000", "_blank", "noopener,noreferrer");
    open.mockRestore();
  });
});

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
