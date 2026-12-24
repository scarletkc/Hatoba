import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { LocalPrefs, SyncStatus, VaultStatus } from "@/ipc/types";

const seen = vi.hoisted(() => ({
  workspaceImports: 0,
  onboardingImports: 0,
  failWarm: 0,
  warmCalls: 0,
  /** Holds the workspace's code back until it settles. */
  warmGate: null as Promise<void> | null,
  syncGate: null as Promise<void> | null,
  vaultGate: null as Promise<void> | null,
  /** Holds the answer to a lock back, as MCP servers that are slow to stop do. */
  lockGate: null as Promise<void> | null,
  syncQueue: [] as Array<Promise<SyncStatus | null>>,
  vaultQueue: [] as Array<Promise<VaultStatus["state"]>>,
  syncStatus: null as SyncStatus | null,
  listeners: {} as Record<string, (payload: unknown) => void>,
  unlockMounts: 0,
  unlockUnmounts: 0,
  vault: "locked" as VaultStatus["state"],
  prefs: {} as Partial<LocalPrefs>,
  failReload: false,
  edits: [] as unknown[],
  failEdits: false,
  calls: [] as string[],
}));

vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: new Proxy(
    {},
    {
      get:
        (_target, name: string) =>
        async (...args: unknown[]) => {
          seen.calls.push(name);
          if (name === "listen") {
            seen.listeners[args[0] as string] = args[1] as (payload: unknown) => void;
            return () => {};
          }
          if (name === "app_info") return { platform: "windows", mica: false, version: "0.0.0" };
          if (name === "prefs_get") return seen.prefs;
          if (name === "vault_status") {
            const queued = seen.vaultQueue.shift();
            if (queued) return { state: await queued, retry_at: null };
            await seen.vaultGate;
            return { state: seen.vault, retry_at: null };
          }
          if (name === "sync_status") {
            const queued = seen.syncQueue.shift();
            if (queued) return await queued;
            await seen.syncGate;
            return seen.syncStatus;
          }
          if (name === "vault_lock") return await seen.lockGate;
          if (name === "window_floating") return false;
          if (name === "sftp_edit_list") {
            if (seen.failEdits) throw new Error("not listed");
            return seen.edits;
          }
          if (name === "sftp_edit_changed") return !seen.calls.includes("sftp_edit_stop");
          if (name === "sftp_edit_stop") return true;
          return null;
        },
    },
  ),
}));

