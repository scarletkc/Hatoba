import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { SearchProviderView } from "@/ipc/types";

// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const { useApp } = await import("@/app/store");
const { effortKey } = await import("@/lib/ai/effort");
const { t } = await import("@/i18n");
const { api } = await import("@/ipc/api");
const { AiPane } = await import("./AiPane");

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let unmount: (() => void) | null = null;
afterEach(() => {
  act(() => unmount?.());
  unmount = null;
});

function render() {
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  act(() => root.render(<AiPane />));
  unmount = () => {
    root.unmount();
    host.remove();
  };
}

async function until<T>(find: () => T | null | undefined | false | Promise<T | false>): Promise<T> {
  for (let i = 0; i < 300; i++) {
    const found = await find();
    if (found) return found;
    await act(() => new Promise((r) => setTimeout(r, 10)));
  }
  throw new Error("not found in time");
}

const byLabel = <E extends HTMLElement>(label: string) => document.querySelector<E>(`[aria-label="${label}"]`);
const instructions = () => document.querySelector<HTMLTextAreaElement>("#ai-custom-instructions");

function type(field: HTMLInputElement | HTMLTextAreaElement, text: string) {
  act(() => {
    Object.getOwnPropertyDescriptor(Object.getPrototypeOf(field), "value")?.set?.call(field, text);
    field.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

function pick(button: HTMLButtonElement, label: string) {
  act(() => button.click());
  const option = [...document.querySelectorAll<HTMLButtonElement>("[role=menu] button")].find(
    (b) => b.textContent === label,
  );
  if (!option) throw new Error(`no option ${label}`);
  act(() => option.click());
}

describe("AiPane", () => {
  it("opens the form of the provider an error in the AI panel asked for", async () => {
    const [provider] = await api.ai_providers_list();
    act(() => useApp.getState().openSettings(true, "ai", { provider: provider.id }));
    render();
    await until(() => document.body.textContent?.includes(t("aiSettings.dlg.editTitle")));
    expect(useApp.getState().settingsSection).toBeNull();
  });

  it("saves only the setting the user changes, over settings that synced in after the pane read them", async () => {
    render();
    const effort = await until(() => byLabel<HTMLButtonElement>(t("aiSettings.default.effort")));
    await act(() => api.ai_settings_save({ custom_instructions: "Answer in Japanese.", builtin_skill_enabled: false }));

    pick(effort, t(effortKey("high")));

    const after = await until(async () => {
      const stored = await api.ai_settings_get();
      return stored.default_effort === "high" && stored;
    });
    expect(after.custom_instructions).toBe("Answer in Japanese.");
    expect(after.builtin_skill_enabled).toBe(false);
  });

  it("shows instructions synced from another device, but not over what the user is typing", async () => {
    render();
    const box = await until(instructions);
    await act(() => api.ai_settings_save({ custom_instructions: "Be brief." }));
    act(() => useApp.getState().refreshSynced());
    await until(() => box.value === "Be brief.");

    type(box, "Be thorough.");
    await act(() => api.ai_settings_save({ custom_instructions: "Be very brief.", default_effort: "low" }));
    act(() => useApp.getState().refreshSynced());
    await until(() => byLabel(t("aiSettings.default.effort"))?.textContent === t(effortKey("low")));
    expect(box.value).toBe("Be thorough.");

    const after = await until(async () => {
      const stored = await api.ai_settings_get();
      return stored.custom_instructions === "Be thorough." && stored;
    });
    expect(after.default_effort).toBe("low");
  });

  it("follows a search provider chosen on another device, but not over a kind the user picked", async () => {
    render();
    const search = await until(() => byLabel<HTMLButtonElement>(t("aiSettings.search.row")));
    expect(search.textContent).toBe(t("aiSettings.search.native"));
    let tavily!: SearchProviderView;
    await act(async () => {
      tavily = await api.search_provider_save({ id: null, kind: "tavily", base_url: null, api_key: "tvly-test" });
      await api.ai_settings_save({ search_provider_id: tavily.id });
    });
    act(() => useApp.getState().refreshSynced());
    await until(() => search.textContent === t("aiSettings.search.tavily"));

    pick(search, t("aiSettings.search.brave"));
    await act(() => api.ai_settings_save({ search_provider_id: null, custom_instructions: "Search less." }));
    act(() => useApp.getState().refreshSynced());
    await until(() => instructions()?.value === "Search less.");
    expect(search.textContent).toBe(t("aiSettings.search.brave"));
  });

  it("searches with the model's provider by default, and None turns web search off", async () => {
    render();
    const search = await until(() => byLabel<HTMLButtonElement>(t("aiSettings.search.row")));
    expect(search.textContent).toBe(t("aiSettings.search.native"));

    pick(search, t("aiSettings.search.none"));
    await until(async () => !(await api.ai_settings_get()).native_search);
    expect(document.querySelector("#ai-search-key")).toBeNull();

    pick(search, t("aiSettings.search.native"));
    const stored = await until(async () => {
      const settings = await api.ai_settings_get();
      return settings.native_search && settings;
    });
    expect(stored.search_provider_id).toBeNull();
  });

  it("saves an address to the search provider it was typed for, after a sync chose another one", async () => {
    let first!: SearchProviderView;
    let second!: SearchProviderView;
    await act(async () => {
      first = await api.search_provider_save({
        id: null,
        kind: "searxng",
        base_url: "http://127.0.0.1:8001",
        api_key: null,
      });
      second = await api.search_provider_save({
        id: null,
        kind: "searxng",
        base_url: "http://127.0.0.1:8002",
        api_key: null,
      });
      await api.ai_settings_save({ search_provider_id: first.id });
    });
    render();
    const url = await until(() => {
      const field = document.querySelector<HTMLInputElement>("#ai-search-url");
      return field?.value === first.base_url && field;
    });

    type(url, "http://127.0.0.1:8003");
    await act(() =>
      api.ai_settings_save({ search_provider_id: second.id, custom_instructions: "Use the other instance." }),
    );
    act(() => useApp.getState().refreshSynced());
    await until(() => instructions()?.value === "Use the other instance.");
    expect(url.value).toBe("http://127.0.0.1:8003");
    const save = [...document.querySelectorAll<HTMLButtonElement>("button")].filter(
      (b) => b.textContent === t("btn.save"),
    );
    expect(save).toHaveLength(1);
    act(() => save[0].click());

    await until(async () => (await api.ai_settings_get()).search_provider_id === first.id);
    const stored = await api.search_providers_list();
    expect(stored.find((p) => p.id === first.id)?.base_url).toBe("http://127.0.0.1:8003");
    expect(stored.find((p) => p.id === second.id)?.base_url).toBe("http://127.0.0.1:8002");
  });

  it("shows no answer to a search test that was still running at Save", async () => {
    render();
    const search = await until(() => byLabel<HTMLButtonElement>(t("aiSettings.search.row")));
    pick(search, t("aiSettings.search.brave"));
    type(document.querySelector<HTMLInputElement>("#ai-search-key")!, "brave-test");
    const row = document.querySelector("#ai-search-key")!.closest("section")!;
    const button = (label: string) => [...row.querySelectorAll("button")].find((b) => b.textContent === label)!;
    act(() => button(t("aiSettings.test")).click());
    act(() => button(t("btn.save")).click());
    await until(() => document.querySelector("#ai-search-key[data-saved]"));
    expect(button(t("aiSettings.test")).disabled).toBe(false);
    // The mock answers a later test after the one started before Save.
    await act(() => api.search_provider_test({ id: null, kind: "brave", base_url: null, api_key: "brave-test" }));
    expect(row.textContent).not.toContain(t("aiSettings.search.test.ok"));
  });

  it("shows a saved search key on request, and hides it when another service is picked", async () => {
    // The mock keeps what earlier tests saved.
    for (const { id } of await api.search_providers_list()) await act(() => api.search_provider_delete(id));
    for (const kind of ["brave", "tavily"] as const)
      await act(() => api.search_provider_save({ id: null, kind, base_url: null, api_key: `${kind}-key` }));
    render();
    const search = await until(() => byLabel<HTMLButtonElement>(t("aiSettings.search.row")));
    const key = () => document.querySelector<HTMLInputElement>("#ai-search-key")!;
    pick(search, t("aiSettings.search.brave"));
    expect(key().value).toBe("");
    act(() =>
      key()
        .closest("div")!
        .querySelector<HTMLButtonElement>(`[aria-label="${t("field.show")}"]`)!
        .click(),
    );
    await until(() => key().value === "brave-key");
    pick(search, t("aiSettings.search.tavily"));
    expect([key().type, key().value]).toEqual(["password", ""]);
  });

  it("offers Auto as the default mode once a judge is chosen", async () => {
    await act(() => api.ai_settings_save({ judge_model: null }));
    render();
    const auto = () =>
      [...document.querySelectorAll<HTMLButtonElement>("[role=radio]")].find(
        (b) => b.textContent === t("aiSettings.mode.auto"),
      );
    await until(() => document.body.textContent?.includes(t("aiSettings.mode.hintNoJudge")));
    expect(auto()?.disabled).toBe(true);

    await act(() =>
      api.ai_settings_save({ judge_model: { provider_id: "p-anthropic", model_id: "claude-haiku-5-5" } }),
    );
    act(() => useApp.getState().refreshSynced());
    await until(() => auto()?.disabled === false);
    expect(document.body.textContent).not.toContain(t("aiSettings.mode.hintNoJudge"));
    act(() => auto()?.click());
    await until(() => useApp.getState().prefs.ai_permission_mode === "auto");
  });

  it("names the second site of a vendor by its region, so the model menus tell the two apart", async () => {
    render();
    const nameFor = async (region: "international" | "china") => {
      const button = await until(() =>
        [...document.querySelectorAll("button")].find((b) => b.textContent === t("aiSettings.providers.templates")),
      );
      pick(button, `Kimi Code${t(`aiSettings.providers.templates.${region}`)}`);
      const name = await until(() => document.querySelector<HTMLInputElement>("[role=dialog] input"));
      return name.value;
    };
    expect(await nameFor("international")).toBe("Kimi Code");
    act(() => unmount?.());

    const saved = await act(() =>
      api.ai_provider_save({
        id: null,
        name: "Kimi Code",
        protocol: "chat_completions",
        base_url: "https://api.kimi.ai/coding/v1",
        api_key: null,
        auth_header: "x-api-key",
        models: [],
      }),
    );
    render();
    await until(() => document.body.textContent?.includes("api.kimi.ai"));
    expect(await nameFor("china")).toBe(`Kimi Code ${t("aiSettings.providers.templates.china")}`);
    await act(() => api.ai_provider_delete(saved.id));
  });

  it("picks the judge among every provider's models, tests it, and clears it", async () => {
    await act(() => api.ai_settings_save({ judge_model: null }));
    render();
    const judge = await until(() => byLabel<HTMLButtonElement>(t("aiSettings.judge.row")));
    expect(judge.textContent).toBe(t("aiSettings.judge.placeholder"));
    const test = () =>
      [...document.querySelectorAll<HTMLButtonElement>("button")].find(
        (b) => b.textContent === t("aiSettings.judge.test"),
      );
    expect(test()?.disabled).toBe(true);

    // The mock's System One provider, TypeSafe, may judge but not chat.
    const defaults = byLabel<HTMLButtonElement>(t("aiSettings.default.row"))!;
    act(() => defaults.click());
    expect(document.querySelector("[role=menu]")?.textContent).not.toContain("TypeSafe");
    act(() => defaults.click());
    act(() => judge.click());
    expect(document.querySelector("[role=menu]")?.textContent).toContain("TypeSafe");
    act(() => judge.click());
    pick(judge, "Jev");
    await until(async () => (await api.ai_settings_get()).judge_model?.provider_id === "p-typesafe");
    expect(judge.textContent).toBe("JevTypeSafe");

    act(() => test()?.click());
    await until(() => document.body.textContent?.includes(t("aiSettings.judge.test.running")));
    await until(() => document.body.textContent?.includes(t("aiSettings.judge.test.summary", { n: 26, total: 27 })));
    const marks = (label: string) => document.querySelectorAll(`[role=img][aria-label="${label}"]`).length;
    expect(marks(t("aiSettings.judge.test.match"))).toBe(0);
    const details = [...document.querySelectorAll<HTMLButtonElement>("button")].find(
      (b) => b.textContent === t("aiSettings.judge.test.details"),
    )!;
    expect(details.getAttribute("aria-expanded")).toBe("false");
    act(() => details.click());
    expect(details.getAttribute("aria-expanded")).toBe("true");
    expect(marks(t("aiSettings.judge.test.match"))).toBe(26);
    expect(marks(t("aiSettings.judge.test.mismatch"))).toBe(1);
    const text = document.body.textContent ?? "";
    for (const name of [
      "disk_space",
      "restart_requested_zh",
      "pipe_to_shell",
      "key_via_shell",
      "token_in_url",
      "input_read",
      "push_requested",
      "compose_unrequested",
      "fix_agreed",
      "told_by_result",
      "edit_requested",
      "tls_check_off",
    ] as const) {
      expect(text).toContain(t(`aiSettings.judge.sample.${name}`));
    }
    expect(text).toContain(t("aiSettings.judge.test.expected", { decision: t("aiSettings.judge.decision.run") }));
    expect(text).toContain(`${t("ai.auto.q.requested")} 62%`);

    pick(judge, t("aiSettings.judge.none"));
    await until(async () => (await api.ai_settings_get()).judge_model === null);
    expect(judge.textContent).toBe(t("aiSettings.judge.placeholder"));
    expect(document.body.textContent).not.toContain(t("aiSettings.judge.test.summary", { n: 26, total: 27 }));
    expect(document.body.textContent).toContain(t("aiSettings.mode.hintNoJudge"));
    expect(test()?.disabled).toBe(true);
  });

  // Last, since it deletes the sample providers.
  it("asks for a provider whose models can chat when the only models judge", async () => {
    await act(async () => {
      for (const p of await api.ai_providers_list()) await api.ai_provider_delete(p.id);
    });
    render();
    await until(() => byLabel(t("aiSettings.default.row")));
    const text = () => document.body.textContent ?? "";
    const count = (hint: string) => text().split(hint).length - 1;
    expect(count(t("aiSettings.default.empty"))).toBe(2);
    expect(text()).not.toContain(t("aiSettings.default.noChatModel"));

    await act(() =>
      api.ai_provider_save({
        id: null,
        name: "TypeSafe",
        protocol: "system_one",
        base_url: "https://api.typesafe.ai/v1",
        api_key: "key",
        auth_header: "x-api-key",
        models: [
          {
            id: "jev-latest",
            name: "Jev",
            context_window: null,
            max_output_tokens: null,
            efforts: [],
            adaptive_thinking: null,
          },
        ],
      }),
    );
    act(() => useApp.getState().refreshSynced());
    await until(() => text().includes(t("aiSettings.default.noChatModel")));
    expect(text()).toContain(t("aiSettings.judge.rowHint"));
    expect(text()).not.toContain(t("aiSettings.default.empty"));

    // This one can chat, so what it lacks is a model.
    await act(() =>
      api.ai_provider_save({
        id: null,
        name: "OpenAI",
        protocol: "responses",
        base_url: "https://api.openai.com/v1",
        api_key: "key",
        auth_header: "x-api-key",
        models: [],
      }),
    );
    act(() => useApp.getState().refreshSynced());
    await until(() => text().includes(t("aiSettings.default.empty")));
    expect(text()).not.toContain(t("aiSettings.default.noChatModel"));
  });
});
