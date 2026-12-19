import { create } from "zustand";
import { api } from "@/ipc/api";
import type { UpgradeNotice } from "@/ipc/types";

interface UpgradeNoticeState {
  /** Undefined until the backend has answered. */
  notice: UpgradeNotice | null | undefined;
  /** The version that was to install on quit but didn't. Undefined until the backend has answered. */
  failed: string | null | undefined;
  /** The backend gives each answer once, so ask only where the cards can show. */
  load(): Promise<void>;
  close(): void;
  closeFailed(): void;
}

let loading: Promise<void> | null = null;

export const useUpgradeNotice = create<UpgradeNoticeState>((set) => ({
  notice: undefined,
  failed: undefined,
  load: () => {
    const none = (e: unknown) => {
      console.warn("update not announced", e);
      return null;
    };
    // Set together, so no card shows for a moment and then gives way.
    loading ??= Promise.all([api.update_take_upgrade().catch(none), api.update_take_failed().catch(none)]).then(
      ([notice, failed]) => set({ notice, failed }),
    );
    return loading;
  },
  close: () => set({ notice: null }),
  closeFailed: () => set({ failed: null }),
}));
