import { create } from "zustand";
import type { TabSource } from "@/app/tabs";
import { api } from "@/ipc/api";
import type { AiAllowance } from "@/ipc/types";
import { formatTarget, formatTelnetTarget } from "@/session/quickConnect";
import { recordedTarget } from "@/lib/ai/place";
import type { HostRef } from "../tools";

/**
 * Approvals are kept on the device, so it names this computer, and a quick-connect target always has a user
 * and a port, so it is never one.
 */
export const LOCAL_TARGET = "local";

export function hostRefOf(source: TabSource): HostRef {
  if (source.local) return { host_id: null, target: LOCAL_TARGET };
  if (source.serial) return { host_id: source.serial.hostId, target: null };
  if (source.telnet)
    return source.telnet.hostId !== null
      ? { host_id: source.telnet.hostId, target: null }
      : { host_id: null, target: `telnet:${formatTelnetTarget(source.telnet).toLowerCase()}` };
  return source.hostId !== null
    ? { host_id: source.hostId, target: null }
    : { host_id: null, target: formatTarget(recordedTarget(source.target)) };
}

export const useAllowances = create<{ list: AiAllowance[] | null }>(() => ({ list: null }));

/** Bumped by the lock, so a read that was on its way then stores nothing. */
let generation = 0;
let loading: Promise<AiAllowance[]> | null = null;

export function savedAllowances(): Promise<AiAllowance[]> {
  const list = useAllowances.getState().list;
  if (list) return Promise.resolve(list);
  if (!loading) {
    const gen = generation;
    loading = Promise.resolve()
      .then(() => api.ai_allowances_list())
      .then((read) => {
        if (gen === generation) useAllowances.setState({ list: read });
        return read;
      })
      .finally(() => {
        loading = null;
      });
  }
  return loading;
}

export async function addAllowances(list: AiAllowance[]) {
  for (const a of list) {
    const gen = generation;
    const next = await api.ai_allowance_add(a);
    if (gen === generation) useAllowances.setState({ list: next });
  }
}

export async function removeAllowance(a: AiAllowance) {
  const gen = generation;
  const next = await api.ai_allowance_remove(a);
  if (gen === generation) useAllowances.setState({ list: next });
}

/** The lock: what was read goes, since it names hosts. */
export function resetAllowances() {
  generation++;
  loading = null;
  useAllowances.setState({ list: null });
}
