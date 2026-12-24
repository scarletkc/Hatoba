import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ServerStatsView } from "@/ipc/types";

// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

// Every host row and card draws one icon, so its renders count the hosts that rendered.
const icons = vi.hoisted(() => ({ renders: 0 }));
vi.mock("@/lib/OsIcon", async (importActual) => {
  const actual = await importActual<typeof import("@/lib/OsIcon")>();
  return {
    ...actual,
    HostIcon: (props: Parameters<typeof actual.HostIcon>[0]) => {
      icons.renders++;
      return actual.HostIcon(props);
    },
  };
});
vi.mock("@/i18n", async (importActual) => {
  const actual = await importActual<typeof import("@/i18n")>();
  return { ...actual, formatRelative: vi.fn(actual.formatRelative) };
});
// Readings come only from the tests, so a tick is the one thing that changes. Every command is
// counted.
const calls = vi.hoisted(() => [] as string[]);
vi.mock("@/ipc/api", async (importActual) => {
  const actual = await importActual<typeof import("@/ipc/api")>();
  const watch = { dashboard_watch: async () => 1, dashboard_unwatch: async () => {} };
  return {
    ...actual,
    api: new Proxy(actual.api, {
      get: (target, prop) => {
        const value: unknown = Reflect.get(prop in watch ? watch : target, prop);
        if (typeof value !== "function") return value;
        return (...args: unknown[]) => {
          calls.push(String(prop));
          return (value as (...a: unknown[]) => unknown)(...args);
        };
      },
    }),
  };
});
vi.mock("@hatoba/ui", async (importActual) => {
  const actual = await importActual<typeof import("@hatoba/ui")>();
  return { ...actual, toast: vi.fn(actual.toast) };
});

const { t, formatRelative } = await import("@/i18n");
const { listHosts, useVaultData } = await import("@/app/data");
const { useApp } = await import("@/app/store");
const { clearReadouts, dispatchDashboardEvent } = await import("@/features/dashboard/readings");
const { ConfirmHost, toast } = await import("@hatoba/ui");
const { api } = await import("@/ipc/api");
const { HostsPage } = await import("./HostsPage");
const { useHostsUi } = await import("./ui");
const { PROBE_INTERVAL_MS } = await import("./useHostProbe");

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

// As the app does: a write's change event reads the vault again.
await api.listen("vault://changed", ({ scope }) => {
  if (scope === "all") void useVaultData.getState().reload();
});

let unmount: (() => void) | null = null;
beforeEach(async () => {
  await act(() => useVaultData.getState().reload());
  useHostsUi.setState({ selection: [] });
});
afterEach(() => {
  act(() => unmount?.());
  unmount = null;
});

function mount() {
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  act(() =>
    root.render(
      <>
        <HostsPage group={null} />
        <ConfirmHost />
      </>,
    ),
  );
  unmount = () => {
    root.unmount();
    host.remove();
  };
}

async function until<T>(find: () => T | null | undefined): Promise<T> {
  for (let i = 0; i < 200; i++) {
    const found = find();
    if (found) return found;
    await act(() => new Promise((r) => setTimeout(r, 10)));
  }
  throw new Error("not found in time");
}

const list = () => document.querySelector<HTMLElement>("[role=listbox]")!;
const rows = () => [...list().querySelectorAll<HTMLElement>("[role=option]")];
const ids = () => rows().map((r) => r.dataset.id!);
const selected = () =>
  rows()
    .filter((r) => r.getAttribute("aria-selected") === "true")
    .map((r) => r.dataset.id);
const row = (i: number) => rows()[i];
const menuItems = () => [...document.querySelectorAll("[role=menu] [role=menuitem]")].map((b) => b.textContent);
const button = (label: string) =>
  [...document.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent === label);

function click(el: Element, keys: MouseEventInit = {}) {
  act(() => void el.dispatchEvent(new MouseEvent("click", { bubbles: true, ...keys })));
}

function rightClick(el: Element) {
  act(() => void el.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true })));
}

