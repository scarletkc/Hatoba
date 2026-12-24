import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { AiProviderView } from "@/ipc/types";
import type { ProviderTemplate } from "./providerTemplates";

// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
// The mock backend has a ChatGPT provider that is signed in on another device only.
history.replaceState(null, "", "/?ai=chatgptelsewhere");

const { t } = await import("@/i18n");
const { api } = await import("@/ipc/api");
const { ProviderDialog } = await import("./ProviderDialog");
const { PROVIDER_TEMPLATES } = await import("./providerTemplates");
// The dialog's first call loads the mock backend, which a busy test run can take seconds to transform.
await import("@/ipc/mock");

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let unmount: (() => void) | null = null;
afterEach(() => {
  act(() => unmount?.());
  unmount = null;
});

function render(
  provider: AiProviderView | null,
  onSaved: (saved: AiProviderView) => void = () => {},
  template?: ProviderTemplate,
) {
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  act(() =>
    root.render(<ProviderDialog provider={provider} template={template} onClose={() => {}} onSaved={onSaved} />),
  );
  unmount = () => {
    root.unmount();
    host.remove();
  };
}

function type(field: HTMLInputElement, text: string) {
  act(() => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set?.call(field, text);
    field.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

const byLabel = (label: string) => document.querySelector(`[aria-label="${label}"]`);
const protocol = () => byLabel(t("aiSettings.f.protocol"))?.textContent;
function pickProtocol(label: string) {
  act(() => (byLabel(t("aiSettings.f.protocol")) as HTMLButtonElement).click());
  const item = [...document.querySelectorAll<HTMLButtonElement>("[role=menuitemradio]")].find(
    (b) => b.textContent === label,
  );
  act(() => item?.click());
}
const button = (label: string) =>
  [...document.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent === label);
const shown = (text: string) => document.body.textContent?.includes(text) ?? false;

async function until(done: () => boolean) {
  const end = Date.now() + 10_000;
  while (!done() && Date.now() < end) await act(() => new Promise((r) => setTimeout(r, 10)));
}

describe("ProviderDialog", () => {
  it("says where the model IDs of Workers AI are, and asks for a model to test with", async () => {
    render(null);
    const url = document.querySelector<HTMLInputElement>('input[placeholder="https://api.openai.com/v1"]')!;
    type(url, "https://api.cloudflare.com/client/v4/accounts/abc123/ai/run");
    act(() => button(t("aiSettings.models.fetch"))?.click());
    await until(() => shown(t("aiSettings.models.fetchFailed")));
    expect(shown(t("err.ai_no_model_list"))).toBe(true);
    act(() => button(t("aiSettings.test"))?.click());
    await until(() => shown(t("aiSettings.test.fail.no_model_list")));
    expect(shown(t("aiSettings.test.fail.no_model_list"))).toBe(true);
  });

  it("preselects System One from the base URL until a protocol is chosen", () => {
    render(null);
    const url = document.querySelector<HTMLInputElement>('input[placeholder="https://api.openai.com/v1"]')!;
    type(url, "https://api.typesafe.ai/v1");
    expect(protocol()).toBe(t("aiSettings.protocol.system_one"));
    expect(shown(t("aiSettings.f.protocol.system_one"))).toBe(true);
    expect(shown(t("aiSettings.f.baseUrl.system_one"))).toBe(true);
    type(url, "https://api.cloudflare.com/client/v4/accounts/abc123/ai/run");
    expect(protocol()).toBe(t("aiSettings.protocol.system_one"));
    type(url, "https://openrouter.ai/api/v1");
    expect(protocol()).toBe(t("aiSettings.protocol.chat_completions"));
    expect(shown(t("aiSettings.f.protocol.system_one"))).toBe(false);

    type(url, "https://api.openai.com/v1");
    expect(protocol()).toBe(t("aiSettings.protocol.responses"));
    expect(shown(t("aiSettings.f.baseUrl.responses"))).toBe(true);

    pickProtocol(t("aiSettings.protocol.system_one"));
    type(url, "https://api.openai.com/v1");
    expect(protocol()).toBe(t("aiSettings.protocol.system_one"));
  });

  const template = (label: string) => PROVIDER_TEMPLATES.find((x) => x.label === label)!;

  it("opens on the key of a template's service and saves what the template filled in", async () => {
    let saved: AiProviderView | null = null;
    render(null, (view) => (saved = view), template("Anthropic"));
    const key = document.activeElement as HTMLInputElement;
    expect(key.type).toBe("password");
    expect(key.placeholder).toBe("");
    expect(button(t("aiSettings.f.apiKeyGet"))).toBeDefined();

    type(key, "test-key");
    act(() => button(t("btn.save"))?.click());
    await until(() => saved !== null);
    expect(saved).toMatchObject({
      name: "Anthropic",
      protocol: "anthropic",
      base_url: "https://api.anthropic.com",
      has_api_key: true,
      auth_header: "x-api-key",
      models: [],
    });
  }, 30_000);

  it("opens a local server's template on Fetch Models, without a key to get", () => {
    render(null, undefined, template("Ollama"));
    expect(document.activeElement).toBe(button(t("aiSettings.models.fetch")));
    expect(button(t("aiSettings.f.apiKeyGet"))).toBeUndefined();
  });

  it("hides what a decision model does not have, and saves its models without it", async () => {
    let saved: AiProviderView | null = null;
    render(
      {
        id: "p-edit",
        name: "Haiku",
        protocol: "anthropic",
        base_url: "https://api.anthropic.com",
        has_api_key: true,
        auth_header: "x-api-key",
        models: [
          {
            id: "claude-haiku-5-5",
            name: "Claude Haiku 5.5",
            context_window: 1_000_000,
            max_output_tokens: 128_000,
            efforts: ["low"],
            adaptive_thinking: true,
          },
        ],
        chatgpt: null,
        updated_at: 1,
      },
      (view) => (saved = view),
    );
    const columns = [
      t("aiSettings.models.col.context"),
      t("aiSettings.models.col.output"),
      t("aiSettings.models.effort.label", { id: "claude-haiku-5-5" }),
    ];
    for (const label of columns) expect(byLabel(label)).not.toBeNull();
    expect(byLabel(t("aiSettings.f.authHeader"))).not.toBeNull();

    pickProtocol(t("aiSettings.protocol.system_one"));
    for (const label of columns) expect(byLabel(label)).toBeNull();
    expect(byLabel(t("aiSettings.f.authHeader"))).toBeNull();
    expect(shown(t("aiSettings.models.col.context"))).toBe(false);
    expect(byLabel(t("aiSettings.models.col.id"))).not.toBeNull();

    act(() => button(t("btn.save"))?.click());
    await until(() => saved !== null);
    const view = saved as AiProviderView | null;
    expect(view?.protocol).toBe("system_one");
    expect(view?.models).toEqual([
      {
        id: "claude-haiku-5-5",
        name: "Claude Haiku 5.5",
        context_window: null,
        max_output_tokens: null,
        efforts: null,
        adaptive_thinking: null,
      },
    ]);
  }, 30_000);

  it("shows a ChatGPT provider's account and signs it in and out on this device", async () => {
    const views: AiProviderView[] = [];
    const chatgpt: AiProviderView = {
      id: "p-chatgpt",
      name: "ChatGPT",
      protocol: "responses",
      base_url: "https://api.openai.com/v1",
      has_api_key: false,
      auth_header: "x-api-key",
      models: [],
      chatgpt: { email: "you@example.com", status: "signed_out" },
      updated_at: 1,
    };
    render(chatgpt, (view) => views.push(view));
    expect(byLabel(t("aiSettings.f.protocol"))).toBeNull();
    expect(shown(t("aiSettings.f.baseUrl"))).toBe(false);
    expect(shown(t("aiSettings.f.apiKey"))).toBe(false);
    expect(shown("you@example.com")).toBe(true);
    expect(shown(t("aiSettings.chatgpt.status.signed_out"))).toBe(true);
    expect(button(t("aiSettings.chatgpt.signOut"))).toBeUndefined();

    act(() => button(t("aiSettings.chatgpt.continue"))?.click());
    expect(shown(t("aiSettings.chatgpt.waiting.inline"))).toBe(true);
    act(() => button(t("btn.cancel"))?.click());
    await until(() => !shown(t("aiSettings.chatgpt.waiting.inline")));
    expect(button(t("aiSettings.chatgpt.continue"))).toBeDefined();

    act(() => button(t("aiSettings.chatgpt.continue"))?.click());
    await until(() => shown(t("aiSettings.chatgpt.status.signed_in")));
    expect(shown(t("aiSettings.chatgpt.status.signed_in"))).toBe(true);
    expect(views.at(-1)?.id).toBe("p-chatgpt");
    expect(views.at(-1)?.chatgpt?.status).toBe("signed_in");
    expect(views.at(-1)?.models.map((m) => m.id)).toEqual(["gpt-6-astra", "gpt-6-sol", "gpt-6-luna"]);
    expect([...document.querySelectorAll("input")].some((i) => i.value === "gpt-6-astra")).toBe(true);

    act(() => button(t("aiSettings.test"))?.click());
    act(() => button(t("aiSettings.models.fetch"))?.click());
    act(() => button(t("aiSettings.chatgpt.signOut"))?.click());
    await until(() => shown(t("aiSettings.chatgpt.status.signed_out")));
    expect(shown(t("aiSettings.chatgpt.status.signed_out"))).toBe(true);
    expect(views.at(-1)?.chatgpt?.status).toBe("signed_out");
    // The mock answers a later test after both requests made while signed in.
    await act(() => api.ai_provider_test({ ...chatgpt, api_key: null }));
    expect(document.querySelector("[role=status]")).toBeNull();
    expect(shown(t("aiSettings.models.fetchFailed"))).toBe(false);
    for (const label of [t("aiSettings.test"), t("aiSettings.models.fetch")])
      expect(button(label)?.disabled).toBe(false);
  }, 30_000);

  const local: AiProviderView = {
    id: "p-local",
    name: "Ollama",
    protocol: "chat_completions",
    base_url: "http://127.0.0.1:11434/v1",
    has_api_key: false,
    auth_header: "x-api-key",
    models: ["qwen", "llama"].map((id) => ({
      id,
      name: id,
      context_window: null,
      max_output_tokens: null,
      efforts: null,
      adaptive_thinking: null,
    })),
    chatgpt: null,
    updated_at: 1,
  };
  const tested = (model: string) => shown(t("aiSettings.test.okModel", { model }));

  it.each([
    ["Test Connection", ["aiSettings.models.fetch", "aiSettings.test"] as const],
    ["Fetch Models", ["aiSettings.test", "aiSettings.models.fetch"] as const],
  ])(
    "answers both requests when %s starts second",
    async (_, order) => {
      render(local);
      for (const key of order) act(() => button(t(key))?.click());
      for (const key of order) expect(button(t(key))?.disabled).toBe(true);
      await until(() => tested("qwen") && !!button(t("aiSettings.models.picker.hide")));
      expect(tested("qwen")).toBe(true);
      expect(button(t("aiSettings.models.picker.hide"))).toBeDefined();
      for (const key of order) expect(button(t(key))?.disabled).toBe(false);
    },
    30_000,
  );

  it("drops the answer to a test of a model that was removed meanwhile", async () => {
    render(local);
    act(() => button(t("aiSettings.test"))?.click());
    act(() => (byLabel(t("aiSettings.models.remove", { id: "qwen" })) as HTMLButtonElement).click());
    expect(button(t("aiSettings.test"))?.disabled).toBe(false);
    // The mock answers a later test after the first one.
    await act(() => api.ai_provider_test({ ...local, api_key: null }));
    expect(tested("qwen")).toBe(false);
  }, 30_000);
});
