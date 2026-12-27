import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { PROVIDER_TEMPLATES } from "@/features/settings/providerTemplates";
import { LOCALES, setLocale } from "@/i18n";
import { providerName, usageLocale } from "./telemetry";

const counted = JSON.parse(
  readFileSync(
    resolve(dirname(fileURLToPath(import.meta.url)), "../../../../workers/telemetry/src/values.json"),
    "utf8",
  ),
) as Record<string, string[]>;

describe("usage statistics", () => {
  it("name every template's provider, which the Worker counts", () => {
    const names = PROVIDER_TEMPLATES.map((x) => providerName({ base_url: x.baseUrl }));
    expect(names).not.toContain("other");
    expect(new Set([...names, "other"])).toEqual(new Set(counted.ai_providers));
  });

  it("name no other provider", () => {
    expect(providerName({ base_url: "https://llm.example.com/v1" })).toBe("other");
    expect(providerName({ base_url: "https://api.perplexity.ai" })).toBe("other");
    expect(providerName(undefined)).toBe("other");
  });

  it("give the system's language without its region", () => {
    setLocale("en");
    expect(usageLocale("ko-KR")).toEqual({ language: "en", system_language: "ko" });
    expect(usageLocale("zh-CN").system_language).toBe("zh-Hans");
    expect(usageLocale("zh-HK").system_language).toBe("zh-Hant");
  });

  it("come in languages that the Worker counts", () => {
    expect(new Set(counted.language)).toEqual(new Set(LOCALES));
  });
});
