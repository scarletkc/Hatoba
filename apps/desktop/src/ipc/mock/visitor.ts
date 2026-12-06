import { detectLocale, LOCALES, type Locale } from "@/i18n";
import type { Platform } from "../types";

export const VISITOR = import.meta.env.MODE === "demo";

export const VISITOR_HOST = "prod-api-tokyo";

export function passedLocale(): Locale | null {
  const lang = new URLSearchParams(location.search).get("lang");
  return LOCALES.find((l) => l === lang) ?? null;
}

export function mockLocale(): Locale {
  return passedLocale() ?? detectLocale();
}

export function visitorPlatform(): Platform {
  const agent = navigator.userAgent;
  if (/Mac|iPhone|iPad/.test(agent)) return "macos";
  if (/Windows/.test(agent)) return "windows";
  if (/Linux|X11|CrOS/.test(agent)) return "linux";
  return "windows";
}
