import { beforeEach, describe, expect, it, vi } from "vitest";
import type { LocalPrefs, VaultStatus, ZoomView } from "@/ipc/types";

const system = vi.hoisted(() => ({ reducesMotion: false }));

// The store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", (query: string) => ({
  get matches() {
    return query.includes("reduced-motion") && system.reducesMotion;
  },
  addEventListener() {},
  removeEventListener() {},
}));

const backend = vi.hoisted(() => ({
  pending: [] as ((status: VaultStatus) => void)[],
  prefsSaves: [] as { prefs: LocalPrefs; resolve: () => void; reject: (err: unknown) => void }[],
  zooms: [] as { percent: number; resolve: (z: ZoomView) => void; reject: (err: unknown) => void }[],
}));

vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: {
    vault_status: () => new Promise<VaultStatus>((resolve) => backend.pending.push(resolve)),
    prefs_save: (prefs: LocalPrefs) =>
      new Promise<void>((resolve, reject) => backend.prefsSaves.push({ prefs, resolve, reject })),
    window_zoom: (percent: number) =>
      new Promise<ZoomView>((resolve, reject) => backend.zooms.push({ percent, resolve, reject })),
  },
}));

const { applyExternalZoom, applyPrefs, currentZoomTarget, DEFAULT_PREFS, useApp } = await import("./store");

const status = (state: VaultStatus["state"]) => ({ state }) as VaultStatus;

beforeEach(() => {
  backend.pending.length = 0;
  backend.prefsSaves.length = 0;
  backend.zooms.length = 0;
  useApp.setState({ prefs: DEFAULT_PREFS, zoom: { zoom: 100, max: 200 } });
});

describe("refreshVault", () => {
  it("keeps the newest status when an older read finishes last", async () => {
    const older = useApp.getState().refreshVault();
    const newer = useApp.getState().refreshVault();
    const [first, second] = backend.pending.splice(0);
    second!(status("locked"));
    await newer;
    first!(status("unlocked"));
    expect((await older).state).toBe("unlocked");
    expect(useApp.getState().vault?.state).toBe("locked");
  });
});

describe("setPrefs", () => {
  it("rolls back store prefs and DOM when prefs_save fails", async () => {
    const next = { ...DEFAULT_PREFS, appearance: "light" as const };
    const saving = useApp.getState().setPrefs(next);
    expect(useApp.getState().prefs.appearance).toBe("light");
    expect(document.documentElement.dataset.theme).toBe("light");

    backend.prefsSaves[0].reject(new Error("disk full"));
    await expect(saving).rejects.toThrow("disk full");
    expect(useApp.getState().prefs.appearance).toBe(DEFAULT_PREFS.appearance);
  });

  it("keeps a newer succeeding save when an older save fails", async () => {
    const first = useApp.getState().setPrefs({ ...DEFAULT_PREFS, density: "compact" });
    const second = useApp.getState().setPrefs({ ...DEFAULT_PREFS, density: "regular", host_probe: false });

    backend.prefsSaves[0].reject(new Error("busy"));
    await expect(first).rejects.toThrow("busy");
    expect(useApp.getState().prefs.host_probe).toBe(false);

    backend.prefsSaves[1].resolve();
    await second;
    expect(useApp.getState().prefs.host_probe).toBe(false);
  });

  it("reconcilePrefs updates local state without saving, survives an in-flight rollback, and re-persists after it", async () => {
    useApp.setState({ prefs: { ...DEFAULT_PREFS, default_proxy_id: "p1", app_proxy_id: "p1" } });

    const saving = useApp.getState().setPrefs({ ...useApp.getState().prefs, host_probe: false });
    expect(backend.prefsSaves).toHaveLength(1);

    useApp.getState().reconcilePrefs({ default_proxy_id: null, app_proxy_id: null });
    // No extra prefs_save IPC call is issued for backend-driven reconciliation.
    expect(backend.prefsSaves).toHaveLength(1);
    expect(useApp.getState().prefs.default_proxy_id).toBeNull();
    expect(useApp.getState().prefs.app_proxy_id).toBeNull();

    backend.prefsSaves[0].reject(new Error("disk full"));
    await expect(saving).rejects.toThrow("disk full");
    expect(useApp.getState().prefs.host_probe).toBe(true);
    expect(useApp.getState().prefs.default_proxy_id).toBeNull();
    expect(useApp.getState().prefs.app_proxy_id).toBeNull();
    // An earlier save that succeeded may have written the deleted ids back; the failed one doesn't stop the repair.
    await vi.waitFor(() => expect(backend.prefsSaves).toHaveLength(2));
    expect(backend.prefsSaves[1].prefs.default_proxy_id).toBeNull();
    expect(backend.prefsSaves[1].prefs.app_proxy_id).toBeNull();
    expect(backend.prefsSaves[1].prefs.host_probe).toBe(true);
    backend.prefsSaves[1].resolve();
  });

  it("reconcilePrefs re-persists cleared fields on disk if an in-flight save succeeds", async () => {
    useApp.setState({ prefs: { ...DEFAULT_PREFS, default_proxy_id: "p1", app_proxy_id: "p1" } });

    const saving = useApp.getState().setPrefs({ ...useApp.getState().prefs, host_probe: false });
    expect(backend.prefsSaves).toHaveLength(1);

    useApp.getState().reconcilePrefs({ default_proxy_id: null, app_proxy_id: null });
    expect(backend.prefsSaves).toHaveLength(1);

    backend.prefsSaves[0].resolve();
    await saving;
    await vi.waitFor(() => expect(backend.prefsSaves).toHaveLength(2));
    expect(backend.prefsSaves[1].prefs.default_proxy_id).toBeNull();
    expect(backend.prefsSaves[1].prefs.app_proxy_id).toBeNull();
    expect(backend.prefsSaves[1].prefs.host_probe).toBe(false);
    backend.prefsSaves[1].resolve();
  });
});

