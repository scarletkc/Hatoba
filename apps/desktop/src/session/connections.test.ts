import { describe, expect, it } from "vitest";
import type { SessionTab, TabSource, TabStatus } from "@/app/tabs";
import type { HostConnectionView } from "@/ipc/types";
import { hostStatuses } from "./connections";

const ssh = (hostId: string): TabSource => ({ hostId, target: null });
const telnet = (hostId: string): TabSource => ({ hostId: null, target: null, telnet: { hostId } });
const tab = (source: TabSource, status: TabStatus): SessionTab => ({
  ...source,
  id: `${status}-tab`,
  title: "",
  status,
  sessionId: null,
});
const connection = (host_id: string): HostConnectionView => ({ host_id, host_name: "", forwards: [], failed: [] });

describe("hostStatuses", () => {
  it.each([
    [["connected", "connecting", "failed", "disconnected"], "connected"],
    [["connecting", "failed", "disconnected"], "connecting"],
    [["failed", "disconnected"], "failed"],
    [["disconnected"], "disconnected"],
  ] as const)("takes the best of a host's tabs, in any order: %j", (open, status) => {
    for (const source of [ssh("h1"), telnet("h1")]) {
      const tabs = open.map((x) => tab(source, x));
      expect(hostStatuses(tabs, []).get("h1")).toBe(status);
      expect(hostStatuses(tabs.reverse(), []).get("h1")).toBe(status);
    }
  });

  it("takes a host whose connection only carries port forwards for connected", () => {
    const statuses = hostStatuses([tab(ssh("h1"), "failed")], [connection("h1"), connection("h2")]);
    expect([...statuses]).toEqual([
      ["h1", "connected"],
      ["h2", "connected"],
    ]);
  });
});
