import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { PackageManager } from "@/ipc/types";

// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const { DEFAULT_PREFS } = await import("@/app/defaultPrefs");
const { useApp } = await import("@/app/store");
const { useUpdate } = await import("@/app/update");
const { t } = await import("@/i18n");
const { AboutPane } = await import("./AboutPane");

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let unmount: (() => void) | null = null;
afterEach(() => {
  act(() => unmount?.());
  unmount = null;
  useUpdate.setState({ install: null, waiting: null });
  useApp.setState({ prefs: DEFAULT_PREFS });
});

function open(manager: PackageManager | null, installs_on_quit = manager === null) {
  useApp.setState((st) => ({ info: { ...st.info, package_manager: manager, installs_on_quit } }));
  useUpdate.setState({
    result: {
      current_version: "0.1.0",
      update: {
        version: "0.2.0",
        notes: null,
        published_at: null,
        release_url: "https://github.com/scarletkc/Hatoba/releases/tag/v0.2.0",
      },
    },
  });
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  act(() => root.render(<AboutPane />));
  unmount = () => {
    root.unmount();
    host.remove();
  };
  return host;
}

const buttons = (host: HTMLElement) => [...host.querySelectorAll("button")].map((b) => b.textContent);
const autoSwitch = (host: HTMLElement) => host.querySelector(`[aria-label="${t("settings.about.auto")}"]`);
const installSwitch = (host: HTMLElement) =>
  host.querySelector<HTMLButtonElement>(`[aria-label="${t("settings.about.autoInstall")}"]`);

describe("AboutPane", () => {
  it("installs a newer release itself", () => {
    const host = open(null);
    expect(host.textContent).toContain(t("settings.about.available", { version: "0.2.0" }));
    expect(buttons(host)).toContain(t("settings.about.install"));
    expect(autoSwitch(host)).not.toBeNull();
  });

  it("says that a downloaded release installs on quit, while it does", () => {
    const host = open(null);
    act(() => useUpdate.setState({ waiting: "0.2.0" }));
    expect(host.textContent).toContain(t("settings.about.waiting", { version: "0.2.0" }));
    expect(buttons(host)).toContain(t("settings.about.install.confirm"));
    expect(buttons(host)).not.toContain(t("settings.about.install"));

    act(() => useApp.setState({ prefs: { ...DEFAULT_PREFS, auto_update_install: false } }));
    expect(host.textContent).toContain(t("settings.about.available", { version: "0.2.0" }));
    expect(buttons(host)).toContain(t("settings.about.install"));
  });

  it("turns automatic installs off with the automatic check", () => {
    const host = open(null);
    expect(installSwitch(host)).toMatchObject({ ariaChecked: "true", disabled: false });
    act(() => useApp.setState({ prefs: { ...DEFAULT_PREFS, auto_update_check: false } }));
    expect(installSwitch(host)).toMatchObject({ ariaChecked: "false", disabled: true });
  });

  it("has no switch for automatic installs in a copy that can't install on quit", () => {
    const host = open(null, false);
    expect(autoSwitch(host)).not.toBeNull();
    expect(installSwitch(host)).toBeNull();
  });

  it("leaves the update to Scoop, with its command to copy", () => {
    const host = open("scoop");
    expect(host.textContent).toContain(t("settings.about.available", { version: "0.2.0" }));
    expect(host.textContent).toContain(t("settings.about.manager.scoop", { command: "scoop update hatoba" }));
    expect(buttons(host)).not.toContain(t("settings.about.install"));
    expect(buttons(host)).toContain(t("settings.about.copyCommand"));
    expect(buttons(host)).toContain(t("settings.about.check"));
    expect(autoSwitch(host)).toBeNull();
    expect(installSwitch(host)).toBeNull();
  });

  it("leaves the update to the AUR helper", () => {
    const host = open("aur");
    expect(host.textContent).toContain(t("settings.about.manager.aur"));
    expect(buttons(host)).not.toContain(t("settings.about.install"));
    expect(buttons(host)).not.toContain(t("settings.about.copyCommand"));
    expect(autoSwitch(host)).toBeNull();
  });

  it("moves the update progress bar with translateX for determinate downloads and leaves indeterminate animated by CSS", () => {
    const host = open(null);

    act(() => useUpdate.setState({ install: { kind: "starting" } }));
    let bar = host.querySelector<HTMLElement>('[role="progressbar"]');
    let fill = bar?.firstElementChild as HTMLElement | null;
    expect(bar?.getAttribute("aria-valuenow")).toBeNull();
    expect(fill?.style.transform).toBe("");
    expect(fill?.style.width).toBe("");

    act(() => useUpdate.setState({ install: { kind: "downloading", downloaded: 40, total: 100 } }));
    bar = host.querySelector<HTMLElement>('[role="progressbar"]');
    fill = bar?.firstElementChild as HTMLElement | null;
    expect(bar?.getAttribute("aria-valuenow")).toBe("40");
    expect(fill?.style.transform).toBe("translateX(-60%)");
    expect(fill?.style.width).toBe("");

    act(() => useUpdate.setState({ install: { kind: "installing" } }));
    bar = host.querySelector<HTMLElement>('[role="progressbar"]');
    fill = bar?.firstElementChild as HTMLElement | null;
    expect(bar?.getAttribute("aria-valuenow")).toBe("100");
    expect(fill?.style.transform).toBe("translateX(0%)");
  });
});