describe("HostsPage selection", () => {
  beforeEach(mount);

  it("selects no host until one is clicked, and none again after a click beside the rows", () => {
    expect(rows().length).toBeGreaterThan(4);
    expect(selected()).toEqual([]);
    click(row(1));
    expect(selected()).toEqual([ids()[1]]);
    click(list());
    expect(selected()).toEqual([]);
  });

  it("picks several hosts with Ctrl and Shift", () => {
    const all = ids();
    click(row(0));
    click(row(2), { ctrlKey: true });
    expect(selected()).toEqual([all[0], all[2]]);
    click(row(4), { shiftKey: true });
    expect(selected()).toEqual([all[2], all[3], all[4]]);
    click(row(3), { ctrlKey: true });
    expect(selected()).toEqual([all[2], all[4]]);
  });

  it("selects every listed host with Ctrl+A, and none with Escape", () => {
    act(() => list().focus());
    act(() => void list().dispatchEvent(new KeyboardEvent("keydown", { key: "a", ctrlKey: true, bubbles: true })));
    expect(selected()).toEqual(ids());
    act(() => void list().dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })));
    expect(selected()).toEqual([]);
  });

  it("finds a host by the IPv6 address and port its row shows", async () => {
    const { hosts } = useVaultData.getState();
    act(() => useVaultData.setState({ hosts: hosts.map((h, i) => (i === 0 ? { ...h, address: "fe80::1" } : h)) }));
    const search = document.querySelector<HTMLInputElement>("input")!;
    act(() => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(search, "[fe80::1]:22");
      search.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await until(() => ids().length === 1 || null);
    expect(ids()).toEqual([hosts[0].id]);
    expect(row(0).textContent).toContain("[fe80::1]:22");
  });

  it("offers what applies to all of several selected hosts, and the full menu for one", () => {
    const all = ids();
    click(row(0));
    click(row(1), { ctrlKey: true });
    rightClick(row(1));
    expect(menuItems()).toHaveLength(3);
    expect(menuItems()).toContain(t("hosts.menu.connect"));
    expect(menuItems()).toContain(t("hosts.menu.delete"));
    expect(menuItems()).not.toContain(t("hosts.menu.edit"));
    expect(selected()).toEqual([all[0], all[1]]);

    click(document.body);
    rightClick(row(3));
    expect(selected()).toEqual([all[3]]);
    expect(menuItems()).toContain(t("hosts.menu.edit"));
  });

  it("deletes the selected hosts after one question", async () => {
    const all = ids();
    click(row(0));
    click(row(1), { shiftKey: true });
    rightClick(row(0));
    click(button(t("hosts.menu.delete"))!);
    await until(() => button(t("btn.delete")));
    expect(document.body.textContent).toContain(t("hosts.deleteManyTitle", { n: 2 }));
    click(button(t("btn.delete"))!);
    await until(() => !ids().includes(all[0]) || null);
    expect(ids()).toEqual(all.slice(2));
  });

  /** Waits until a write's reload has settled, then counts each command since `from`. */
  async function settle(from: number) {
    await act(() => new Promise((r) => setTimeout(r, 50)));
    const counts: Record<string, number> = {};
    for (const name of calls.slice(from)) counts[name] = (counts[name] ?? 0) + 1;
    return counts;
  }

  it("favorites SSH and Telnet hosts with one write and one read of the list", async () => {
    const ssh = useVaultData.getState().hosts.find((h) => !h.favorite)!;
    const telnet = useVaultData.getState().telnetHosts.find((h) => !h.favorite)!;
    click(rows().find((r) => r.dataset.id === ssh.id)!);
    click(
      rows().find((r) => r.dataset.id === telnet.id)!,
      { ctrlKey: true },
    );
    rightClick(rows().find((r) => r.dataset.id === ssh.id)!);
    const from = calls.length;
    click(button(t("hosts.menu.favorite"))!);
    await until(() => useVaultData.getState().hosts.find((h) => h.id === ssh.id)?.favorite || null);
    const counts = await settle(from);
    expect(useVaultData.getState().telnetHosts.find((h) => h.id === telnet.id)?.favorite).toBe(true);
    expect(counts).toMatchObject({ hosts_set_favorite: 1, workspace_snapshot: 1 });
  });

  it("keeps the hosts deleted before a failure, with one read of the list and the error shown", async () => {
    // Copies, so the hosts the clock tests read stay.
    const source = useVaultData.getState().hosts[0];
    const [kept, gone] = await act(async () => [
      await api.host_duplicate(source.id),
      await api.host_duplicate(source.id),
    ]);
    const [keptRow, goneRow] = await until(() => {
      const found = [kept.id, gone.id].map((id) => rows().find((r) => r.dataset.id === id));
      return found.every(Boolean) ? (found as HTMLElement[]) : null;
    });
    click(keptRow);
    click(goneRow, { ctrlKey: true });
    rightClick(keptRow);
    click(button(t("hosts.menu.delete"))!);
    await until(() => button(t("btn.delete")));
    // Deleted elsewhere meanwhile: the batch fails on it, after deleting the other.
    await act(() => api.hosts_delete([gone.id]));
    await until(() => !ids().includes(gone.id) || null);
    const all = ids();
    const from = calls.length;
    vi.mocked(toast).mockClear();
    click(button(t("btn.delete"))!);
    await until(() => !ids().includes(kept.id) || null);
    const counts = await settle(from);
    expect(ids()).toEqual(all.filter((id) => id !== kept.id));
    expect(counts).toMatchObject({ hosts_delete: 1, workspace_snapshot: 1 });
    expect(vi.mocked(toast)).toHaveBeenCalledWith(t("err.not_found"), "error");
    expect(vi.mocked(toast)).not.toHaveBeenCalledWith(t("hosts.deletedMany", { n: 2 }));
  });
});

