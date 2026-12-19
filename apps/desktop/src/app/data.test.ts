import { describe, expect, it, vi } from "vitest";
import type { HostView } from "@/ipc/types";

const backend = vi.hoisted(() => ({ pending: [] as ((hosts: HostView[]) => void)[] }));

vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: {
    hosts_list: () => new Promise<HostView[]>((resolve) => backend.pending.push(resolve)),
    workspace_snapshot: () =>
      new Promise<HostView[]>((resolve) => backend.pending.push(resolve)).then((hosts) => ({
        hosts,
        telnet_hosts: [],
        serial_hosts: [],
        groups: [],
        tags: [],
        keys: [],
        proxies: [],
        snippets: [],
      })),
    groups_list: async () => [],
    tags_list: async () => [],
    keys_list: async () => [],
    proxies_list: async () => [],
    telnet_hosts_list: async () => [],
    serial_hosts_list: async () => [],
  },
}));

const { useVaultData } = await import("./data");
const { useApp } = await import("./store");

const host = (id: string) => ({ id }) as HostView;

describe("reloadHosts", () => {
  it("applies the hosts it reads", async () => {
    const done = useVaultData.getState().reloadHosts();
    backend.pending.shift()!([host("a")]);
    await done;
    expect(useVaultData.getState().hosts.map((h) => h.id)).toEqual(["a"]);
  });

  it("drops a result that arrives after the vault data was cleared", async () => {
    const done = useVaultData.getState().reloadHosts();
    useVaultData.getState().clear();
    backend.pending.shift()!([host("a")]);
    await done;
    expect(useVaultData.getState().hosts).toEqual([]);
  });

  it("drops a result that a full reload started after it supersedes", async () => {
    const stale = useVaultData.getState().reloadHosts();
    const full = useVaultData.getState().reload();
    const [first, second] = backend.pending.splice(0);
    second([host("fresh")]);
    await full;
    first([host("stale")]);
    await stale;
    expect(useVaultData.getState().hosts.map((h) => h.id)).toEqual(["fresh"]);
  });
});

describe("reload", () => {
  const settle = async (hosts: HostView[]) => {
    for (let i = 0; i < 10 && backend.pending.length === 0; i++) await Promise.resolve();
    backend.pending.shift()!(hosts);
  };

  it("reads once more for reloads asked during a read, however many", async () => {
    useVaultData.getState().clear();
    const first = useVaultData.getState().reload();
    const second = useVaultData.getState().reload();
    const third = useVaultData.getState().reload();
    expect(second).toBe(first);
    expect(third).toBe(first);
    await settle([host("old")]);
    await settle([host("new")]);
    await first;
    expect(backend.pending).toEqual([]);
    expect(useVaultData.getState().hosts.map((h) => h.id)).toEqual(["new"]);
  });

  it("drops a read the vault data was cleared during, unless a reload asked again", async () => {
    useVaultData.getState().clear();
    const dropped = useVaultData.getState().reload();
    useVaultData.getState().clear();
    await settle([host("before-lock")]);
    await dropped;
    expect(useVaultData.getState().loaded).toBe(false);

    const read = useVaultData.getState().reload();
    useVaultData.getState().clear();
    void useVaultData.getState().reload();
    await settle([host("before-lock")]);
    await settle([host("after-unlock")]);
    await read;
    expect(useVaultData.getState().hosts.map((h) => h.id)).toEqual(["after-unlock"]);
  });

  it("forgets the snippets when the vault locks, also those of a read under way, and keeps the hosts", async () => {
    useApp.setState({ phase: "unlocked" });
    const snippet = { id: "s", name: "Disk", command: "df -h", tags: [] };
    useVaultData.setState({ hosts: [host("a")], snippets: [snippet] });
    const late = useVaultData.getState().reload();
    useApp.setState({ phase: "locked" });
    expect(useVaultData.getState().snippets).toEqual([]);
    await settle([host("late")]);
    await late;
    expect(useVaultData.getState().hosts.map((h) => h.id)).toEqual(["a"]);
  });

  it("keeps the objects and the list of items that did not change", async () => {
    useVaultData.getState().clear();
    const first = useVaultData.getState().reload();
    await settle([
      { id: "a", name: "one" },
      { id: "b", name: "two" },
    ] as HostView[]);
    await first;
    const before = useVaultData.getState();

    const same = useVaultData.getState().reload();
    await settle([
      { id: "a", name: "one" },
      { id: "b", name: "two" },
    ] as HostView[]);
    await same;
    expect(useVaultData.getState().hosts).toBe(before.hosts);
    expect(useVaultData.getState().groups).toBe(before.groups);
    expect(useVaultData.getState().tags).toBe(before.tags);

    const renamed = useVaultData.getState().reload();
    await settle([
      { id: "a", name: "one" },
      { id: "b", name: "renamed" },
    ] as HostView[]);
    await renamed;
    const after = useVaultData.getState().hosts;
    expect(after).not.toBe(before.hosts);
    expect(after[0]).toBe(before.hosts[0]);
    expect(after[1].name).toBe("renamed");
  });
});
