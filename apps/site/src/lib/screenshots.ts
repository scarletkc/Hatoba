import type { ImageMetadata } from "astro";
import type { Locale } from "../i18n";

const english = import.meta.glob<{ default: ImageMetadata }>("../../../../docs/media/*.png", { eager: true });
const translated = import.meta.glob<{ default: ImageMetadata }>("../assets/screenshots/*/*.png", { eager: true });

const FOLDER: Record<Exclude<Locale, "en">, string> = { "zh-cn": "zh-CN", "zh-tw": "zh-TW", ja: "ja" };

export type Screenshot = "ai-assistant" | "ai-approval" | "dashboard" | "sync-deploy";

export function screenshot(locale: Locale, name: Screenshot): ImageMetadata {
  const image =
    locale === "en"
      ? english[`../../../../docs/media/${name}.png`]
      : translated[`../assets/screenshots/${FOLDER[locale]}/${name}.png`];
  if (!image)
    throw new Error(`There is no ${name}.png screenshot for ${locale}. Capture it with scripts/media/screenshots.py.`);
  return image.default;
}