describe("HostsPage clock", () => {
  const prefs = useApp.getState().prefs;
  beforeEach(() => {
    // A fixed midday clock, so no tick here crosses midnight and turns a time into "yesterday".
    const real = Date.now();
    const noon = new Date(real).setHours(12, 0, 0, 0);
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval", "Date"], now: noon });
    // Keep each host's last connection as far back from the clock as the sample data has it.
    const shift = <T extends { last_connected_at: number | null }>(h: T) =>
      h.last_connected_at === null ? h : { ...h, last_connected_at: h.last_connected_at + noon - real };
    const { hosts, telnetHosts, serialHosts } = useVaultData.getState();
    useVaultData.setState({
      hosts: hosts.map(shift),
      telnetHosts: telnetHosts.map(shift),
      serialHosts: serialHosts.map(shift),
    });
  });
  afterEach(() => {
    act(() => unmount?.());
    unmount = null;
    vi.useRealTimers();
    clearReadouts();
    useApp.setState({ prefs });
  });

  function show(patch: Partial<typeof prefs>) {
    useApp.setState({ prefs: { ...prefs, host_probe: false, ...patch } });
    mount();
  }

  /** How many hosts rendered during the tick, and how many of the listed hosts look different after it. */
  function tick(ms: number) {
    const before = rows().map((r) => r.outerHTML);
    icons.renders = 0;
    act(() => void vi.advanceTimersByTime(ms));
    const after = rows().map((r) => r.outerHTML);
    return { rendered: icons.renders, changed: before.filter((text, i) => text !== after[i]).length };
  }

  it("renders again only the rows whose last connection reads differently a minute later", () => {
    show({ hosts_view: "list", hosts_stats: false });
    const { rendered, changed } = tick(60_000);
    expect(changed).toBeGreaterThan(0);
    expect(changed).toBeLessThan(rows().length);
    expect(rendered).toBe(changed);
  });

  it("renders again only the cards whose last connection reads differently a minute later", () => {
    show({ hosts_view: "cards", hosts_stats: false });
    const { rendered, changed } = tick(60_000);
    expect(changed).toBeGreaterThan(0);
    expect(changed).toBeLessThan(rows().length);
    expect(rendered).toBe(changed);
  });

  it("works out each listed host's last connection once a tick in the list", () => {
    show({ hosts_view: "list", hosts_stats: false });
    const connected = listHosts().filter((h) => h.last_connected_at).length;
    vi.mocked(formatRelative).mockClear();
    tick(60_000);
    expect(vi.mocked(formatRelative)).toHaveBeenCalledTimes(connected);
  });

  it("renders again with resource usage only the rows whose readings turn old", async () => {
    show({ hosts_view: "list", hosts_stats: true });
    const stats: ServerStatsView = {
      cpu_percent: 10,
      cpus: 4,
      load: [0.5, 0.4, 0.3],
      mem_total: 8,
      mem_used: 2,
      swap_total: 0,
      swap_used: 0,
      net_rx_rate: 100,
      net_tx_rate: 50,
      net_interfaces: ["eth0"],
      disk_total: 100,
      disk_used: 40,
      disk_available: 55,
      uptime_secs: 3600,
      net_rx_total: 1000,
      net_tx_total: 500,
      mounts: [],
    };
    for (const h of useVaultData.getState().hosts) {
      dispatchDashboardEvent({ kind: "reading", host_id: h.id, os: null, tab: false });
      dispatchDashboardEvent({ kind: "stats", host_id: h.id, stats });
    }
    await act(() => new Promise((r) => setTimeout(r, 100)));

    // With a reading every 3 s, a reading shows as old once it is 17 s old.
    for (let i = 0; i < 3; i++) expect(tick(5000)).toEqual({ rendered: 0, changed: 0 });
    const old = tick(5000);
    expect(old.changed).toBeGreaterThan(0);
    expect(old.changed).toBeLessThan(rows().length);
    expect(old.rendered).toBe(old.changed);
    expect(tick(5000)).toEqual({ rendered: 0, changed: 0 });
  });
});