vi.mock("./data", () => ({
  useVaultData: {
    getState: () => ({
      reload: async () => {
        seen.calls.push("reload");
        if (seen.failReload) throw new Error("vault read failed");
      },
    }),
  },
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
        seen.warmCalls++;
        await seen.warmGate;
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
  let host = document.createElement("div");
  document.body.appendChild(host);
  let root: ReturnType<typeof createRoot> | null = createRoot(host);
  const render = () => {
    if (!root) {
      host = document.createElement("div");
      document.body.appendChild(host);
      root = createRoot(host);
    }
    const current = root;
    unmount = () => {
      act(() => current.unmount());
      host.remove();
      if (root === current) root = null;
    };
    return act(async () => current.render(<App />));
  };
  unmount = () => {
    if (!root) return;
    act(() => root!.unmount());
    host.remove();
    root = null;
  };
  const part = (name: string) => host.querySelector(`[data-part="${name}"]`);
  const retry = () => [...host.querySelectorAll("button")].find((b) => b.textContent === t("btn.retry"));
  return {
    act,
    t,
    boot,
    enterUnlocked,
    workspace,
    useApp,
    get host() {
      return host;
    },
    render,
    part,
    retry,
  };
}

let unmount: (() => void) | null = null;
beforeEach(() => {
  vi.resetModules();
  Object.assign(seen, {
    workspaceImports: 0,
    onboardingImports: 0,
    failWarm: 0,
    warmCalls: 0,
    warmGate: null,
    syncGate: null,
    vaultGate: null,
    lockGate: null,
    syncQueue: [],
    vaultQueue: [],
    syncStatus: null,
    listeners: {},
    unlockMounts: 0,
    unlockUnmounts: 0,
    vault: "locked",
    prefs: {},
    failReload: false,
    edits: [],
    failEdits: false,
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

describe("a start that fails after the prefs are read", () => {
  it("keeps the look they ask for", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    seen.vault = "unlocked";
    seen.prefs = { density: "compact", reduce_motion: "on" };
    seen.failReload = true;
    const m = await modules();
    await m.boot();
    expect(m.useApp.getState().phase).toBe("locked");
    expect(document.documentElement.dataset.density).toBe("compact");
    expect(document.documentElement.dataset.motion).toBe("reduce");
  });
});

// The backend stays open until the window answers.
describe("quitting while a reload left a file in editing", () => {
  const discardAndQuit = async () => {
    const m = await modules();
    await m.boot();
    await m.render();
    await m.act(async () => seen.listeners["app://quit"]({ conversations: [] }));
    const discard = () =>
      [...document.body.querySelectorAll("button")].find((b) => b.textContent === m.t("sftp.edit.discard"));
    const button = await vi.waitUntil(discard);
    expect(seen.calls).not.toContain("app_quit_confirmed");
    await m.act(async () => button.click());
    await vi.waitUntil(() => seen.calls.includes("app_quit_confirmed"));
    expect(m.part("workspace")).toBeNull();
  };

  beforeEach(() => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    seen.edits = [{ edit_id: "e1", tab_id: "tab-1", host: "web-01", session: "kept", name: "a", state: "failed" }];
  });

  it("asks over the lock screen, without the workspace's code", async () => {
    await discardAndQuit();
    expect(seen.workspaceImports).toBe(0);
  });

  it("asks when the workspace's code can't load", async () => {
    seen.vault = "unlocked";
    seen.failWarm = Infinity;
    await discardAndQuit();
  });

  it("asks after a start that failed", async () => {
    seen.vault = "unlocked";
    seen.failWarm = Infinity;
    seen.failReload = true;
    await discardAndQuit();
  });

  it("asks when the files can't be listed", async () => {
    seen.failEdits = true;
    await discardAndQuit();
  });
});

function deferred() {
  let resolve!: () => void;
  const promise = new Promise<void>((r) => (resolve = r));
  return { promise, resolve };
}

describe("entering the workspace", () => {
  it("waits for its code, so the first frame after the lock screen is the workspace", async () => {
    const m = await modules();
    await m.boot();
    await m.render();
    const code = deferred();
    seen.warmGate = code.promise;
    seen.vault = "unlocked";
    const entering = m.enterUnlocked();
    await vi.waitFor(() => expect(seen.warmCalls).toBe(1));
    expect(m.useApp.getState().phase).toBe("locked");
    expect(m.part("unlock")).not.toBeNull();
    expect(m.part("workspace")).toBeNull();
    code.resolve();
    await m.act(() => entering);
    expect(m.useApp.getState().phase).toBe("unlocked");
    expect(m.part("unlock")).toBeNull();
    expect(m.part("workspace")).not.toBeNull();
    expect(seen.workspaceImports).toBe(1);
  });

  it("loads its code again after a failed preload, and offers a retry when that fails too", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const m = await modules();
    await m.boot();
    await m.render();
    // The preload, the load on entering and the workspace's own load fail; the retry gets it.
    seen.failWarm = 3;
    m.workspace.preload();
    // The load shares the preload's attempt, so this waits for it to fail.
    await m.workspace.load().catch(() => {});
    expect(seen.warmCalls).toBe(1);
    seen.vault = "unlocked";
    await m.act(() => m.enterUnlocked());
    await vi.waitFor(() => expect(m.retry()).toBeDefined());
    expect(seen.warmCalls).toBe(3);
    expect(m.useApp.getState().phase).toBe("unlocked");
    expect(m.part("workspace")).toBeNull();
    await m.act(async () => m.retry()!.click());
    await vi.waitFor(() => expect(m.part("workspace")).not.toBeNull());
    expect(seen.warmCalls).toBe(4);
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

  it("opens the workspace without waiting on sync_status or vault_status once listening", async () => {
    const m = await modules();
    await m.boot();
    await m.render();
    const sync = deferred();
    const vault = deferred();
    seen.syncGate = sync.promise;
    seen.vaultGate = vault.promise;
    seen.syncStatus = { kind: "worker", state: "idle" } as SyncStatus;
    seen.vault = "unlocked";

    await m.act(() => m.enterUnlocked());
    expect(m.useApp.getState().phase).toBe("unlocked");
    expect(m.part("workspace")).not.toBeNull();
    expect(m.useApp.getState().sync).toBeNull();

    sync.resolve();
    vault.resolve();
    await vi.waitFor(() => {
      expect(m.useApp.getState().sync?.kind).toBe("worker");
      expect(m.useApp.getState().vault?.state).toBe("unlocked");
    });
  });

  it("drops a background sync_status that resolves after a lock or a live sync event", async () => {
    const m = await modules();
    await m.boot();
    await m.render();

    const syncAfterLock = deferred();
    seen.syncGate = syncAfterLock.promise;
    seen.syncStatus = { kind: "worker", state: "idle" } as SyncStatus;
    seen.vault = "unlocked";
    await m.act(() => m.enterUnlocked());
    m.act(() => seen.listeners["vault://locked"]!({ reason: "manual" }));
    syncAfterLock.resolve();
    await Promise.resolve();
    await Promise.resolve();
    expect(m.useApp.getState().sync).toBeNull();

    const syncAfterEvent = deferred();
    seen.syncGate = syncAfterEvent.promise;
    seen.syncStatus = { kind: "worker", state: "idle" } as SyncStatus;
    const live = { kind: "worker", state: "syncing" } as SyncStatus;
    await m.act(() => m.enterUnlocked());
    m.act(() => seen.listeners["sync://status"]!(live));
    syncAfterEvent.resolve();
    await Promise.resolve();
    await Promise.resolve();
    expect(m.useApp.getState().sync).toBe(live);
  });

  it("drops a stale sync_status from an earlier unlock after locking and unlocking again", async () => {
    const m = await modules();
    await m.boot();
    await m.render();
    seen.vault = "unlocked";

    let resolveFirst!: (status: SyncStatus | null) => void;
    let resolveSecond!: (status: SyncStatus | null) => void;
    const first = new Promise<SyncStatus | null>((r) => (resolveFirst = r));
    const second = new Promise<SyncStatus | null>((r) => (resolveSecond = r));
    seen.syncQueue.push(first, second);

    await m.act(() => m.enterUnlocked());
    m.act(() => seen.listeners["vault://locked"]!({ reason: "manual" }));
    await m.act(() => m.enterUnlocked());

    const stale = { kind: "worker", state: "error" } as SyncStatus;
    const fresh = { kind: "worker", state: "idle" } as SyncStatus;
    resolveFirst(stale);
    await Promise.resolve();
    await Promise.resolve();
    expect(m.useApp.getState().sync).toBeNull();

    resolveSecond(fresh);
    await vi.waitFor(() => {
      expect(m.useApp.getState().sync).toBe(fresh);
    });
  });

  it("re-locks the UI if background vault_status discovers a lock, without affecting a newer unlock", async () => {
    const m = await modules();
    await m.boot();
    await m.render();
    seen.vault = "unlocked";

    let resolveFirstVault!: (state: VaultStatus["state"]) => void;
    const firstVault = new Promise<VaultStatus["state"]>((r) => (resolveFirstVault = r));
    seen.vaultQueue.push(firstVault);

    await m.act(() => m.enterUnlocked());
    expect(m.useApp.getState().phase).toBe("unlocked");
    resolveFirstVault("locked");
    await vi.waitFor(() => {
      expect(m.useApp.getState().phase).toBe("locked");
      expect(m.part("unlock")).not.toBeNull();
    });

    // A stale locked response from an earlier unlock must not lock a newer unlock.
    let resolveStaleVault!: (state: VaultStatus["state"]) => void;
    let resolveFreshVault!: (state: VaultStatus["state"]) => void;
    seen.vaultQueue.push(
      new Promise<VaultStatus["state"]>((r) => (resolveStaleVault = r)),
      new Promise<VaultStatus["state"]>((r) => (resolveFreshVault = r)),
    );
    await m.act(() => m.enterUnlocked());
    m.act(() => seen.listeners["vault://locked"]!({ reason: "manual" }));
    await m.act(() => m.enterUnlocked());
    expect(m.useApp.getState().phase).toBe("unlocked");

    resolveStaleVault("locked");
    await Promise.resolve();
    await Promise.resolve();
    expect(m.useApp.getState().phase).toBe("unlocked");

    resolveFreshVault("unlocked");
    await vi.waitFor(() => {
      expect(m.useApp.getState().vault?.state).toBe("unlocked");
    });
    expect(m.useApp.getState().phase).toBe("unlocked");
  });
});

describe("a manual lock", () => {
  it("does not lock again once its command returns, after the user unlocked", async () => {
    const m = await modules();
    await m.boot();
    await m.render();
    seen.vault = "unlocked";
    await m.act(() => m.enterUnlocked());
    const stopped = deferred();
    seen.lockGate = stopped.promise;
    const locking = m.useApp.getState().lock();
    m.act(() => seen.listeners["vault://locked"]!({ reason: "manual" }));
    expect(m.part("unlock")).not.toBeNull();
    await m.act(() => m.enterUnlocked());
    stopped.resolve();
    await m.act(() => locking);
    expect(m.useApp.getState().phase).toBe("unlocked");
    expect(m.part("unlock")).toBeNull();
  });
});

describe("a lock while the workspace's code loads", () => {
  it("keeps the lock screen up", async () => {
    const m = await modules();
    await m.boot();
    await m.render();
    const code = deferred();
    seen.warmGate = code.promise;
    // The status still reads unlocked: the event alone has to stop the workspace.
    seen.vault = "unlocked";
    const entering = m.enterUnlocked();
    await vi.waitFor(() => expect(seen.warmCalls).toBe(1));
    m.act(() => seen.listeners["vault://locked"]!({ reason: "sleep" }));
    code.resolve();
    await m.act(() => expect(entering).rejects.toMatchObject({ code: "cancelled" }));
    expect(m.useApp.getState().phase).toBe("locked");
    expect(m.useApp.getState().lockReason).toBe("sleep");
    expect(m.part("unlock")).not.toBeNull();
    expect([seen.unlockMounts, seen.unlockUnmounts]).toEqual([1, 0]);
  });

  it("keeps the lock screen up after a reload, before anything listens", async () => {
    const failed = vi.spyOn(console, "error");
    seen.vault = "unlocked";
    const code = deferred();
    seen.warmGate = code.promise;
    const m = await modules();
    const booting = m.boot();
    await vi.waitFor(() => expect(seen.warmCalls).toBe(1));
    seen.vault = "locked";
    code.resolve();
    await booting;
    expect(m.useApp.getState().phase).toBe("locked");
    // Not taken for a failed boot, which would drop the preferences.
    expect(failed).not.toHaveBeenCalled();
    await m.render();
    expect(m.part("unlock")).not.toBeNull();
  });

  it("falls back to checking vault_status after the lock listener unmounts", async () => {
    const m = await modules();
    await m.boot();
    await m.render();
    unmount?.();
    unmount = null;
    seen.vault = "locked";
    await expect(m.enterUnlocked()).rejects.toMatchObject({ code: "cancelled" });
    expect(m.useApp.getState().phase).toBe("locked");
  });

  it("checks vault_status when the lock listener only subscribes after enterUnlocked starts", async () => {
    const m = await modules();
    await m.boot();
    const code = deferred();
    seen.warmGate = code.promise;
    seen.vault = "locked";

    const entering = m.enterUnlocked();
    await vi.waitFor(() => expect(seen.warmCalls).toBe(1));
    await m.render();
    code.resolve();
    await m.act(() => expect(entering).rejects.toMatchObject({ code: "cancelled" }));
    expect(m.useApp.getState().phase).toBe("locked");
    expect(m.part("unlock")).not.toBeNull();
  });

  it("checks vault_status if the lock listener unsubscribes and resubscribes during enterUnlocked", async () => {
    const m = await modules();
    await m.boot();
    await m.render();
    const code = deferred();
    seen.warmGate = code.promise;
    seen.vault = "unlocked";

    const entering = m.enterUnlocked();
    await vi.waitFor(() => expect(seen.warmCalls).toBe(1));
    unmount?.();
    unmount = null;
    seen.vault = "locked";
    await m.render();
    code.resolve();
    await m.act(() => expect(entering).rejects.toMatchObject({ code: "cancelled" }));
    expect(m.useApp.getState().phase).toBe("locked");
    expect(m.part("unlock")).not.toBeNull();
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
