import { create } from "zustand";
import type { AppError } from "@/ipc/types";

export interface SessionInfo {
  latencyMs: number | null;
  error: AppError | null;
  errorAt: number | null;
  reason: string | null;
  attempts: number;
  sftpOpen: boolean;
  statsOn: boolean;
  findTick: number;
  suggestTick: number;
}

export const EMPTY_INFO: SessionInfo = {
  latencyMs: null,
  error: null,
  errorAt: null,
  reason: null,
  attempts: 0,
  sftpOpen: false,
  statsOn: false,
  findTick: 0,
  suggestTick: 0,
};

const useInfoStore = create<{ byTab: Record<string, SessionInfo> }>(() => ({ byTab: {} }));

export function patchInfo(tabId: string, patch: Partial<SessionInfo>) {
  useInfoStore.setState((s) => ({ byTab: { ...s.byTab, [tabId]: { ...(s.byTab[tabId] ?? EMPTY_INFO), ...patch } } }));
}

export function getInfo(tabId: string): SessionInfo {
  return useInfoStore.getState().byTab[tabId] ?? EMPTY_INFO;
}

export function clearInfo(tabId: string) {
  useInfoStore.setState((s) => {
    const { [tabId]: _gone, ...rest } = s.byTab;
    return { byTab: rest };
  });
}

export function useSessionInfo(tabId: string): SessionInfo {
  return useInfoStore((s) => s.byTab[tabId] ?? EMPTY_INFO);
}
