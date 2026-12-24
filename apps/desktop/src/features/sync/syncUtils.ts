import type { MessageKey, useT } from "@/i18n";
import { api } from "@/ipc/api";
import { errorMessage } from "@/app/errors";
import { useApp } from "@/app/store";
import type { AppError, DeviceView, SyncStatus } from "@/ipc/types";

export type T = ReturnType<typeof useT>;

export const STALE_DEVICE_MS = 14 * 86_400_000;

export async function refreshSyncStatus(): Promise<SyncStatus> {
  const status = await api.sync_status();
  useApp.getState().setSync(status);
  return status;
}

/** Why a request to Cloudflare failed, for a deployment and for direct D1. */
export function deployError(t: T, e: AppError): string {
  if (e.code === "sync_offline") return t("sync.dep.offline");
  if (e.code === "invalid_input" && e.field) return t(`sync.dep.invalid.${e.field}` as MessageKey);
  return errorMessage(t, e);
}

export function isStale(d: DeviceView, now = Date.now()): boolean {
  return !d.current && now - d.last_seen > STALE_DEVICE_MS;
}

export function deviceIcon(d: Pick<DeviceView, "name" | "platform">): string {
  if (/android|ios|ipad|iphone/i.test(d.platform)) return "device-mobile";
  if (/mini|desktop|imac|studio|tower|workstation|server|-ws\b|nas\b/i.test(d.name)) return "desktop";
  return "laptop";
}

export function countsLine(t: T, counts: NonNullable<SyncStatus["counts"]>): string {
  return [
    t("sync.count.hosts", { n: counts.hosts }),
    t("sync.count.keys", { n: counts.keys }),
    t("sync.count.groups", { n: counts.groups }),
  ].join(t("list.sep"));
}
