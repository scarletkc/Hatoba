import type { AppInfo } from "@/ipc/types";

export const REPO_URL = "https://github.com/scarletkc/Hatoba";
export const PRIVACY_URL = `${REPO_URL}/blob/main/PRIVACY.md`;
export const USAGE_CLIENT_URL = `${REPO_URL}/blob/main/apps/desktop/src-tauri/src/telemetry.rs`;
export const USAGE_SERVER_URL = `${REPO_URL}/tree/main/workers/telemetry`;
export const WEBSITE_URL = "https://hatoba.fog.moe";

const OS_NAMES: Partial<Record<AppInfo["platform"], string>> = { windows: "Windows", macos: "macOS", linux: "Linux" };

/** Filled in through the field ids of `.github/ISSUE_TEMPLATE/bug_report.yml`. */
export function bugReportUrl(info: Pick<AppInfo, "version" | "platform">): string {
  const query = new URLSearchParams({ template: "bug_report.yml", version: info.version });
  const os = OS_NAMES[info.platform];
  if (os) query.set("os", os);
  return `${REPO_URL}/issues/new?${query}`;
}
