import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { setLocale } from "@/i18n";
import type { AvailableUpdate, UpdateCheck } from "@/ipc/types";
import { useApp } from "./store";
import { useUpdate } from "./update";
import { UpdateButton } from "./UpdateButton";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const found = (version: string): UpdateCheck => ({
  current_version: "0.1.0",
  update: { version } as AvailableUpdate,
});
const set = (state: Partial<ReturnType<typeof useUpdate.getState>>) => act(() => useUpdate.setState(state));

let container: HTMLElement;
let unmount: () => void;
const button = () => container.querySelector("button");

beforeEach(() => {
  setLocale("en");
  useUpdate.setState({ result: null, checking: false, install: null, waiting: null });
  container = document.createElement("div");
  const root = createRoot(container);
  unmount = () => act(() => root.unmount());
  act(() => root.render(<UpdateButton />));
});

afterEach(() => unmount());

describe("title row Update button", () => {
  it("shows only while a newer release is out", () => {
    expect(button()).toBeNull();
    set({ result: found("0.2.0") });
    expect(button()?.getAttribute("aria-label")).toBe("Update to v0.2.0");
    set({ result: { current_version: "0.2.0", update: null } });
    expect(button()).toBeNull();
  });

  it("waits for the download in the background, also when that fails", () => {
    set({ result: found("0.2.0"), install: { kind: "starting" } });
    expect(button()).toBeNull();
    set({ install: { kind: "downloading", downloaded: 1, total: 2 } });
    expect(button()).toBeNull();
    set({ install: null });
    expect(button()).not.toBeNull();
  });

  it("says that a click restarts Hatoba once the release is downloaded", () => {
    set({ result: found("0.2.0"), waiting: "0.2.0" });
    expect(button()?.getAttribute("aria-label")).toBe("Restart and Update to v0.2.0");
  });

  it("stays while the release is checked for again", () => {
    set({ result: found("0.2.0") });
    set({ checking: true });
    expect(button()).not.toBeNull();
    set({ checking: false, install: { kind: "starting" } });
    expect(button()).not.toBeNull();
  });

  it("starts nothing while a download starts", () => {
    const { info, phase } = useApp.getState();
    // The click would open About at once.
    useApp.setState({ phase: "unlocked", settingsOpen: false, info: { ...info, package_manager: "scoop" } });
    set({ result: found("0.2.0") });
    set({ install: { kind: "starting" } });
    expect(button()?.getAttribute("aria-disabled")).toBe("true");
    act(() => button()!.click());
    expect(useApp.getState().settingsOpen).toBe(false);
    useApp.setState({ phase, info });
  });

  it("goes while the release downloads again", () => {
    set({ result: found("0.2.0") });
    set({ install: { kind: "downloading", downloaded: 1, total: 2 } });
    expect(button()).toBeNull();
    set({ install: null, waiting: "0.2.0" });
    expect(button()?.getAttribute("aria-label")).toBe("Restart and Update to v0.2.0");
  });

  it("waits again for the download of an even newer release", () => {
    set({ result: found("0.2.0") });
    set({ result: found("0.3.0"), install: { kind: "starting" } });
    expect(button()).toBeNull();
    set({ install: null });
    expect(button()?.getAttribute("aria-label")).toBe("Update to v0.3.0");
  });

  it("opens About for a copy that a package manager updates", () => {
    const { info, phase } = useApp.getState();
    useApp.setState({ phase: "unlocked", settingsOpen: false, info: { ...info, package_manager: "scoop" } });
    set({ result: found("0.2.0") });
    act(() => button()!.click());
    expect(useApp.getState().settingsOpen).toBe(true);
    useApp.setState({ phase, settingsOpen: false, info });
  });
});
