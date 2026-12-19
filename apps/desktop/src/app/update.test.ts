import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { appError } from "@/ipc/api";
import type { AvailableUpdate, PackageManager, UpdateCheck, UpdateProgress } from "@/ipc/types";

const backend = vi.hoisted(() => ({
  calls: 0,
  answer: null as (() => Promise<UpdateCheck>) | null,
  installs: 0,
  install: null as ((onProgress: (p: UpdateProgress) => void) => Promise<void>) | null,
  downloads: 0,
  download: null as ((onProgress: (p: UpdateProgress) => void) => Promise<void>) | null,
  autoCheck: false,
  autoInstall: false,
  canInstallOnQuit: true,
  manager: null as PackageManager | null,
  settingsOpen: false,
  confirmed: [] as string[],
}));

vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: {
    update_check: () => {
      backend.calls++;
      return backend.answer!();
    },
    update_install: (onProgress: (p: UpdateProgress) => void) => {
      backend.installs++;
      return backend.install!(onProgress);
    },
    update_download: (onProgress: (p: UpdateProgress) => void) => {
      backend.downloads++;
      return backend.download!(onProgress);
    },
  },
}));

vi.mock("@/features/settings/AboutPane", () => ({
  confirmInstall: async (_: unknown, update: AvailableUpdate) => void backend.confirmed.push(update.version),
}));

