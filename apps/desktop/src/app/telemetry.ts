import { useEffect } from "react";
import { PROVIDER_TEMPLATES } from "@/features/settings/providerTemplates";
import { getLocale } from "@/i18n";
import { api } from "@/ipc/api";
import type { TelemetryLocale, UsedFeature } from "@/ipc/types";
import { useActivity } from "@/lib/activity";
import { providerBrand } from "@/lib/ProviderIcon";
import { prefsSaved, useApp } from "./store";

const RETRY_MS = 10 * 60_000;

const TEMPLATE_BRANDS = new Set(PROVIDER_TEMPLATES.map((x) => providerBrand({ base_url: x.baseUrl })));

/** Rust keeps it for the usage statistics, unless they are off. It never fails what the user did. */
export function used(feature: UsedFeature) {
  void quietly(() => api.telemetry_used(feature));
}

/** Only a service Hatoba has a template for goes by its name: any other could tell who the user works for. */
export function aiUsed(provider: { base_url: string; chatgpt?: unknown } | undefined) {
  void quietly(() => api.telemetry_ai_used(providerName(provider)));
}

export function providerName(provider: { base_url: string; chatgpt?: unknown } | undefined): string {
  const brand = provider ? providerBrand(provider) : null;
  return brand && TEMPLATE_BRANDS.has(brand) ? brand : "other";
}

async function quietly(send: () => Promise<unknown>) {
  try {
    await send();
  } catch {
    // Nothing the user could act on.
  }
}

export function usageLocale(system: string = navigator.languages[0] ?? navigator.language): TelemetryLocale {
  const { language, script } = new Intl.Locale(system).maximize();
  return {
    language: getLocale(),
    system_language: language === "zh" && script ? `zh-${script}` : language,
  };
}

function report() {
  void quietly(async () => {
    // Rust reads the preferences that the notice's button may still be saving.
    await prefsSaved();
    await api.telemetry_report(usageLocale());
  });
}

/** Sends the day's report while the window is in use. Rust skips it once one has gone out that day. */
export function useUsageReports(unlocked: boolean) {
  const on = useApp((st) => st.prefs.usage_statistics && st.prefs.usage_notice_seen);
  useActivity(unlocked && on, RETRY_MS, report);
  useEffect(() => {
    if (unlocked && on && document.hasFocus()) report();
  }, [unlocked, on]);
}
