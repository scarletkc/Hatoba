import { create } from "zustand";
import { tabHostId, type SessionTab, type TabStatus } from "@/app/tabs";
import { api } from "@/ipc/api";
import type { AppError, ConnectionsEvent, HostConnectionView, RunningForwardView } from "@/ipc/types";

const useStore = create<ConnectionsEvent>(() => ({ version: -1, connections: [] }));

/** A list read before an event never replaces it. */
function apply(list: ConnectionsEvent) {
  if (list.version >= useStore.getState().version) useStore.setState(list);
}

let started = false;

/** Wired once and never removed, like the terminal's listeners. */
export function startConnectionListeners() {
  if (started) return;
  started = true;
  void api.listen("ssh://connections", apply);
  void api
    .connections_list()
    .then(apply)
    .catch(() => {});
}

export const getConnections = (): HostConnectionView[] => useStore.getState().connections;

export function useConnections(): HostConnectionView[] {
  return useStore((s) => s.connections);
}

export function useHostConnection(hostId: string | null): HostConnectionView | undefined {
  return useStore((s) => (hostId ? s.connections.find((x) => x.host_id === hostId) : undefined));
}

export const hostConnected = (hostId: string): boolean => getConnections().some((x) => x.host_id === hostId);

const WINS: readonly TabStatus[] = ["disconnected", "failed", "connecting", "connected"];

/** Of a host's several tabs the best status counts, and a connection that only carries port forwards counts too. */
export function hostStatuses(
  tabs: readonly SessionTab[],
  connections: readonly HostConnectionView[],
): Map<string, TabStatus> {
  const statuses = new Map<string, TabStatus>(connections.map((c) => [c.host_id, "connected"]));
  for (const tab of tabs) {
    const id = tabHostId(tab);
    if (!id) continue;
    const other = statuses.get(id);
    if (!other || WINS.indexOf(tab.status) > WINS.indexOf(other)) statuses.set(id, tab.status);
  }
  return statuses;
}

/** An edit to its rule applies at its next start. */
export function runningForward(conn: HostConnectionView | undefined, forwardId: string): RunningForwardView | null {
  return conn?.forwards.find((f) => f.forward_id === forwardId) ?? null;
}

export function forwardFailure(conn: HostConnectionView | undefined, forwardId: string): AppError | null {
  return conn?.failed.find((f) => f.forward_id === forwardId)?.error ?? null;
}
