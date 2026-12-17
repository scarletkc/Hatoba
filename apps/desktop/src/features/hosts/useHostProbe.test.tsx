import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { HostView } from "@/ipc/types";

const hostsProbe = vi.hoisted(() => vi.fn());
vi.mock("@/ipc/api", async (importActual) => {
  const actual = await importActual<typeof import("@/ipc/api")>();
  return {
    ...actual,
    api: new Proxy(actual.api, {
      get: (target, prop) => (prop === "hosts_probe" ? hostsProbe : Reflect.get(target, prop)),
    }),
  };
});

import { useVaultData } from "@/app/data";
import { useApp } from "@/app/store";
import { PROBE_INTERVAL_MS, PROBE_LIMIT, useHostProbe } from "./useHostProbe";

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
    useApp.setState({ phase: "unlocked" });
    useVaultData.setState({ hosts: [], telnetHosts: [] });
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

  it("does not probe when disabled, locked, empty, or hidden and resumes on visibilitychange", async () => {
    function Probe({ list, enabled }: { list: HostView[]; enabled: boolean }) {
      useHostProbe(list, enabled);
      return null;
    }

    await act(async () => {
      root.render(<Probe list={[makeHost("h1")]} enabled={false} />);
    });
    await act(async () => {
      root.render(<Probe list={[]} enabled />);
    });
    await act(async () => {
      useApp.setState({ phase: "locked" });
      root.render(<Probe list={[makeHost("h1")]} enabled />);
    });
    expect(hostsProbe).not.toHaveBeenCalled();

    Object.defineProperty(document, "visibilityState", { value: "hidden", configurable: true });
    await act(async () => {
      useApp.setState({ phase: "unlocked" });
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

  it("pauses probing without clearing cached dots when inactive, but clears when disabled or locked", async () => {
    let latest: Record<string, boolean> = {};
    function Probe({ list, enabled, active }: { list: HostView[]; enabled: boolean; active: boolean }) {
      latest = useHostProbe(list, enabled, active);
      return null;
    }

    hostsProbe.mockResolvedValueOnce([{ id: "h1", online: true }]);
    await act(async () => {
      root.render(<Probe list={[makeHost("h1")]} enabled active />);
    });
    expect(hostsProbe).toHaveBeenCalledTimes(1);
    expect(latest).toEqual({ h1: true });

    // Switching away from Home pauses probing without flashing cached status back to empty.
    await act(async () => {
      root.render(<Probe list={[makeHost("h1")]} enabled active={false} />);
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(PROBE_INTERVAL_MS * 2);
    });
    expect(hostsProbe).toHaveBeenCalledTimes(1);
    expect(latest).toEqual({ h1: true });

    // Returning to Home keeps cached dots while the refresh is still in flight.
    let resolveRefresh!: (v: { id: string; online: boolean }[]) => void;
    hostsProbe.mockImplementationOnce(() => new Promise((r) => (resolveRefresh = r)));
    await act(async () => {
      root.render(<Probe list={[makeHost("h1")]} enabled active />);
    });
    expect(hostsProbe).toHaveBeenCalledTimes(2);
    expect(latest).toEqual({ h1: true });

    await act(async () => {
      resolveRefresh([{ id: "h1", online: false }]);
    });
    expect(latest).toEqual({ h1: false });

    // Locking the vault clears cached status.
    await act(async () => {
      useApp.setState({ phase: "locked" });
    });
    expect(latest).toEqual({});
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
