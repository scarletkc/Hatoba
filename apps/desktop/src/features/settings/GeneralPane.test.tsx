import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { CliCommandView } from "@/ipc/types";

// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const writeClipboard = vi.hoisted(() => vi.fn(async (_text: string) => {}));
vi.mock("@/lib/clipboard", async (importActual) => ({
  ...(await importActual<typeof import("@/lib/clipboard")>()),
  writeClipboard,
}));

const cliCommandGet = vi.fn<() => Promise<CliCommandView>>();
const autostartGet = vi.fn<() => Promise<boolean>>(async () => false);
const autostartSet = vi.fn<(enabled: boolean) => Promise<boolean>>(async (enabled) => enabled);
vi.mock("@/ipc/api", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/ipc/api")>();
  return {
    ...actual,
    api: new Proxy(actual.api, {
      get(target, prop, receiver) {
        if (prop === "cli_command_get") return cliCommandGet;
        if (prop === "autostart_get") return autostartGet;
        if (prop === "autostart_set") return autostartSet;
        return Reflect.get(target, prop, receiver);
      },
    }),
  };
});

const { errorMessage } = await import("@/app/errors");
const { t } = await import("@/i18n");
const { GeneralPane } = await import("./GeneralPane");

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let unmount: (() => void) | null = null;
afterEach(() => {
  act(() => unmount?.());
  unmount = null;
  cliCommandGet.mockReset();
  autostartGet.mockReset().mockResolvedValue(false);
  autostartSet.mockReset().mockImplementation(async (enabled) => enabled);
  writeClipboard.mockClear();
});

function renderGeneralPane() {
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  act(() => root.render(<GeneralPane />));
  unmount = () => {
    root.unmount();
    host.remove();
  };
  return host;
}

async function until<T>(find: () => T | null | undefined | false): Promise<T> {
  for (let i = 0; i < 200; i++) {
    const found = find();
    if (found) return found;
    await act(() => new Promise((r) => setTimeout(r, 10)));
  }
  throw new Error("not found in time");
}

describe("GeneralPane skill row", () => {
  it("shows the install command when the skill is not outdated", async () => {
    cliCommandGet.mockResolvedValue({
      enabled: true,
      location: "/usr/local/bin/hatoba",
      on_path: true,
      access: true,
      skill_outdated: false,
    });

    const host = renderGeneralPane();
    await until(() => host.textContent?.includes("npx skills add scarletkc/Hatoba --skill hatoba-cli -g"));
    expect(host.textContent).not.toContain("npx skills update hatoba-cli -g");
    expect(host.textContent).not.toContain(t("settings.cliAccess.skill.outdated"));
    expect(host.querySelector(".ph-arrow-circle-down")).toBeNull();
    const copyButton = Array.from(host.querySelectorAll("button")).find(
      (b) => b.textContent?.trim() === t("settings.about.copyCommand"),
    );
    expect(copyButton).toBeTruthy();
    expect(copyButton?.className).not.toMatch(/primary/);
  });

  it("says the skill is out of date and copies the update command when outdated", async () => {
    cliCommandGet.mockResolvedValue({
      enabled: true,
      location: "/usr/local/bin/hatoba",
      on_path: true,
      access: true,
      skill_outdated: true,
    });

    const host = renderGeneralPane();
    await until(() => host.textContent?.includes(t("settings.cliAccess.skill")));
    expect(host.textContent).toContain(t("settings.cliAccess.skill.outdated"));
    expect(host.textContent).toContain("npx skills update hatoba-cli -g");
    expect(host.textContent).not.toContain("npx skills add scarletkc/Hatoba --skill hatoba-cli -g");
    expect(host.querySelector(".ph-arrow-circle-down")).not.toBeNull();

    const copyButton = Array.from(host.querySelectorAll("button")).find(
      (b) => b.textContent?.trim() === t("settings.about.copyCommand"),
    );
    expect(copyButton).toBeTruthy();
    expect(copyButton?.className).toMatch(/primary/);
    await act(async () => {
      copyButton?.click();
    });
    expect(writeClipboard).toHaveBeenCalledWith("npx skills update hatoba-cli -g");
  });
});

describe("GeneralPane launch at login row", () => {
  const findSwitch = (host: HTMLElement) =>
    host.querySelector<HTMLButtonElement>(`button[role="switch"][aria-label="${t("settings.launchAtLogin")}"]`);

  it("reads the current OS state and toggles launch at login", async () => {
    cliCommandGet.mockResolvedValue({
      enabled: false,
      location: "/usr/local/bin/hatoba",
      on_path: true,
      access: false,
      skill_outdated: false,
    });
    autostartGet.mockResolvedValue(true);

    const host = renderGeneralPane();
    const sw = await until(() => {
      const el = findSwitch(host);
      return el && !el.disabled ? el : null;
    });
    expect(sw.getAttribute("aria-checked")).toBe("true");

    await act(async () => {
      sw.click();
    });
    expect(autostartSet).toHaveBeenCalledWith(false);
    expect(sw.getAttribute("aria-checked")).toBe("false");

    await act(async () => {
      sw.click();
    });
    expect(autostartSet).toHaveBeenCalledWith(true);
    expect(sw.getAttribute("aria-checked")).toBe("true");
  });

  it("keeps the previous state when autostart_set fails", async () => {
    cliCommandGet.mockResolvedValue({
      enabled: false,
      location: "/usr/local/bin/hatoba",
      on_path: true,
      access: false,
      skill_outdated: false,
    });
    autostartGet.mockResolvedValue(false);
    const blocked = { code: "login_item_blocked", detail: "launch at login is disabled in macOS Login Items" };
    autostartSet.mockRejectedValueOnce(blocked);

    const host = renderGeneralPane();
    const sw = await until(() => {
      const el = findSwitch(host);
      return el && !el.disabled ? el : null;
    });
    expect(sw.getAttribute("aria-checked")).toBe("false");

    await act(async () => {
      sw.click();
    });
    expect(autostartSet).toHaveBeenCalledWith(true);
    expect(sw.getAttribute("aria-checked")).toBe("false");
    expect(errorMessage(t, blocked)).toBe(t("err.login_item_blocked"));
  });
});
