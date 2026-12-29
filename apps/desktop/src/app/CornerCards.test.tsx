import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { HostView, LocalPrefs, UpgradeNotice } from "@/ipc/types";

const backend = vi.hoisted(() => ({
  asked: 0,
  answer: null as (() => Promise<UpgradeNotice | null>) | null,
  failed: null as (() => Promise<string | null>) | null,
  retries: [] as string[],
  opened: [] as string[],
  saved: [] as LocalPrefs[],
}));

vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: {
    update_take_upgrade: () => {
      backend.asked++;
      return backend.answer!();
    },
    update_take_failed: () => backend.failed!(),
    star_prompt_get: async () => ({ first_seen_at: Date.now() - 2 * 24 * 60 * 60 * 1000, done: false }),
    star_prompt_done: async () => {},
    prefs_save: async (prefs: LocalPrefs) => void backend.saved.push(prefs),
    telemetry_preview: async () => '{"version": "0.10.0"}',
  },
}));

vi.mock("@/lib/external", () => ({
  openExternal: async (url: string) => void backend.opened.push(url),
}));

vi.mock("./update", () => ({ offerInstall: async (version: string) => void backend.retries.push(version) }));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const notice: UpgradeNotice = {
  version: "0.10.0",
  release_url: "https://github.com/scarletkc/Hatoba/releases/tag/v0.10.0",
};

let unmount: (() => void) | null = null;

/** The home page with the star prompt due. */
async function show({ told = true } = {}) {
  const { CornerCards } = await import("./CornerCards");
  const { useVaultData } = await import("./data");
  const { useApp } = await import("./store");
  if (told) useApp.setState((st) => ({ prefs: { ...st.prefs, usage_notice_seen: true } }));
  useVaultData.setState({ hosts: [{ id: "h1", last_connected_at: 1 } as HostView] });
  const container = document.createElement("div");
  const root = createRoot(container);
  unmount = () => act(() => root.unmount());
  await act(async () => root.render(<CornerCards />));
  return container;
}

const title = (container: HTMLElement) => container.querySelector("section")?.getAttribute("aria-label") ?? null;
const press = (container: HTMLElement, name: string) =>
  act(async () => {
    const buttons = [...container.querySelectorAll("button")];
    buttons.find((b) => (b.textContent || b.getAttribute("aria-label")) === name)!.click();
  });

beforeEach(async () => {
  // The answer is kept for the launch, so each test is a new one.
  vi.resetModules();
  (await import("@/i18n")).setLocale("en");
  backend.asked = 0;
  backend.failed = async () => null;
  backend.retries = [];
  backend.opened = [];
  backend.saved = [];
});

afterEach(() => {
  unmount?.();
  unmount = null;
});

describe("CornerCards", () => {
  it("links the notes of the release that now runs, then lets the star prompt show", async () => {
    backend.answer = async () => notice;
    const page = await show();
    expect(title(page)).toBe("Hatoba updated to v0.10.0");
    await press(page, "What’s New");
    expect(backend.opened).toEqual([notice.release_url]);
    expect(title(page)).toBe("Enjoying Hatoba?");
  });

  it("keeps the upgrade until it is closed, and asks the backend once", async () => {
    backend.answer = async () => notice;
    await show();
    unmount?.();
    const page = await show();
    expect(title(page)).toBe("Hatoba updated to v0.10.0");
    await press(page, "Close");
    expect(backend.opened).toEqual([]);
    unmount?.();
    expect(title(await show())).toBe("Enjoying Hatoba?");
    expect(backend.asked).toBe(1);
  });

  it("shows no star prompt that would give way to the upgrade", async () => {
    let answer: (notice: UpgradeNotice | null) => void = () => {};
    backend.answer = () => new Promise((resolve) => (answer = resolve));
    const page = await show();
    expect(title(page)).toBeNull();
    await act(async () => answer(null));
    expect(title(page)).toBe("Enjoying Hatoba?");
  });

  it("announces the upgrade in a status that was there before", async () => {
    let answer: (notice: UpgradeNotice | null) => void = () => {};
    backend.answer = () => new Promise((resolve) => (answer = resolve));
    const page = await show();
    const status = page.querySelector("[role=status]")!;
    expect(status.textContent).toBe("");
    await act(async () => answer(notice));
    expect(page.querySelector("[role=status]")).toBe(status);
    expect(status.textContent).toBe("Hatoba updated to v0.10.0");
  });

  it("offers the install that failed on quit, before what the last upgrade brought", async () => {
    backend.answer = async () => notice;
    backend.failed = async () => "0.11.0";
    const page = await show();
    expect(title(page)).toBe("Couldn’t update to v0.11.0");
    expect(page.querySelector("[role=status]")!.textContent).toBe("Couldn’t update to v0.11.0");
    expect(page.querySelectorAll("section")).toHaveLength(1);
    await press(page, "Restart and Update");
    expect(backend.retries).toEqual(["0.11.0"]);
    expect(title(page)).toBe("Hatoba updated to v0.10.0");
  });

  it("closes the failure without installing", async () => {
    backend.answer = async () => null;
    backend.failed = async () => "0.11.0";
    const page = await show();
    await press(page, "Close");
    expect(backend.retries).toEqual([]);
    expect(title(page)).toBe("Enjoying Hatoba?");
  });

  it("shows the failure when the other answer fails", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    backend.answer = () => Promise.reject(new Error("disk"));
    backend.failed = async () => "0.11.0";
    expect(title(await show())).toBe("Couldn’t update to v0.11.0");
    warn.mockRestore();
  });

  it("tells of the usage statistics before the upgrade, and keeps them on when closed", async () => {
    for (const button of ["Got It", "Close"]) {
      vi.resetModules();
      (await import("@/i18n")).setLocale("en");
      backend.answer = async () => notice;
      backend.saved = [];
      const page = await show({ told: false });
      expect(title(page)).toBe("Help Improve Hatoba");
      expect(page.querySelectorAll("section")).toHaveLength(1);
      await press(page, button);
      expect(backend.saved).toEqual([expect.objectContaining({ usage_statistics: true, usage_notice_seen: true })]);
      expect(title(page)).toBe("Hatoba updated to v0.10.0");
      unmount?.();
    }
  });

  it("turns the usage statistics off from the notice", async () => {
    backend.answer = async () => null;
    const page = await show({ told: false });
    await press(page, "Turn Off");
    expect(backend.saved).toEqual([expect.objectContaining({ usage_statistics: false, usage_notice_seen: true })]);
    expect(title(page)).toBe("Enjoying Hatoba?");
  });

  it("shows what would be sent without answering the notice", async () => {
    backend.answer = async () => null;
    const page = await show({ told: false });
    await press(page, "View What’s Sent");
    expect(document.querySelector("pre")!.textContent).toBe('{"version": "0.10.0"}');
    await press(document.body, "Client Source");
    await press(document.body, "Server Source");
    await press(document.body, "Privacy Policy");
    expect(backend.opened).toEqual([
      "https://github.com/scarletkc/Hatoba/blob/main/apps/desktop/src-tauri/src/telemetry.rs",
      "https://github.com/scarletkc/Hatoba/tree/main/workers/telemetry",
      "https://github.com/scarletkc/Hatoba/blob/main/PRIVACY.md",
    ]);
    expect(backend.saved).toEqual([]);
  });

  it("shows the star prompt when the backend fails", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    backend.answer = () => Promise.reject(new Error("disk"));
    expect(title(await show())).toBe("Enjoying Hatoba?");
    expect(warn).toHaveBeenCalledOnce();
    warn.mockRestore();
  });
});
