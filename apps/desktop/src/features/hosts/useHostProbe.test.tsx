import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AnyHostView, HostView, ProxyView, SerialHostView } from "@/ipc/types";

const hostsProbe = vi.hoisted(() => vi.fn());
const prefsSave = vi.hoisted(() => vi.fn());
vi.mock("@/ipc/api", async (importActual) => {
  const actual = await importActual<typeof import("@/ipc/api")>();
  return {
    ...actual,
    api: new Proxy(actual.api, {
      get: (target, prop) =>
        prop === "hosts_probe" ? hostsProbe : prop === "prefs_save" ? prefsSave : Reflect.get(target, prop),
    }),
  };
});

import { useVaultData } from "@/app/data";
import { useApp } from "@/app/store";
import { PROBE_INTERVAL_MS, PROBE_LIMIT, useHostProbe, useProbeStatus } from "./useHostProbe";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function makeHost(id: string): HostView {
  return {
    id,
    name: id,
    address: "10.0.0.1",
    port: 22,
    username: "ops",
    auth_kind: "password",
    has_password: false,
    key_id: null,
    group_id: null,
    tags: [],
    favorite: false,
    sort: 0,
    jump_host_id: null,
    proxy_mode: "device_default",
    proxy_id: null,
    note: "",
    ai_notes: "",
    updated_at: 0,
    last_connected_at: null,
    os: null,
    show_stats: false,
    dashboard: true,
    env: [],
  };
}

