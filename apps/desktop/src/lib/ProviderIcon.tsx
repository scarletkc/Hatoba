import { Icon } from "@hatoba/ui";
import { cx } from "./cx";
import s from "./ProviderIcon.module.css";

export type ProviderBrand =
  | "anthropic"
  | "openai"
  | "ollama"
  | "lmstudio"
  | "openrouter"
  | "deepseek"
  | "googlegemini"
  | "spacexsi"
  | "mistralai"
  | "moonshotai"
  | "kimi"
  | "zdotai"
  | "alibabacloud"
  | "perplexity"
  | "nvidia"
  | "cloudflare"
  | "github"
  | "baidu"
  | "vercel"
  | "poe";

const DOMAINS: [string, ProviderBrand][] = [
  ["anthropic.com", "anthropic"],
  ["openai.com", "openai"],
  ["chatgpt.com", "openai"],
  ["ollama.com", "ollama"],
  ["openrouter.ai", "openrouter"],
  ["deepseek.com", "deepseek"],
  ["generativelanguage.googleapis.com", "googlegemini"],
  ["grok.com", "spacexsi"],
  ["x.ai", "spacexsi"],
  ["mistral.ai", "mistralai"],
  ["moonshot.ai", "moonshotai"],
  ["moonshot.cn", "moonshotai"],
  ["kimi.com", "kimi"],
  ["kimi.ai", "kimi"],
  ["z.ai", "zdotai"],
  ["bigmodel.cn", "zdotai"],
  ["perplexity.ai", "perplexity"],
  ["nvidia.com", "nvidia"],
  ["cloudflare.com", "cloudflare"],
  ["github.ai", "github"],
  ["baidubce.com", "baidu"],
  ["vercel.sh", "vercel"],
  ["poe.com", "poe"],
];

const PORTS: Record<string, ProviderBrand> = { "11434": "ollama", "1234": "lmstudio" };

/** Null for anything else, such as a relay or a server that could be serving any model. */
export function providerBrand(p: { base_url: string; chatgpt?: unknown }): ProviderBrand | null {
  if (p.chatgpt) return "openai";
  let url: URL;
  try {
    url = new URL(p.base_url.trim());
  } catch {
    return null;
  }
  const host = url.hostname.toLowerCase().replace(/\.$/, "");
  for (const [domain, brand] of DOMAINS) if (host === domain || host.endsWith(`.${domain}`)) return brand;
  if (/^dashscope[a-z0-9-]*\.aliyuncs\.com$/.test(host)) return "alibabacloud";
  return PORTS[url.port] ?? null;
}

export function ProviderIcon({
  provider,
  className,
}: {
  provider: { base_url: string; chatgpt?: unknown };
  className?: string;
}) {
  const brand = providerBrand(provider);
  if (brand === "openai") return <Icon name="open-ai-logo" fill className={cx(s.glyph, s.openai, className)} />;
  if (brand) return <span className={cx(s.logo, s[brand], className)} />;
  return <Icon name="sparkle" className={cx(s.glyph, s.generic, className)} />;
}