describe("HostsPage host probing", () => {
  const prefs = useApp.getState().prefs;
  const phase = useApp.getState().phase;

  beforeEach(() => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    useApp.setState({ phase: "unlocked" });
  });

  afterEach(() => {
    act(() => unmount?.());
    unmount = null;
    vi.useRealTimers();
    clearReadouts();
    useApp.setState({ prefs, phase });
  });

  function probeCallsSince(from: number) {
    return calls.slice(from).filter((name) => name === "hosts_probe").length;
  }

  it("does not probe hosts while Dashboard mode (resource usage) is active", async () => {
    const from = calls.length;
    useApp.setState({ prefs: { ...prefs, host_probe: true, hosts_stats: true, hosts_view: "list" } });
    mount();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(PROBE_INTERVAL_MS * 2);
    });
    expect(probeCallsSince(from)).toBe(0);

    await act(async () => {
      useApp.setState({ prefs: { ...prefs, host_probe: true, hosts_stats: true, hosts_view: "cards" } });
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(PROBE_INTERVAL_MS);
    });
    expect(probeCallsSince(from)).toBe(0);
  });

  it("probes outside Dashboard mode and stops or resumes as Dashboard mode toggles", async () => {
    const from = calls.length;
    useApp.setState({ prefs: { ...prefs, host_probe: true, hosts_stats: true } });
    mount();
    expect(probeCallsSince(from)).toBe(0);

    // Turning Dashboard mode off starts probing immediately and repeats on interval.
    await act(async () => {
      useApp.setState({ prefs: { ...prefs, host_probe: true, hosts_stats: false } });
    });
    expect(probeCallsSince(from)).toBe(1);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(PROBE_INTERVAL_MS + 300);
    });
    expect(probeCallsSince(from)).toBe(2);

    // Turning Dashboard mode back on clears the probe timer.
    await act(async () => {
      useApp.setState({ prefs: { ...prefs, host_probe: true, hosts_stats: true } });
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(PROBE_INTERVAL_MS * 2);
    });
    expect(probeCallsSince(from)).toBe(2);
  });
});

describe("HostsPage import", () => {
  it("keeps the dialog with what was left out when the first hosts replace the empty page", async () => {
    await act(() => api.hosts_delete(listHosts().map((h) => h.id)));
    await act(() => useVaultData.getState().reload());
    mount();
    expect(document.body.textContent).toContain(t("hosts.empty.title"));

    click(button(t("hosts.import"))!);
    click(button("PuTTY")!);
    const submit = await until(() => button(t("hosts.import.submit", { n: 3 })));
    const dialog = document.querySelector("[role=dialog]");
    click(submit);
    const done = await until(() => button(t("btn.done")));
    await until(() => ids().length === 3 || null);

    expect(document.body.textContent).not.toContain(t("hosts.empty.title"));
    expect(document.querySelector("[role=dialog]")).toBe(dialog);
    expect(dialog?.textContent).toContain("old-box");
    click(done);
    expect(document.querySelector("[role=dialog]")).toBeNull();
  });
});
