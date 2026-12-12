import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { VaultStatus } from "@/ipc/types";

const seen = vi.hoisted(() => ({
  workspaceImports: 0,
  onboardingImports: 0,
  failWarm: 0,
  unlockMounts: 0,
  unlockUnmounts: 0,
  vault: "locked" as VaultStatus["state"],
  calls: [] as string[],
}));

vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: new Proxy(
    {},
    {
      get: (_target, name: string) => async () => {
        seen.calls.push(name);
        if (name === "listen") return () => {};
        if (name === "app_info") return { platform: "windows", mica: false, version: "0.0.0" };
        if (name === "prefs_get") return {};
        if (name === "vault_status") return { state: seen.vault, retry_at: null };
        if (name === "window_floating") return false;
        return null;
      },
    },
  ),
}));

vi.mock("./data", () => ({
  useVaultData: { getState: () => ({ reload: async () => void seen.calls.push("reload") }) },
}));

vi.mock("@/features/unlock/UnlockScreen", async () => {
  const { useEffect } = await import("react");
  return {
    UnlockScreen: () => {
      useEffect(() => {
        seen.unlockMounts++;
        return () => void seen.unlockUnmounts++;
      }, []);
      return <form data-part="unlock" />;
    },
  };
});

// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

/** Fresh modules for each test, since the loaded parts are kept for the page's lifetime. */
async function modules() {
  // Registered again for each test, so that a count says what this test imported.
  vi.doMock("./Workspace", () => {
    seen.workspaceImports++;
    return {
      warm: async () => {
        if (seen.failWarm > 0) {
          seen.failWarm--;
          throw new Error("chunk failed");
        }
      },
      WorkspaceMain: () => <main data-part="workspace" />,
      WorkspaceDialogs: () => null,
    };
  });
  vi.doMock("@/features/onboarding/Onboarding", () => {
    seen.onboardingImports++;
    return { Onboarding: () => <div data-part="onboarding" /> };
  });
  const { act } = await import("react");
  const { createRoot } = await import("react-dom/client");
  const { App } = await import("./App");
  const { boot, enterUnlocked } = await import("./boot");
  const { workspace } = await import("./parts");
  const { useApp } = await import("./store");
  const { t } = await import("@/i18n");
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  const render = () => act(async () => root.render(<App />));
  unmount = () => {
    act(() => root.unmount());
    host.remove();
  };
  const part = (name: string) => host.querySelector(`[data-part="${name}"]`);
  const retry = () => [...host.querySelectorAll("button")].find((b) => b.textContent === t("btn.retry"));
  return { act, boot, enterUnlocked, workspace, useApp, host, render, part, retry };
}

let unmount: (() => void) | null = null;
beforeEach(() => {
  vi.resetModules();
  Object.assign(seen, {
    workspaceImports: 0,
    onboardingImports: 0,
    failWarm: 0,
    unlockMounts: 0,
    unlockUnmounts: 0,
    vault: "locked",
    calls: [],
  });
});
afterEach(() => {
  unmount?.();
  unmount = null;
  vi.restoreAllMocks();
});

describe("the lock screen", () => {
  it("shows without the workspace's code", async () => {
    const m = await modules();
    await m.boot();
    expect(m.useApp.getState().phase).toBe("locked");
    await m.render();
    expect(m.part("unlock")).not.toBeNull();
    expect(m.part("workspace")).toBeNull();
    expect(seen.workspaceImports).toBe(0);
    expect(seen.onboardingImports).toBe(0);
  });

  it("stays mounted when the workspace's code arrives during an unlock", async () => {
    const m = await modules();
    await m.boot();
    await m.render();
    await m.act(async () => void (await m.workspace.load()));
    expect(m.part("unlock")).not.toBeNull();
    expect(m.part("workspace")).not.toBeNull();
    expect([seen.unlockMounts, seen.unlockUnmounts]).toEqual([1, 0]);
    // Nothing behind the lock screen is read until the vault opens.
    expect(seen.calls).not.toContain("reload");
  });
});

describe("entering the workspace", () => {
  it("waits for its code, so the first frame after the lock screen is the workspace", async () => {
    const m = await modules();
    await m.boot();
    await m.render();
    await m.act(() => m.enterUnlocked());
    expect(m.useApp.getState().phase).toBe("unlocked");
    expect(m.workspace.current()).not.toBeNull();
    expect(m.part("unlock")).toBeNull();
    expect(m.part("workspace")).not.toBeNull();
    expect(seen.workspaceImports).toBe(1);
  });

  it("offers a retry when its code doesn't load", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const m = await modules();
    await m.boot();
    await m.render();
    // The preload at the unlock and the load that follows fail; the retry gets the code.
    seen.failWarm = 2;
    m.workspace.preload();
    await m.act(() => m.enterUnlocked());
    await vi.waitFor(() => expect(m.retry()).toBeDefined());
    expect(m.useApp.getState().phase).toBe("unlocked");
    expect(m.part("workspace")).toBeNull();
    await m.act(async () => m.retry()!.click());
    await vi.waitFor(() => expect(m.part("workspace")).not.toBeNull());
  });

  it("is where a reload of an unlocked window goes, without the lock screen", async () => {
    seen.vault = "unlocked";
    const m = await modules();
    await m.boot();
    expect(m.useApp.getState().phase).toBe("unlocked");
    await m.render();
    expect(m.part("workspace")).not.toBeNull();
    expect(seen.unlockMounts).toBe(0);
  });
});

describe("a new vault", () => {
  it("goes straight to onboarding, with its code loaded first", async () => {
    seen.vault = "uninitialized";
    const m = await modules();
    await m.boot();
    expect(m.useApp.getState().phase).toBe("onboarding");
    await m.render();
    expect(m.part("onboarding")).not.toBeNull();
    expect(seen.workspaceImports).toBe(0);
    expect(seen.unlockMounts).toBe(0);
  });
});