describe("setZoom", () => {
  it("tracks target synchronously and ignores stale out-of-order replies", async () => {
    const first = useApp.getState().setZoom(110);
    expect(currentZoomTarget()).toBe(110);
    const second = useApp.getState().setZoom(125);
    expect(currentZoomTarget()).toBe(125);

    backend.zooms[1].resolve({ zoom: 125, max: 200 });
    // Second call saves ui_zoom pref after applying zoom; resolve it immediately.
    await vi.waitFor(() => expect(backend.prefsSaves).toHaveLength(1));
    backend.prefsSaves[0].resolve();
    await second;
    expect(useApp.getState().zoom.zoom).toBe(125);
    expect(currentZoomTarget()).toBe(125);

    backend.zooms[0].resolve({ zoom: 110, max: 200 });
    await first;
    expect(useApp.getState().zoom.zoom).toBe(125);

    applyExternalZoom({ zoom: 100, max: 150 });
    expect(useApp.getState().zoom).toEqual({ zoom: 100, max: 150 });
    expect(currentZoomTarget()).toBe(100);
  });

  it("keeps the pref at the applied zoom when saving it fails", async () => {
    const zooming = useApp.getState().setZoom(125);
    backend.zooms[0].resolve({ zoom: 125, max: 200 });
    await vi.waitFor(() => expect(backend.prefsSaves).toHaveLength(1));
    backend.prefsSaves[0].reject(new Error("disk full"));
    await expect(zooming).rejects.toThrow("disk full");
    expect(useApp.getState().zoom.zoom).toBe(125);
    expect(useApp.getState().prefs.ui_zoom).toBe(125);
  });
});

describe("applyPrefs", () => {
  it("reduces motion when the setting says so, and with the system only while it follows it", () => {
    const motion = (reduce_motion: LocalPrefs["reduce_motion"], systemReduces: boolean) => {
      system.reducesMotion = systemReduces;
      applyPrefs({ ...DEFAULT_PREFS, reduce_motion });
      return document.documentElement.dataset.motion;
    };
    expect(motion("system", false)).toBeUndefined();
    expect(motion("system", true)).toBe("reduce");
    expect(motion("on", false)).toBe("reduce");
    expect(motion("off", true)).toBeUndefined();
  });
});