describe("useHostProbe", () => {
  let host: HTMLDivElement;
  let root: Root;

  beforeEach(() => {
    vi.useFakeTimers();
    hostsProbe.mockReset();
    prefsSave.mockReset();
    prefsSave.mockResolvedValue(undefined);
    useApp.setState({ phase: "unlocked" });
    useVaultData.setState({ hosts: [], telnetHosts: [], proxies: [] });
    useApp.setState({ prefs: { ...useApp.getState().prefs, host_probe: true, default_proxy_id: null } });
    useProbeStatus.setState({ online: {} });
    Object.defineProperty(document, "visibilityState", { value: "visible", configurable: true });
    host = document.createElement("div");
    document.body.appendChild(host);
    root = createRoot(host);
  });

  afterEach(() => {
    act(() => root.unmount());
    host.remove();
    vi.useRealTimers();
    Object.defineProperty(document, "visibilityState", { value: "visible", configurable: true });
  });

  it("probes up to PROBE_LIMIT hosts immediately, repeats on interval, and ignores errors", async () => {
    let latest: Record<string, boolean> = {};
    function Probe({ list, enabled }: { list: HostView[]; enabled: boolean }) {
      latest = useHostProbe(list, enabled);
      return null;
    }

    const many = Array.from({ length: PROBE_LIMIT + 5 }, (_, i) => makeHost(`h-${String(i).padStart(3, "0")}`));
    hostsProbe
      .mockResolvedValueOnce([{ id: "h-000", online: true }])
      .mockRejectedValueOnce(new Error("offline"))
      .mockResolvedValueOnce([{ id: "h-000", online: false }]);

    await act(async () => {
      root.render(<Probe list={many} enabled />);
    });
    expect(hostsProbe).toHaveBeenCalledTimes(1);
    expect(hostsProbe.mock.calls[0][0]).toHaveLength(PROBE_LIMIT);
    expect(latest["h-000"]).toBe(true);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(PROBE_INTERVAL_MS);
    });
    expect(hostsProbe).toHaveBeenCalledTimes(2);
    expect(latest["h-000"]).toBe(true);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(PROBE_INTERVAL_MS);
    });
    expect(hostsProbe).toHaveBeenCalledTimes(3);
    expect(latest["h-000"]).toBe(false);
  });

  it("leaves serial hosts out of the probe", async () => {
    function Probe({ list }: { list: AnyHostView[] }) {
      useHostProbe(list, true);
      return null;
    }
    const serial = { id: "s-1", name: "console", baud_rate: 9600, serial_port: "COM3" } as SerialHostView;
    hostsProbe.mockResolvedValue([]);

    await act(async () => {
      root.render(<Probe list={[serial]} />);
    });
    expect(hostsProbe).not.toHaveBeenCalled();

    await act(async () => {
      root.render(<Probe list={[serial, makeHost("h1")]} />);
    });
    expect(hostsProbe.mock.calls).toEqual([[["h1"]]]);
  });

  it("does not probe when disabled, paused, empty, or hidden and resumes on visibilitychange", async () => {
    function Probe({ list, enabled, paused = false }: { list: HostView[]; enabled: boolean; paused?: boolean }) {
      useHostProbe(list, enabled, paused);
      return null;
    }

    await act(async () => {
      root.render(<Probe list={[makeHost("h1")]} enabled={false} />);
    });
    await act(async () => {
      root.render(<Probe list={[]} enabled />);
    });
    await act(async () => {
      root.render(<Probe list={[makeHost("h1")]} enabled paused />);
    });
    expect(hostsProbe).not.toHaveBeenCalled();

    Object.defineProperty(document, "visibilityState", { value: "hidden", configurable: true });
    await act(async () => {
      root.render(<Probe list={[makeHost("h1")]} enabled />);
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(PROBE_INTERVAL_MS * 2);
    });
    expect(hostsProbe).not.toHaveBeenCalled();

    hostsProbe.mockResolvedValue([{ id: "h1", online: true }]);
    Object.defineProperty(document, "visibilityState", { value: "visible", configurable: true });
    await act(async () => {
      document.dispatchEvent(new Event("visibilitychange"));
    });
    expect(hostsProbe).toHaveBeenCalledTimes(1);
  });

  it("does not overlap slow probes and prunes removed host ids", async () => {
    let latest: Record<string, boolean> = {};
    function Probe({ list, enabled }: { list: HostView[]; enabled: boolean }) {
      latest = useHostProbe(list, enabled);
      return null;
    }

    let resolveFirst!: (v: { id: string; online: boolean }[]) => void;
    hostsProbe.mockImplementationOnce(() => new Promise((r) => (resolveFirst = r)));

    await act(async () => {
      root.render(<Probe list={[makeHost("h1"), makeHost("h2")]} enabled />);
    });
    expect(hostsProbe).toHaveBeenCalledTimes(1);

    // Even after 2 intervals pass, a still-running probe does not overlap.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(PROBE_INTERVAL_MS * 2);
    });
    expect(hostsProbe).toHaveBeenCalledTimes(1);

    await act(async () => {
      resolveFirst([
        { id: "h1", online: true },
        { id: "h2", online: false },
      ]);
    });
    expect(latest).toEqual({ h1: true, h2: false });

    // Removing h2 prunes it from probe state on the next probe.
    hostsProbe.mockResolvedValueOnce([{ id: "h1", online: true }]);
    await act(async () => {
      root.render(<Probe list={[makeHost("h1")]} enabled />);
    });
    expect(latest).toEqual({ h1: true });
    expect("h2" in latest).toBe(false);
  });

  it("keeps cached dots while paused and across a remount, and clears them when disabled or locked", async () => {
    let latest: Record<string, boolean> = {};
    function Probe({ list, enabled, paused }: { list: HostView[]; enabled: boolean; paused: boolean }) {
      latest = useHostProbe(list, enabled, paused);
      return null;
    }

    hostsProbe.mockResolvedValueOnce([{ id: "h1", online: true }]);
    await act(async () => {
      root.render(<Probe list={[makeHost("h1")]} enabled paused={false} />);
    });
    expect(hostsProbe).toHaveBeenCalledTimes(1);
    expect(latest).toEqual({ h1: true });

    // Dashboard mode pauses probing without flashing the dots back to empty.
    await act(async () => {
      root.render(<Probe list={[makeHost("h1")]} enabled paused />);
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(PROBE_INTERVAL_MS * 2);
    });
    expect(hostsProbe).toHaveBeenCalledTimes(1);
    expect(latest).toEqual({ h1: true });

    // Leaving Home unmounts the page; coming back shows the dots while the refresh is in flight.
    act(() => root.unmount());
    root = createRoot(host);
    latest = {};
    let resolveRefresh!: (v: { id: string; online: boolean }[]) => void;
    hostsProbe.mockImplementationOnce(() => new Promise((r) => (resolveRefresh = r)));
    await act(async () => {
      root.render(<Probe list={[makeHost("h1")]} enabled paused={false} />);
    });
    expect(hostsProbe).toHaveBeenCalledTimes(2);
    expect(latest).toEqual({ h1: true });

    await act(async () => {
      resolveRefresh([{ id: "h1", online: false }]);
    });
    expect(latest).toEqual({ h1: false });

    // Turning probing off hides and drops the dots, even with the page gone (Settings over a terminal tab).
    act(() => root.unmount());
    root = createRoot(host);
    await act(async () => {
      useApp.setState({ prefs: { ...useApp.getState().prefs, host_probe: false } });
    });
    expect(useProbeStatus.getState().online).toEqual({});
    await act(async () => {
      root.render(<Probe list={[makeHost("h1")]} enabled={false} paused={false} />);
    });
    expect(latest).toEqual({});
    await act(async () => {
      useApp.setState({ prefs: { ...useApp.getState().prefs, host_probe: true } });
    });

    // Locking the vault drops them too, so none from before come back after unlocking.
    hostsProbe.mockResolvedValueOnce([{ id: "h1", online: true }]);
    await act(async () => {
      root.render(<Probe list={[makeHost("h1")]} enabled paused={false} />);
    });
    expect(latest).toEqual({ h1: true });
    await act(async () => {
      useApp.setState({ phase: "locked" });
    });
    expect(useProbeStatus.getState().online).toEqual({});
  });

  it("shows no cached dot for a host whose address changed until it is probed again", async () => {
    let latest: Record<string, boolean> = {};
    function Probe({ list }: { list: HostView[] }) {
      latest = useHostProbe(list, true);
      return null;
    }

    const before = makeHost("h1");
    useVaultData.setState({ hosts: [before], telnetHosts: [] });
    hostsProbe.mockResolvedValueOnce([{ id: "h1", online: true }]);
    await act(async () => {
      root.render(<Probe list={[before]} />);
    });
    expect(latest).toEqual({ h1: true });

    const moved = { ...before, address: "10.0.0.99" };
    useVaultData.setState({ hosts: [moved], telnetHosts: [] });
    let resolveProbe!: (v: { id: string; online: boolean }[]) => void;
    hostsProbe.mockImplementationOnce(() => new Promise((r) => (resolveProbe = r)));
    await act(async () => {
      root.render(<Probe list={[moved]} />);
    });
    // The new address is probed at once, and the old address's result isn't shown for it meanwhile.
    expect(hostsProbe).toHaveBeenCalledTimes(2);
    expect(latest).toEqual({});

    await act(async () => {
      resolveProbe([{ id: "h1", online: false }]);
    });
    expect(latest).toEqual({ h1: false });
    expect(Object.keys(useProbeStatus.getState().online)).toHaveLength(1);
  });

  it("shows no cached dot once the proxy a probe goes through changes, and keeps the others", async () => {
    let latest: Record<string, boolean> = {};
    function Probe({ list }: { list: HostView[] }) {
      latest = useHostProbe(list, true);
      return null;
    }
    const proxy = (updated_at: number) => ({ id: "p1", address: "10.9.9.9", port: 1080, updated_at }) as ProxyView;

    const direct = { ...makeHost("direct"), proxy_mode: "direct" as const };
    const viaDefault = makeHost("default");
    const viaJump = { ...makeHost("child"), proxy_mode: "direct" as const, jump_host_id: "default" };
    const viaProxy = { ...makeHost("named"), proxy_mode: "proxy" as const, proxy_id: "p1" };
    const list = [direct, viaDefault, viaJump, viaProxy];
    const all = { direct: true, default: true, child: true, named: true };
    useVaultData.setState({ hosts: list, telnetHosts: [], proxies: [proxy(1)] });
    hostsProbe.mockImplementation(async (ids: string[]) => ids.map((id) => ({ id, online: true })));
    await act(async () => {
      root.render(<Probe list={list} />);
    });
    expect(latest).toEqual(all);

    // A new device default reroutes the hosts on it, and those behind a jump host on it.
    let resolveProbe!: (v: { id: string; online: boolean }[]) => void;
    hostsProbe.mockImplementationOnce(() => new Promise((r) => (resolveProbe = r)));
    await act(async () => {
      useApp.setState({ prefs: { ...useApp.getState().prefs, default_proxy_id: "p1" } });
    });
    expect(latest).toEqual({ direct: true, named: true });
    await act(async () => {
      resolveProbe(list.map((h) => ({ id: h.id, online: h.id !== "child" })));
    });
    expect(latest).toEqual({ ...all, child: false });

    // Editing that proxy reroutes every host that goes through it.
    hostsProbe.mockImplementationOnce(() => new Promise((r) => (resolveProbe = r)));
    await act(async () => {
      useVaultData.setState({ proxies: [proxy(2)] });
    });
    expect(latest).toEqual({ direct: true });
    await act(async () => {
      resolveProbe(list.map((h) => ({ id: h.id, online: true })));
    });
    expect(latest).toEqual(all);
    expect(Object.keys(useProbeStatus.getState().online)).toHaveLength(4);
  });

  it("probes a new device default only once it is saved, since the backend reads it from disk", async () => {
    function Probe({ list }: { list: HostView[] }) {
      useHostProbe(list, true);
      return null;
    }
    const host = makeHost("h1");
    useVaultData.setState({
      hosts: [host],
      telnetHosts: [],
      proxies: [{ id: "p1", address: "10.9.9.9", port: 1080, updated_at: 1 } as ProxyView],
    });
    hostsProbe.mockImplementation(async (ids: string[]) => ids.map((id) => ({ id, online: true })));
    await act(async () => {
      root.render(<Probe list={[host]} />);
    });
    expect(hostsProbe).toHaveBeenCalledTimes(1);

    let finishSave!: () => void;
    prefsSave.mockImplementationOnce(() => new Promise<void>((r) => (finishSave = r)));
    let saving!: Promise<void>;
    await act(async () => {
      saving = useApp.getState().setPrefs({ ...useApp.getState().prefs, default_proxy_id: "p1" });
    });
    expect(hostsProbe).toHaveBeenCalledTimes(1);

    await act(async () => {
      finishSave();
      await saving;
    });
    expect(hostsProbe).toHaveBeenCalledTimes(2);
  });

  it("keeps cached dots for hosts outside the active group filter and prunes only deleted vault hosts", async () => {
    let latest: Record<string, boolean> = {};
    function Probe({ list, enabled }: { list: HostView[]; enabled: boolean }) {
      latest = useHostProbe(list, enabled);
      return null;
    }

    const h1 = makeHost("h1");
    const h2 = makeHost("h2");
    useVaultData.setState({ hosts: [h1, h2], telnetHosts: [] });

    hostsProbe.mockResolvedValueOnce([
      { id: "h1", online: true },
      { id: "h2", online: true },
    ]);
    await act(async () => {
      root.render(<Probe list={[h1, h2]} enabled />);
    });
    expect(latest).toEqual({ h1: true, h2: true });

    // Switching to a group containing only h1 must keep h2's cached dot.
    hostsProbe.mockResolvedValueOnce([{ id: "h1", online: true }]);
    await act(async () => {
      root.render(<Probe list={[h1]} enabled />);
    });
    expect(latest).toEqual({ h1: true, h2: true });

    // Switching to an empty group must also keep cached dots.
    await act(async () => {
      root.render(<Probe list={[]} enabled />);
    });
    expect(latest).toEqual({ h1: true, h2: true });

    // Deleting h2 from the vault prunes it on the next probe.
    useVaultData.setState({ hosts: [h1], telnetHosts: [] });
    hostsProbe.mockResolvedValueOnce([{ id: "h1", online: true }]);
    await act(async () => {
      root.render(<Probe list={[h1]} enabled />);
    });
    expect(latest).toEqual({ h1: true });
    expect("h2" in latest).toBe(false);
  });
});
