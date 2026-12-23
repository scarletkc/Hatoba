import type { AiProtocol } from "@/ipc/types";

export interface ProviderTemplate {
  /** Also the provider's name in the form. Not translated. */
  label: string;
  /** The menu separates the groups with a line. */
  group: "api" | "subscription" | "local";
  /** Tells apart the sites of a vendor whose accounts and keys work on one of them only. */
  site?: string;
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
    label: "xAI",
    group: "api",
    protocol: "responses",
    baseUrl: "https://api.x.ai/v1",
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
    protocol: "chat_completions",
    baseUrl: "https://api.z.ai/api/paas/v4",
    keyUrl: "https://z.ai/manage-apikey/apikey-list",
  },
  {
    label: "Zhipu AI",
    group: "api",
    protocol: "chat_completions",
    baseUrl: "https://open.bigmodel.cn/api/paas/v4",
    keyUrl: "https://bigmodel.cn/usercenter/proj-mgmt/apikeys",
  },
  {
    label: "Moonshot AI",
    group: "api",
    site: "moonshot.ai",
    protocol: "chat_completions",
    baseUrl: "https://api.moonshot.ai/v1",
    keyUrl: "https://platform.kimi.ai/console/api-keys",
  },
  {
    label: "Moonshot AI",
    group: "api",
    site: "moonshot.cn",
    protocol: "chat_completions",
    baseUrl: "https://api.moonshot.cn/v1",
    keyUrl: "https://platform.kimi.com/console/api-keys",
  },
  // MiniMax recommends its Anthropic format for agents. Keys of its subscription work at the same address.
  {
    label: "MiniMax",
    group: "api",
    site: "minimax.io",
    protocol: "anthropic",
    baseUrl: "https://api.minimax.io/anthropic",
    keyUrl: "https://platform.minimax.io/console/keys",
  },
  {
    label: "MiniMax",
    group: "api",
    site: "minimax.cn",
    protocol: "anthropic",
    baseUrl: "https://api.minimax.cn/anthropic",
    keyUrl: "https://platform.minimax.cn/console/keys",
  },
  // Model Studio also gives each workspace an address of its own, which a template can't know. These two work for all.
  {
    label: "Alibaba Cloud",
    group: "api",
    site: "alibabacloud.com",
    protocol: "chat_completions",
    baseUrl: "https://dashscope-intl.aliyuncs.com/compatible-mode/v1",
    keyUrl: "https://modelstudio.console.alibabacloud.com/ap-southeast-1/settings/api-key",
  },
  {
    label: "Alibaba Cloud",
    group: "api",
    site: "aliyun.com",
    protocol: "chat_completions",
    baseUrl: "https://dashscope.aliyuncs.com/compatible-mode/v1",
    keyUrl: "https://bailian.console.aliyun.com/cn-beijing/settings/api-key",
  },
  {
    label: "Kimi Code",
    group: "subscription",
    site: "kimi.ai",
    protocol: "chat_completions",
    baseUrl: "https://api.kimi.ai/coding/v1",
    keyUrl: "https://www.kimi.ai/code/console",
  },
  {
    label: "Kimi Code",
    group: "subscription",
    site: "kimi.com",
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
