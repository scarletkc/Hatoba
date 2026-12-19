import { create } from "zustand";
import { api } from "@/ipc/api";
import type { UpgradeNotice } from "@/ipc/types";

interface UpgradeNoticeState {
  /** Undefined until the backend has answered. */
  notice: UpgradeNotice | null | undefined;
  /** The backend answers once per version, so ask only where the notice can show. */
  load(): Promise<void>;
  close(): void;
}

let loading: Promise<void> | null = null;

export const useUpgradeNotice = create<UpgradeNoticeState>((set) => ({
  notice: undefined,
  load: () => {
    loading ??= api.update_take_upgrade().then(
      (notice) => set({ notice }),
      (e: unknown) => {
        console.warn("upgrade not announced", e);
        set({ notice: null });
      },
    );
    return loading;
  },
  close: () => set({ notice: null }),
}));
