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
  confirms: true,
  confirmed: [] as string[],
  unsentSettled: true as boolean | Promise<boolean>,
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

vi.mock("./UpdateDialog", () => ({
  confirmInstall: async (version: string) => {
    backend.confirmed.push(version);
    return backend.confirms;
  },
}));

vi.mock("@/session/quit", () => ({ settleForUpdate: async () => backend.unsentSettled, stopAsking() {} }));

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
  backend.confirms = true;
  backend.confirmed = [];
  backend.unsentSettled = true;
});

describe("update check", () => {
  it("records a newer release, which the title row offers", async () => {
    const update = await load();
    backend.answer = async () => found("0.2.0");
    await update.useUpdate.getState().check();
    expect(update.useUpdate.getState()).toMatchObject({ checking: false, error: null, result: found("0.2.0") });
    expect(offered(update)).toEqual(found("0.2.0").update);
  });

  it("offers nothing when no release is newer", async () => {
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

/** Lets the steps of an install that wait for each other run. */
const settled = () => new Promise((resolve) => setTimeout(resolve));

describe("update install", () => {
  async function checked(version = "0.2.0") {
    const update = await load();
    backend.answer = async () => found(version);
    await update.useUpdate.getState().check();
    return update;
  }

  it("downloads first, then installs until the app closes for the installer", async () => {
    const { useUpdate, offerInstall } = await checked();
    let report!: (p: UpdateProgress) => void;
    let finish!: () => void;
    backend.download = (onProgress) => {
      report = onProgress;
      return new Promise((resolve) => (finish = resolve));
    };
    void offerInstall();
    await settled();
    expect(backend.confirmed).toEqual(["0.2.0"]);
    expect(useUpdate.getState()).toMatchObject({
      asked: { version: "0.2.0", error: null },
      install: { kind: "starting" },
    });
    report({ kind: "downloading", downloaded: 1024, total: 4096 });
    expect(useUpdate.getState().install).toEqual({ kind: "downloading", downloaded: 1024, total: 4096 });
    expect(backend.installs).toBe(0);
    finish();
    await settled();
    expect(useUpdate.getState().install).toEqual({ kind: "installing" });

    // From the tray, which the dialog doesn't cover.
    await offerInstall();
    expect(backend.confirmed).toHaveLength(1);
    expect(backend.installs).toBe(1);
  });

  it("does nothing unless the user confirms", async () => {
    const { useUpdate, offerInstall } = await checked();
    backend.confirms = false;
    await offerInstall();
    expect(backend.downloads).toBe(0);
    expect(useUpdate.getState().asked).toBeNull();
  });

  it("calls the install off while an edited file's save would be lost, and keeps the download", async () => {
    const { useUpdate, offerInstall } = await checked();
    backend.unsentSettled = false;
    await offerInstall();
    expect(backend.downloads).toBe(1);
    expect(backend.installs).toBe(0);
    expect(useUpdate.getState()).toMatchObject({ asked: null, install: null });
  });

  it("leaves a package manager's copy to About", async () => {
    const { offerInstall } = await checked();
    backend.manager = "scoop";
    await offerInstall();
    expect(backend.settingsOpen).toBe(true);
    expect(backend.confirmed).toEqual([]);
  });

  it("says why an install failed, through later checks, and tries again", async () => {
    const { useUpdate } = await checked();
    backend.download = () => Promise.reject(offline);
    await useUpdate.getState().installUpdate("0.2.0");
    expect(useUpdate.getState()).toMatchObject({ install: null, asked: { version: "0.2.0", error: offline } });
    await useUpdate.getState().check();
    expect(useUpdate.getState().asked?.error).toEqual(offline);

    backend.download = async () => {};
    backend.install = () => Promise.reject(badSignature);
    await useUpdate.getState().installUpdate("0.2.0");
    expect(useUpdate.getState()).toMatchObject({ install: null, asked: { version: "0.2.0", error: badSignature } });
    expect(backend.installs).toBe(1);
    useUpdate.getState().cancelInstall();
    expect(useUpdate.getState().asked).toBeNull();
  });

  it("installs nothing once it is canceled, and the next try joins the download", async () => {
    const { useUpdate } = await checked();
    let finish!: () => void;
    backend.download = () => new Promise((resolve) => (finish = resolve));
    const first = useUpdate.getState().installUpdate("0.2.0");
    await settled();
    useUpdate.getState().cancelInstall();
    expect(useUpdate.getState()).toMatchObject({ asked: null, install: { kind: "starting" } });

    void useUpdate.getState().installUpdate("0.2.0");
    await settled();
    expect(backend.downloads).toBe(1);
    finish();
    await first;
    await settled();
    expect(backend.installs).toBe(1);

    const other = await checked();
    const canceled = other.useUpdate.getState().installUpdate("0.2.0");
    await settled();
    other.useUpdate.getState().cancelInstall();
    finish();
    await canceled;
    await settled();
    expect(backend.installs).toBe(1);
  });

  it("can't be canceled once the backend installs, even while that downloads again", async () => {
    const { useUpdate } = await checked();
    backend.install = (onProgress) => {
      onProgress({ kind: "downloading", downloaded: 0, total: 4096 });
      return new Promise(() => {});
    };
    void useUpdate.getState().installUpdate("0.2.0");
    await settled();
    expect(useUpdate.getState().install?.kind).toBe("downloading");
    useUpdate.getState().cancelInstall();
    expect(useUpdate.getState().asked).toMatchObject({ version: "0.2.0", handedOver: true });
  });

  it("joins the download in the background", async () => {
    backend.autoCheck = true;
    backend.autoInstall = true;
    let finish!: () => void;
    backend.download = () => new Promise((resolve) => (finish = resolve));
    const { useUpdate } = await checked();
    void useUpdate.getState().installUpdate("0.2.0");
    await settled();
    finish();
    await settled();
    expect(backend.downloads).toBe(1);
    expect(backend.installs).toBe(1);
  });
});

describe("download to install on quit", () => {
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

  it("downloads a release once however often a check finds it", async () => {
    const useUpdate = await check();
    await useUpdate.getState().check();
    expect(useUpdate.getState()).toMatchObject({ install: null, waiting: "0.2.0" });
    expect(backend.downloads).toBe(1);
  });

  it("keeps a failure quiet and tries again with the next check", async () => {
    vi.spyOn(console, "warn").mockImplementationOnce(() => {});
    backend.download = () => Promise.reject(offline);
    const useUpdate = await check();
    expect(useUpdate.getState()).toMatchObject({ install: null, asked: null, error: null, waiting: null });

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

describe("install again after an install failed while Hatoba was closed", () => {
  it("waits for the first check and installs what it finds", async () => {
    const { useUpdate, offerInstall } = await load();
    let answer!: (v: UpdateCheck) => void;
    backend.answer = () => new Promise((resolve) => (answer = resolve));
    void useUpdate.getState().check();
    void offerInstall("0.2.0");
    await settled();
    expect(useUpdate.getState().asked).toEqual({ version: "0.2.0", error: null });
    answer(found("0.3.0"));
    await settled();
    expect(useUpdate.getState().asked).toMatchObject({ version: "0.3.0", error: null });
    expect(backend.calls).toBe(1);
    expect(backend.installs).toBe(1);
  });

  it("says that the check failed", async () => {
    const { useUpdate, offerInstall } = await load();
    backend.answer = () => Promise.reject(offline);
    await offerInstall("0.2.0");
    expect(useUpdate.getState().asked).toEqual({ version: "0.2.0", error: offline });
    expect(backend.installs).toBe(0);
  });

  it("leaves it to About when nothing is newer any more", async () => {
    const { useUpdate, offerInstall } = await load();
    await offerInstall("0.2.0");
    expect(useUpdate.getState().asked).toBeNull();
    expect(backend.settingsOpen).toBe(true);
    expect(backend.downloads).toBe(0);
  });

  it("stops once it is canceled", async () => {
    const { useUpdate, offerInstall } = await load();
    let answer!: (v: UpdateCheck) => void;
    backend.answer = () => new Promise((resolve) => (answer = resolve));
    const retry = offerInstall("0.2.0");
    await settled();
    useUpdate.getState().cancelInstall();
    answer(found("0.2.0"));
    await retry;
    expect(backend.downloads).toBe(0);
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
    await pass(0);
    expect(backend.calls).toBe(1);
  });

  it("checks again every hour while Hatoba runs", async () => {
    backend.autoCheck = true;
    const { startAutoCheck } = await load();
    startAutoCheck();
    await pass(0);
    expect(backend.calls).toBe(1);
    await pass(HOUR);
    expect(backend.calls).toBe(2);
    await pass(HOUR);
    expect(backend.calls).toBe(3);
  });

  it("tries a failed download again an hour later", async () => {
    vi.spyOn(console, "warn").mockImplementationOnce(() => {});
    backend.autoCheck = true;
    backend.autoInstall = true;
    backend.answer = async () => found("0.2.0");
    backend.download = () => Promise.reject(offline);
    const { startAutoCheck, useUpdate } = await load();
    startAutoCheck();
    await pass(0);
    expect(useUpdate.getState().waiting).toBeNull();
    backend.download = async () => {};
    await pass(HOUR);
    expect(useUpdate.getState().waiting).toBe("0.2.0");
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
    backend.answer = async () => found("0.2.0");
    await useUpdate.getState().check();
    void useUpdate.getState().installUpdate("0.2.0");
    await pass(48 * HOUR);
    expect(backend.calls).toBe(2);
  });

  it("does not check while an update waits for an answer about edited files", async () => {
    backend.autoCheck = true;
    backend.answer = async () => found("0.2.0");
    const { startAutoCheck, useUpdate } = await load();
    startAutoCheck();
    await pass(0);
    let answer!: (settled: boolean) => void;
    backend.unsentSettled = new Promise((resolve) => (answer = resolve));
    const updating = useUpdate.getState().installUpdate("0.2.0");
    await pass(48 * HOUR);
    expect(backend.calls).toBe(1);
    answer(false);
    await updating;
    await pass(HOUR);
    expect(backend.calls).toBe(2);
  });

  it("goes on checking while the dialog of a failed install stays open", async () => {
    backend.autoCheck = true;
    const { startAutoCheck, useUpdate } = await load();
    startAutoCheck();
    await pass(0);
    useUpdate.setState({ asked: { version: "0.2.0", error: offline } });
    await pass(HOUR);
    expect(backend.calls).toBe(2);
  });
});