vi.mock("./store", () => {
  const state = () => ({
    phase: "unlocked",
    settingsOpen: backend.settingsOpen,
    openSettings: (open: boolean) => void (backend.settingsOpen = open),
    prefs: { auto_update_check: backend.autoCheck, auto_update_install: backend.autoInstall },
    info: { package_manager: backend.manager, installs_on_quit: backend.canInstallOnQuit },
  });
  return {
    useApp: Object.assign((select: (st: ReturnType<typeof state>) => unknown) => select(state()), { getState: state }),
  };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const found = (version: string | null): UpdateCheck => ({
  current_version: "0.1.0",
  update: version
    ? {
        version,
        notes: "## New\n\nThings.",
        published_at: 1_790_856_000_000,
        release_url: `https://github.com/scarletkc/Hatoba/releases/tag/v${version}`,
      }
    : null,
});
const offline = appError("sync_offline", "GitHub could not be reached");
const badSignature = appError("update_signature", "Minisign error");

// Each test gets fresh module state: the store and the automatic check's once-per-launch start.
async function load() {
  vi.resetModules();
  return import("./update");
}

function offered({ useOfferedUpdate }: Awaited<ReturnType<typeof load>>): AvailableUpdate | null {
  let update: AvailableUpdate | null = null;
  const Probe = () => {
    update = useOfferedUpdate();
    return null;
  };
  const root = createRoot(document.createElement("div"));
  act(() => root.render(createElement(Probe)));
  act(() => root.unmount());
  return update;
}

beforeEach(() => {
  backend.calls = 0;
  backend.answer = async () => found(null);
  backend.installs = 0;
  backend.install = () => new Promise(() => {});
  backend.downloads = 0;
  backend.download = async () => {};
  backend.autoCheck = false;
  backend.autoInstall = false;
  backend.canInstallOnQuit = true;
  backend.manager = null;
  backend.settingsOpen = false;
  backend.confirmed = [];
});

describe("update check", () => {
  it("records a newer release, which lights the Settings button's dot", async () => {
    const update = await load();
    backend.answer = async () => found("0.2.0");
    await update.useUpdate.getState().check();
    expect(update.useUpdate.getState()).toMatchObject({ checking: false, error: null, result: found("0.2.0") });
    expect(offered(update)).toEqual(found("0.2.0").update);
  });

  it("does not light the dot when no release is newer", async () => {
    const update = await load();
    await update.useUpdate.getState().check();
    expect(update.useUpdate.getState().result).toEqual(found(null));
    expect(offered(update)).toBeNull();
  });

  it("joins a check that is already running", async () => {
    const { useUpdate } = await load();
    let finish!: (v: UpdateCheck) => void;
    backend.answer = () => new Promise((resolve) => (finish = resolve));
    const first = useUpdate.getState().check();
    const second = useUpdate.getState().check();
    expect(useUpdate.getState().checking).toBe(true);
    finish(found("0.2.0"));
    await Promise.all([first, second]);
    expect(backend.calls).toBe(1);
    expect(useUpdate.getState().checking).toBe(false);
  });

  it("keeps the last result through a failure and clears the error on the next check", async () => {
    const update = await load();
    const { useUpdate } = update;
    backend.answer = async () => found("0.2.0");
    await useUpdate.getState().check();
    backend.answer = () => Promise.reject(offline);
    await useUpdate.getState().check();
    expect(useUpdate.getState().error).toEqual(offline);
    expect(offered(update)).toEqual(found("0.2.0").update);

    backend.answer = async () => found("0.2.0");
    const next = useUpdate.getState().check();
    expect(useUpdate.getState().error).toBeNull();
    await next;
  });
});

describe("update install", () => {
  it("follows the download until the app closes for the installer", async () => {
    const { useUpdate } = await load();
    let report!: (p: UpdateProgress) => void;
    backend.install = (onProgress) => {
      report = onProgress;
      return new Promise(() => {});
    };
    void useUpdate.getState().installUpdate();
    expect(useUpdate.getState().install).toEqual({ kind: "starting" });
    report({ kind: "downloading", downloaded: 1024, total: 4096 });
    expect(useUpdate.getState().install).toEqual({ kind: "downloading", downloaded: 1024, total: 4096 });
    report({ kind: "installing" });
    expect(useUpdate.getState().install).toEqual({ kind: "installing" });

    void useUpdate.getState().installUpdate();
    expect(backend.installs).toBe(1);
  });

  it("records why an install failed and allows another try", async () => {
    const { useUpdate } = await load();
    backend.install = () => Promise.reject(badSignature);
    await useUpdate.getState().installUpdate();
    expect(useUpdate.getState()).toMatchObject({ install: null, installError: badSignature });

    backend.install = () => Promise.reject(offline);
    await useUpdate.getState().installUpdate();
    expect(useUpdate.getState().installError).toEqual(offline);
    expect(backend.installs).toBe(2);
  });

  it("clears the install error when the next check starts", async () => {
    const { useUpdate } = await load();
    backend.install = () => Promise.reject(offline);
    await useUpdate.getState().installUpdate();
    const next = useUpdate.getState().check();
    expect(useUpdate.getState().installError).toBeNull();
    await next;
  });
});

describe("download to install on quit", () => {
  const settled = () => new Promise((resolve) => setTimeout(resolve));

  async function check(version: string | null = "0.2.0") {
    const { useUpdate } = await load();
    backend.answer = async () => found(version);
    await useUpdate.getState().check();
    await settled();
    return useUpdate;
  }

  beforeEach(() => {
    backend.autoCheck = true;
    backend.autoInstall = true;
  });

  it("downloads the release a check found, and the next one in its place", async () => {
    const useUpdate = await check();
    expect(useUpdate.getState()).toMatchObject({ install: null, waiting: "0.2.0" });

    backend.answer = async () => found("0.3.0");
    let finish!: () => void;
    backend.download = () => new Promise((resolve) => (finish = resolve));
    await useUpdate.getState().check();
    expect(useUpdate.getState()).toMatchObject({ install: { kind: "starting" }, waiting: null });
    finish();
    await settled();
    expect(useUpdate.getState()).toMatchObject({ install: null, waiting: "0.3.0" });
    expect(backend.downloads).toBe(2);
  });

  it("downloads nothing without a newer release", async () => {
    await check(null);
    expect(backend.downloads).toBe(0);
  });

  it.each([
    ["automatic installs are off", () => (backend.autoInstall = false)],
    ["automatic checks are off", () => (backend.autoCheck = false)],
    ["this copy can't install on quit", () => (backend.canInstallOnQuit = false)],
  ])("leaves the download to the user while %s", async (_, turnOff) => {
    turnOff();
    const useUpdate = await check();
    expect(backend.downloads).toBe(0);
    expect(useUpdate.getState()).toMatchObject({ result: found("0.2.0"), waiting: null });
  });

  it("keeps a failure quiet and tries again with the next check", async () => {
    vi.spyOn(console, "warn").mockImplementationOnce(() => {});
    backend.download = () => Promise.reject(offline);
    const useUpdate = await check();
    expect(useUpdate.getState()).toMatchObject({ install: null, installError: null, error: null, waiting: null });

    backend.download = async () => {};
    await useUpdate.getState().check();
    await settled();
    expect(useUpdate.getState().waiting).toBe("0.2.0");
  });

  it("waits for a running check, which may find a newer release", async () => {
    backend.autoInstall = false;
    const useUpdate = await check();
    let finish!: (v: UpdateCheck) => void;
    backend.answer = () => new Promise((resolve) => (finish = resolve));
    const next = useUpdate.getState().check();
    backend.autoInstall = true;
    await useUpdate.getState().downloadForQuit();
    expect(backend.downloads).toBe(0);
    finish(found("0.3.0"));
    await next;
    await settled();
    expect(backend.downloads).toBe(1);
    expect(useUpdate.getState().waiting).toBe("0.3.0");
  });

  it("starts once the user turns automatic installs on", async () => {
    backend.autoInstall = false;
    const { useUpdate, useAutoUpdateCheck } = await load();
    backend.answer = async () => found("0.2.0");
    await useUpdate.getState().check();
    const Probe = () => {
      useAutoUpdateCheck(true);
      return null;
    };
    const root = createRoot(document.createElement("div"));
    await act(async () => root.render(createElement(Probe)));
    expect(backend.downloads).toBe(0);
    backend.autoInstall = true;
    await act(async () => root.render(createElement(Probe)));
    expect(backend.downloads).toBe(1);
    expect(useUpdate.getState().waiting).toBe("0.2.0");
    act(() => root.unmount());
  });
});

describe("install again after an install on quit failed", () => {
  const settled = () => new Promise((resolve) => setTimeout(resolve));

  it("installs what a check has found", async () => {
    const { useUpdate, retryInstall } = await load();
    backend.answer = async () => found("0.2.0");
    await useUpdate.getState().check();
    await retryInstall();
    await settled();
    expect(backend.settingsOpen).toBe(true);
    expect(backend.confirmed).toEqual(["0.2.0"]);
    expect(backend.calls).toBe(1);
  });

  it("waits for the first check and the download that follows it", async () => {
    backend.autoCheck = true;
    backend.autoInstall = true;
    const { useUpdate, retryInstall } = await load();
    let answer!: (v: UpdateCheck) => void;
    backend.answer = () => new Promise((resolve) => (answer = resolve));
    let finish!: () => void;
    backend.download = () => new Promise((resolve) => (finish = resolve));
    void useUpdate.getState().check();
    const retry = retryInstall();
    answer(found("0.2.0"));
    await settled();
    expect(backend.downloads).toBe(1);
    expect(backend.confirmed).toEqual([]);
    finish();
    await retry;
    await settled();
    expect(useUpdate.getState().install).toBeNull();
    expect(backend.confirmed).toEqual(["0.2.0"]);
    expect(backend.calls).toBe(1);
  });

  it.each([
    ["the check fails", () => Promise.reject(offline)],
    ["nothing is newer any more", async () => found(null)],
  ])("leaves it to About when %s", async (_, answer) => {
    const { retryInstall } = await load();
    backend.answer = answer;
    await retryInstall();
    await settled();
    expect(backend.settingsOpen).toBe(true);
    expect(backend.confirmed).toEqual([]);
  });

  it("installs nothing once Settings is closed", async () => {
    const { retryInstall } = await load();
    let answer!: (v: UpdateCheck) => void;
    backend.answer = () => new Promise((resolve) => (answer = resolve));
    const retry = retryInstall();
    backend.settingsOpen = false;
    answer(found("0.2.0"));
    await retry;
    await settled();
    expect(backend.confirmed).toEqual([]);
  });
});

describe("startAutoCheck", () => {
  const HOUR = 60 * 60 * 1000;
  const pass = (ms: number) => vi.advanceTimersByTimeAsync(ms);

  beforeEach(() => vi.useFakeTimers());
  afterEach(() => {
    vi.clearAllTimers();
    vi.useRealTimers();
  });

  it("does nothing while the automatic check is off", async () => {
    const { startAutoCheck, useUpdate } = await load();
    startAutoCheck();
    await pass(48 * HOUR);
    expect(backend.calls).toBe(0);
    expect(useUpdate.getState().result).toBeNull();
  });

  it("tells a copy that a package manager installed about a newer release, and downloads nothing", async () => {
    backend.autoCheck = true;
    backend.autoInstall = true;
    backend.manager = "aur";
    backend.canInstallOnQuit = false;
    backend.answer = async () => found("0.2.0");
    const update = await load();
    update.startAutoCheck();
    await pass(0);
    expect(offered(update)).toEqual(found("0.2.0").update);
    expect(backend.downloads).toBe(0);
  });

  it("checks after the first unlock, once however often it is asked", async () => {
    backend.autoCheck = true;
    const { startAutoCheck, useUpdate } = await load();
    startAutoCheck();
    await pass(0);
    expect(useUpdate.getState().result).not.toBeNull();
    startAutoCheck();
    await pass(HOUR);
    expect(backend.calls).toBe(1);
  });

  it("checks again a day after the last check while Hatoba runs", async () => {
    backend.autoCheck = true;
    const { startAutoCheck } = await load();
    startAutoCheck();
    await pass(0);
    await pass(23 * HOUR);
    expect(backend.calls).toBe(1);
    await pass(HOUR);
    expect(backend.calls).toBe(2);
    await pass(24 * HOUR);
    expect(backend.calls).toBe(3);
  });

  it("counts the day from a check the user ran", async () => {
    backend.autoCheck = true;
    const { startAutoCheck, useUpdate } = await load();
    startAutoCheck();
    await pass(0);
    await pass(12 * HOUR);
    await useUpdate.getState().check();
    await pass(12 * HOUR);
    expect(backend.calls).toBe(2);
    await pass(12 * HOUR);
    expect(backend.calls).toBe(3);
  });

  it("tries a failed check again an hour later", async () => {
    backend.autoCheck = true;
    backend.answer = () => Promise.reject(offline);
    const { startAutoCheck, useUpdate } = await load();
    startAutoCheck();
    await pass(0);
    expect(useUpdate.getState().error).toEqual(offline);
    backend.answer = async () => found("0.2.0");
    await pass(HOUR);
    expect(backend.calls).toBe(2);
    expect(useUpdate.getState().result).toEqual(found("0.2.0"));
  });

  it("starts checking once the user turns the automatic check on", async () => {
    const { startAutoCheck } = await load();
    startAutoCheck();
    await pass(HOUR);
    expect(backend.calls).toBe(0);
    backend.autoCheck = true;
    await pass(HOUR);
    expect(backend.calls).toBe(1);
  });

  it("does not check while an update installs", async () => {
    backend.autoCheck = true;
    const { startAutoCheck, useUpdate } = await load();
    startAutoCheck();
    await pass(0);
    void useUpdate.getState().installUpdate();
    await pass(48 * HOUR);
    expect(backend.calls).toBe(1);
  });
});
