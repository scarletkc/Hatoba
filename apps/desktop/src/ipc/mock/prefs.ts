import { DEFAULT_PREFS } from "@/app/defaultPrefs";
import type { LocalPrefs } from "../types";

type ChoicePref =
  | "language"
  | "appearance"
  | "density"
  | "reduce_motion"
  | "ai_permission_mode"
  | "hosts_view"
  | "hosts_sort"
  | "close_action";

/** The values this build knows for each pref that is one of a set; the record keys keep them complete. */
const CHOICES: { [K in ChoicePref]: Record<LocalPrefs[K], true> } = {
  language: { system: true, "zh-CN": true, "zh-TW": true, en: true, ja: true },
  appearance: { system: true, light: true, dark: true },
  density: { regular: true, compact: true },
  reduce_motion: { system: true, on: true, off: true },
  ai_permission_mode: { manual: true, auto: true, bypass: true },
  hosts_view: { list: true, cards: true },
  hosts_sort: {
    recent: true,
    name: true,
    address: true,
    custom: true,
    status: true,
    cpu: true,
    memory: true,
    disk: true,
    network: true,
    uptime: true,
  },
  close_action: { ask: true, tray: true, quit: true },
};

function fits(key: keyof LocalPrefs, value: unknown): boolean {
  if (Object.hasOwn(CHOICES, key)) return typeof value === "string" && Object.hasOwn(CHOICES[key as ChoicePref], value);
  if (key === "default_proxy_id" || key === "app_proxy_id" || key === "local_shell" || key === "sftp_editor")
    return value === null || typeof value === "string";
  if (key === "dashboard_hidden_columns") return Array.isArray(value) && value.every((v) => typeof v === "string");
  const fallback = DEFAULT_PREFS[key];
  // Rust stores the numbers as u32.
  if (typeof fallback === "number")
    return typeof value === "number" && Number.isInteger(value) && value >= 0 && value <= 0xffff_ffff;
  return typeof value === typeof fallback;
}

/**
 * Dev servers on the same port share their localStorage, so a build of another branch may have
 * stored a value this one does not know, such as a permission mode it lacks, which new
 * conversations would then start in. A browser that denies storage throws from `read`.
 */
export function readStoredPrefs(read: () => string | null): LocalPrefs {
  let stored: unknown = null;
  try {
    stored = JSON.parse(read() ?? "null");
  } catch {
    // Unreadable prefs are all defaults.
  }
  const prefs: Record<string, unknown> = { ...DEFAULT_PREFS };
  if (stored && typeof stored === "object") {
    for (const [key, value] of Object.entries(stored)) {
      if (Object.hasOwn(DEFAULT_PREFS, key) && fits(key as keyof LocalPrefs, value)) prefs[key] = value;
    }
  }
  return prefs as unknown as LocalPrefs;
}
