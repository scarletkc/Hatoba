import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { appError } from "@/ipc/api";

// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const { setLocale } = await import("@/i18n");
const { useUpdate } = await import("./update");
const { UpdateDialog } = await import("./UpdateDialog");

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const set = (state: Partial<ReturnType<typeof useUpdate.getState>>) => act(() => useUpdate.setState(state));
const asked = { version: "0.2.0", error: null };
const dialog = () => document.querySelector('[role="alertdialog"]');
const button = (name: string) => [...document.querySelectorAll("button")].find((b) => b.textContent === name);
const bar = () => {
  const track = document.querySelector('[role="progressbar"]');
  return {
    now: track?.getAttribute("aria-valuenow"),
    at: (track?.firstElementChild as HTMLElement | null)?.style.transform,
  };
};

let unmount: () => void;
beforeEach(() => {
  setLocale("en");
  useUpdate.setState({ asked: null, install: null });
  const root = createRoot(document.createElement("div"));
  unmount = () => act(() => root.unmount());
  act(() => root.render(<UpdateDialog />));
});
afterEach(() => unmount());

describe("UpdateDialog", () => {
  it("stays away from a download nobody asked for", () => {
    set({ install: { kind: "downloading", downloaded: 1, total: 2 } });
    expect(dialog()).toBeNull();
  });

  it("follows an install to the point where Hatoba closes", () => {
    set({ asked });
    expect(dialog()?.textContent).toContain("Updating to v0.2.0");
    expect(dialog()?.textContent).toContain("Preparing…");
    expect(bar()).toEqual({ now: null, at: "" });

    set({ install: { kind: "downloading", downloaded: 40, total: 100 } });
    expect(bar()).toEqual({ now: "40", at: "translateX(-60%)" });
    expect(button("Cancel")?.disabled).toBe(false);

    set({ asked: { ...asked, handedOver: true }, install: { kind: "installing" } });
    expect(dialog()?.textContent).toContain("Installing…");
    expect(bar()).toEqual({ now: "100", at: "translateX(0%)" });
    expect(button("Cancel")?.disabled).toBe(true);
  });

  it("closes on Cancel", () => {
    set({ asked });
    act(() => button("Cancel")!.click());
    expect(useUpdate.getState().asked).toBeNull();
  });

  it("says why an install failed, with another try", () => {
    const installUpdate = vi.fn(async () => {});
    set({ asked: { version: "0.2.0", error: appError("sync_offline", "") }, installUpdate });
    expect(dialog()?.textContent).toContain("Couldn’t update to v0.2.0");
    expect(dialog()?.textContent).toContain("Can’t reach GitHub.");
    act(() => button("Retry")!.click());
    expect(installUpdate).toHaveBeenCalledWith("0.2.0");
    act(() => button("Close")!.click());
    expect(useUpdate.getState().asked).toBeNull();
  });
});
