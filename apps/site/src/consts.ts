import { REPO } from "./lib/github.mjs";
import type { Platform } from "./lib/release";

export { REPO };
export const SITE_URL = "https://hatoba.fog.moe";
export const REPO_URL = `https://github.com/${REPO}`;
export const RELEASES_URL = `${REPO_URL}/releases`;
export const BUG_REPORT_URL = `${REPO_URL}/issues/new?template=bug_report.yml`;
export const SECURITY_URL = `${REPO_URL}/security/policy`;
export const PRIVACY_URL = `${REPO_URL}/blob/main/PRIVACY.md`;
export const CONTRIBUTING_URL = `${REPO_URL}/blob/main/CONTRIBUTING.md`;
export const LICENSE_URL = `${REPO_URL}/blob/main/LICENSE`;
export const SPONSOR_URL = "https://github.com/sponsors/scarletkc";
export const SECURITY_MODEL_URL = `${REPO_URL}/blob/main/docs/hatoba-spec.md#4-security-model-and-encryption`;
export const BUILD_FROM_SOURCE_URL = `${REPO_URL}/blob/main/docs/development.md#build`;
export const MICROSOFT_STORE_URL = "https://apps.microsoft.com/detail/xpdp4vzv2pqk0l";

/** Listed in this order on the download page, each with its text in `download.packages[id]`. */
export const PACKAGE_MANAGERS: Partial<Record<Platform, { id: string; commands: string[] }[]>> = {
  windows: [
    { id: "winget", commands: ["winget install ScarletKc.Hatoba"] },
    { id: "scoop", commands: ["scoop bucket add extras", "scoop install extras/hatoba"] },
  ],
  linux: [{ id: "aur", commands: ["yay -S hatoba-bin"] }],
};
