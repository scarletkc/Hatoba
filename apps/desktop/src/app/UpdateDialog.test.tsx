import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { appError } from "@/ipc/api";
import type { HostConnectionView } from "@/ipc/types";

const ssh = vi.hoisted(() => ({ connections: [] as HostConnectionView[] }));
vi.mock("@/session/connections", async (importActual) => ({
  ...(await importActual<typeof import("@/session/connections")>()),
  getConnections: () => ssh.connections,
}));

// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const { setLocale } = await import("@/i18n");
const { useUpdate } = await import("./update");
const { UpdateDialog, confirmInstall } = await import("./UpdateDialog");
const { useTabs } = await import("./tabs");
const { ConfirmHost } = await import("@hatoba/ui");
const { blankSlot, useAi } = await import("@/features/ai/store");
const { newSideQuestion } = await import("@/features/ai/side");
const { newTurn } = await import("@/features/ai/turn");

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
  useTabs.setState({ tabs: [] });
  useAi.setState({ slots: {} });
  ssh.connections = [];
  const root = createRoot(document.createElement("div"));
  unmount = () => act(() => root.unmount());
  act(() =>
    root.render(
      <>
        <UpdateDialog />
        <ConfirmHost />
      </>,
    ),
  );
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

  it("says why an install failed, with another try", async () => {
    const installUpdate = vi.fn(async () => {});
    set({ asked: { version: "0.2.0", error: appError("sync_offline", "") }, installUpdate });
    expect(dialog()?.textContent).toContain("Couldn’t update to v0.2.0");
    expect(dialog()?.textContent).toContain("Can’t reach GitHub.");
    await act(async () => button("Retry")!.click());
    expect(installUpdate).toHaveBeenCalledWith("0.2.0");
    act(() => button("Close")!.click());
    expect(useUpdate.getState().asked).toBeNull();
  });

  it("starts on Close when the signature was refused, which another try rarely changes", () => {
    set({ asked });
    set({ asked: { version: "0.2.0", error: appError("update_signature", "") } });
    expect(document.activeElement).toBe(button("Close"));
    expect(button("Retry")).toBeDefined();
  });

  it("asks before another try that would end a session", async () => {
    const installUpdate = vi.fn(async () => {});
    set({ asked: { version: "0.2.0", error: appError("sync_offline", "") }, installUpdate });
    const tab = { id: "t1", status: "connected" } as ReturnType<typeof useTabs.getState>["tabs"][number];
    act(() => useTabs.setState({ tabs: [tab] }));
    await act(async () => button("Retry")!.click());
    expect(installUpdate).not.toHaveBeenCalled();
    await act(async () => button("Restart and Update")!.click());
    expect(installUpdate).toHaveBeenCalledWith("0.2.0");
  });

  it("asks before an install that would stop port forwards, without any session", async () => {
    const connection = (forwards: number) =>
      ({ host_id: `h${forwards}`, forwards: Array.from({ length: forwards }, () => ({})) }) as HostConnectionView;
    ssh.connections = [connection(0)];
    expect(await confirmInstall("0.2.0")).toBe(true);

    for (const [connections, text] of [
      [[connection(1)], "Your running port forward will stop."],
      [[connection(1), connection(2)], "Your 3 running port forwards will stop."],
    ] as const) {
      ssh.connections = [...connections];
      let answer: Promise<boolean>;
      act(() => void (answer = confirmInstall("0.2.0")));
      expect(dialog()?.textContent).toContain(text);
      act(() => button("Cancel")!.click());
      expect(await answer!).toBe(false);
    }
  });

  it("asks before an install that would cut off the assistant, without any session", async () => {
    useAi.setState({ slots: { home: blankSlot() } });
    expect(await confirmInstall("0.2.0")).toBe(true);

    const side = newSideQuestion(1, "c1", "why?", "why?");
    for (const working of [{ turn: newTurn() }, { compacting: true }, { side }]) {
      useAi.setState({ slots: { home: { ...blankSlot(), ...working } } });
      let answer: Promise<boolean>;
      act(() => void (answer = confirmInstall("0.2.0")));
      expect(dialog()?.textContent).toContain("The AI assistant hasn’t finished and will stop.");
      act(() => button("Cancel")!.click());
      expect(await answer!).toBe(false);
    }

    useAi.setState({ slots: { home: { ...blankSlot(), side: { ...side, phase: "done" } } } });
    expect(await confirmInstall("0.2.0")).toBe(true);
  });

  it("starts on its progress, so that pressing Enter twice does not cancel the update", () => {
    const onProgress = () => document.activeElement?.getAttribute("role") === "progressbar";
    set({ asked });
    expect(onProgress()).toBe(true);
    // Another try turns the dialog of the failed one into this one.
    set({ asked: { version: "0.2.0", error: appError("sync_offline", "") } });
    expect(document.activeElement).toBe(button("Retry"));
    set({ asked });
    expect(onProgress()).toBe(true);
    act(() => button("Cancel")!.focus());
    set({ install: { kind: "downloading", downloaded: 1, total: 2 } });
    expect(document.activeElement).toBe(button("Cancel"));
  });
});
