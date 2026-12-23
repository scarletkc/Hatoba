import type { AiProtocol } from "@/ipc/types";

export interface ProviderTemplate {
  /** Also the provider's name in the form. Not translated. */
  label: string;
  /** The menu separates the groups with a line. */
  group: "api" | "subscription" | "local";
  /** For a vendor with a site for China and one for elsewhere, whose accounts and keys work on their own site only. */
  region?: "international" | "china";
  protocol: AiProtocol;
  baseUrl: string;
  /** Where the vendor's keys are created; a local server needs none. */
  keyUrl?: string;
}

/*
 * They ship with the app and only fill in the add dialog, so a provider added from one is an ordinary provider and
 * nothing records the template. Models are left to Fetch Models, since a list here would go out of date. Which services
 * get one: docs/ai-assistant.md §13.2.
 */
export const PROVIDER_TEMPLATES: readonly ProviderTemplate[] = [
  {
    label: "Anthropic",
    group: "api",
    protocol: "anthropic",
    baseUrl: "https://api.anthropic.com",
    keyUrl: "https://platform.claude.com/settings/keys",
  },
  {
    label: "OpenAI",
    group: "api",
    protocol: "responses",
    baseUrl: "https://api.openai.com/v1",
    keyUrl: "https://platform.openai.com/api-keys",
  },
  {
    label: "Google Gemini",
    group: "api",
    protocol: "chat_completions",
    baseUrl: "https://generativelanguage.googleapis.com/v1beta/openai",
    keyUrl: "https://aistudio.google.com/apikey",
  },
  {
    label: "SpaceXSI",
    group: "api",
    protocol: "responses",
    baseUrl: "https://api.grok.com/v1",
    keyUrl: "https://console.x.ai/team/default/api-keys",
  },
  {
    label: "OpenRouter",
    group: "api",
    protocol: "chat_completions",
    baseUrl: "https://openrouter.ai/api/v1",
    keyUrl: "https://openrouter.ai/settings/keys",
  },
  {
    label: "DeepSeek",
    group: "api",
    protocol: "chat_completions",
    baseUrl: "https://api.deepseek.com",
    keyUrl: "https://platform.deepseek.com/api_keys",
  },
  {
    label: "Mistral AI",
    group: "api",
    protocol: "chat_completions",
    baseUrl: "https://api.mistral.ai/v1",
    keyUrl: "https://console.mistral.ai/api-keys",
  },
  {
    label: "Z.ai",
    group: "api",
    region: "international",
    protocol: "chat_completions",
    baseUrl: "https://api.z.ai/api/paas/v4",
    keyUrl: "https://z.ai/manage-apikey/apikey-list",
  },
  {
    label: "Zhipu AI",
    group: "api",
    region: "china",
    protocol: "chat_completions",
    baseUrl: "https://open.bigmodel.cn/api/paas/v4",
    keyUrl: "https://bigmodel.cn/usercenter/proj-mgmt/apikeys",
  },
  {
    label: "Moonshot AI",
    group: "api",
    region: "international",
    protocol: "chat_completions",
    baseUrl: "https://api.moonshot.ai/v1",
    keyUrl: "https://platform.kimi.ai/console/api-keys",
  },
  {
    label: "Moonshot AI",
    group: "api",
    region: "china",
    protocol: "chat_completions",
    baseUrl: "https://api.moonshot.cn/v1",
    keyUrl: "https://platform.kimi.com/console/api-keys",
  },
  // Model Studio's keys work only in the region they are from: these addresses and key pages are Singapore's and
  // Beijing's. Alibaba recommends each workspace's own address, which a template can't know.
  {
    label: "Alibaba Cloud",
    group: "api",
    region: "international",
    protocol: "chat_completions",
    baseUrl: "https://dashscope-intl.aliyuncs.com/compatible-mode/v1",
    keyUrl: "https://modelstudio.console.alibabacloud.com/ap-southeast-1/settings/api-key",
  },
  {
    label: "Alibaba Cloud",
    group: "api",
    region: "china",
    protocol: "chat_completions",
    baseUrl: "https://dashscope.aliyuncs.com/compatible-mode/v1",
    keyUrl: "https://bailian.console.aliyun.com/cn-beijing/settings/api-key",
  },
  {
    label: "Kimi Code",
    group: "subscription",
    region: "international",
    protocol: "chat_completions",
    baseUrl: "https://api.kimi.ai/coding/v1",
    keyUrl: "https://www.kimi.ai/code/console",
  },
  {
    label: "Kimi Code",
    group: "subscription",
    region: "china",
    protocol: "chat_completions",
    baseUrl: "https://api.kimi.com/coding/v1",
    keyUrl: "https://www.kimi.com/code/console",
  },
  {
    label: "Ollama",
    group: "local",
    protocol: "chat_completions",
    baseUrl: "http://localhost:11434/v1",
  },
  {
    label: "LM Studio",
    group: "local",
    protocol: "chat_completions",
    baseUrl: "http://localhost:1234/v1",
  },
];
