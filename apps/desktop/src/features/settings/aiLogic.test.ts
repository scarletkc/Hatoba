import { describe, expect, it } from "vitest";
import type { AiModel, AiProviderView, SearchProviderView } from "@/ipc/types";
import {
  addModels,
  changedSettings,
  decisionDrafts,
  firstModelRef,
  formatEfforts,
  formatTokenCount,
  judgeChoices,
  keyForInput,
  matchesFilter,
  modelChoices,
  normalizeBaseUrl,
  parseBaseUrl,
  parseModelIds,
  parseTokenCount,
  removeModel,
  resolveSettings,
  sanitizeSettings,
  searchProviderFor,
  suggestProtocol,
  toDraft,
  toggleEffort,
  toModels,
  typedModel,
  validateModels,
  withListedCapabilities,
  type ModelDraft,
} from "./aiLogic";

const model = (id: string, extra: Partial<AiModel> = {}): AiModel => ({
  id,
  name: id,
  context_window: null,
  max_output_tokens: null,
  efforts: null,
  adaptive_thinking: null,
  ...extra,
});

const draft = (
  id: string,
  name: string,
  context: string,
  output: string,
  extra: Partial<ModelDraft> = {},
): ModelDraft => ({
  id,
  name,
  context,
  output,
  efforts: null,
  adaptive: null,
  ...extra,
});

const provider = (id: string, models: AiModel[]): AiProviderView => ({
  id,
  name: id.toUpperCase(),
  protocol: "chat_completions",
  base_url: "https://example.com/v1",
  has_api_key: true,
  auth_header: "x-api-key",
  models,
  chatgpt: null,
  updated_at: 1,
});

describe("suggestProtocol", () => {
  it("picks anthropic for api.anthropic.com", () => {
    expect(suggestProtocol("https://api.anthropic.com")).toBe("anthropic");
    expect(suggestProtocol("https://API.Anthropic.com/")).toBe("anthropic");
    expect(suggestProtocol("api.anthropic.com")).toBe("anthropic");
  });

  it("picks anthropic when the path ends in /anthropic", () => {
    expect(suggestProtocol("https://api.deepseek.com/anthropic")).toBe("anthropic");
    expect(suggestProtocol("https://example.com/api/anthropic/")).toBe("anthropic");
  });

  it("picks system_one for TypeSafe, a /systemone path and Workers AI's /ai/run", () => {
    expect(suggestProtocol("https://api.typesafe.ai/v1")).toBe("system_one");
    expect(suggestProtocol("api.typesafe.ai")).toBe("system_one");
    expect(suggestProtocol("https://openrouter.ai/api/v1/systemone/")).toBe("system_one");
    expect(suggestProtocol("https://api.cloudflare.com/client/v4/accounts/abc123/ai/run")).toBe("system_one");
    expect(
      suggestProtocol("https://api.cloudflare.com/client/v4/accounts/abc123/ai/run/@cf/cloudflare/clef-flash"),
    ).toBe("system_one");
    // OpenRouter's chat endpoint and Workers AI's OpenAI-compatible one chat.
    expect(suggestProtocol("https://openrouter.ai/api/v1")).toBe("chat_completions");
    expect(suggestProtocol("https://api.cloudflare.com/client/v4/accounts/abc123/ai/v1")).toBe("chat_completions");
    expect(suggestProtocol("https://example.com/ai/running")).toBe("chat_completions");
  });

  it("picks responses for api.openai.com", () => {
    expect(suggestProtocol("https://api.openai.com/v1")).toBe("responses");
    expect(suggestProtocol("api.openai.com/v1/")).toBe("responses");
    // Other OpenAI-compatible services keep Chat Completions.
    expect(suggestProtocol("https://api.deepseek.com/v1")).toBe("chat_completions");
  });

  it("keeps chat_completions for everything else", () => {
    expect(suggestProtocol("")).toBe("chat_completions");
    expect(suggestProtocol("http://localhost:11434/v1")).toBe("chat_completions");
    expect(suggestProtocol("https://example.com/anthropic/v1")).toBe("chat_completions");
    expect(suggestProtocol("https://notanthropic.example/foo")).toBe("chat_completions");
    expect(suggestProtocol("https://")).toBe("chat_completions");
    expect(suggestProtocol("htt")).toBe("chat_completions");
  });
});

describe("base URL", () => {
  it("accepts absolute http and https addresses only", () => {
    expect(parseBaseUrl("https://api.openai.com/v1")?.hostname).toBe("api.openai.com");
    expect(parseBaseUrl(" http://localhost:11434/v1 ")?.port).toBe("11434");
    expect(parseBaseUrl("api.openai.com/v1")).toBeNull();
    expect(parseBaseUrl("ftp://example.com")).toBeNull();
    expect(parseBaseUrl("https://")).toBeNull();
    expect(parseBaseUrl("")).toBeNull();
  });

  it("trims trailing slashes", () => {
    expect(normalizeBaseUrl(" https://api.openai.com/v1/ ")).toBe("https://api.openai.com/v1");
    expect(normalizeBaseUrl("http://localhost:1234///")).toBe("http://localhost:1234");
  });
});

describe("keyForInput", () => {
  it("keeps the saved key unless told otherwise", () => {
    expect(keyForInput({ mode: "keep", value: "ignored" }, true)).toBeNull();
    expect(keyForInput({ mode: "replace", value: "" }, true)).toBeNull();
    expect(keyForInput({ mode: "replace", value: "  " }, true)).toBeNull();
  });

  it("replaces and clears", () => {
    expect(keyForInput({ mode: "replace", value: " sk-new \n" }, true)).toBe("sk-new");
    expect(keyForInput({ mode: "clear", value: "sk-typed-before" }, true)).toBe("");
  });

  it("sends the typed key when none is saved", () => {
    expect(keyForInput({ mode: "keep", value: "sk-first" }, false)).toBe("sk-first");
    expect(keyForInput({ mode: "keep", value: "" }, false)).toBeNull();
    expect(keyForInput({ mode: "clear", value: "" }, false)).toBeNull();
  });
});

describe("token counts", () => {
  it("parses digits, separators and K/M suffixes", () => {
    expect(parseTokenCount("")).toEqual({ ok: true, value: null });
    expect(parseTokenCount("  ")).toEqual({ ok: true, value: null });
    expect(parseTokenCount("200000")).toEqual({ ok: true, value: 200_000 });
    expect(parseTokenCount("128,000")).toEqual({ ok: true, value: 128_000 });
    expect(parseTokenCount("200k")).toEqual({ ok: true, value: 200_000 });
    expect(parseTokenCount("1M")).toEqual({ ok: true, value: 1_000_000 });
    expect(parseTokenCount("1.5K")).toEqual({ ok: true, value: 1_500 });
    expect(parseTokenCount("0.5m")).toEqual({ ok: true, value: 500_000 });
  });

  it("rejects everything else", () => {
    for (const bad of ["abc", "0", "-5", "1.5", "12k5", "k", "1e6", "2000000000"]) {
      expect(parseTokenCount(bad), bad).toEqual({ ok: false });
    }
  });

  it("formats what it parses", () => {
    expect(formatTokenCount(null)).toBe("");
    expect(formatTokenCount(1_000_000)).toBe("1M");
    expect(formatTokenCount(200_000)).toBe("200K");
    expect(formatTokenCount(131_072)).toBe("131072");
    expect(formatTokenCount(1_500)).toBe("1500");
    for (const n of [1, 999, 1_000, 8_192, 128_000, 131_072, 1_000_000, 1_048_576, 2_000_000]) {
      expect(parseTokenCount(formatTokenCount(n))).toEqual({ ok: true, value: n });
    }
  });
});

describe("model rows", () => {
  const rows = (...ms: AiModel[]): ModelDraft[] => ms.map(toDraft);

  it("adds new models with their limits", () => {
    const next = addModels(
      [],
      [model("gpt-5", { name: "GPT-5", context_window: 400_000, max_output_tokens: 128_000 })],
    );
    expect(next).toEqual([draft("gpt-5", "GPT-5", "400K", "128K")]);
  });

  it("keeps what the user entered for a model that is already there", () => {
    const current = [draft("m", "My Model", "64K", "", { efforts: ["low"] })];
    const next = addModels(current, [
      model("m", {
        name: "Fetched",
        context_window: 200_000,
        max_output_tokens: 8_192,
        efforts: ["high"],
        adaptive_thinking: true,
      }),
    ]);
    expect(next).toEqual([draft("m", "My Model", "64K", "8192", { efforts: ["low"], adaptive: true })]);
    expect(current[0].output).toBe("");
  });

  it("carries thinking levels from the list, lowest first", () => {
    const listed = model("claude-opus-5-5", { efforts: ["max", "low", "high"], adaptive_thinking: true });
    expect(toDraft(listed)).toMatchObject({ efforts: ["low", "high", "max"], adaptive: true });
    expect(toModels([toDraft(listed)])[0]).toMatchObject({ efforts: ["low", "high", "max"], adaptive_thinking: true });
    expect(toModels([toDraft(typedModel("gpt-5"))])[0]).toMatchObject({ efforts: null, adaptive_thinking: null });
    expect(toModels([draft("none", "none", "", "", { efforts: [] })])[0].efforts).toEqual([]);
  });

  it("fills unknown levels of rows already in the form from a fetched list", () => {
    const rows = [
      draft("claude-opus-5-5", "Opus", "", ""),
      draft("set", "Set", "", "", { efforts: ["low"] }),
      draft("gone", "Gone", "", ""),
    ];
    const list = [
      model("claude-opus-5-5", { efforts: ["low", "medium"], adaptive_thinking: true }),
      model("set", { efforts: ["max"] }),
    ];
    const next = withListedCapabilities(rows, list);
    expect(next.map((d) => [d.id, d.efforts, d.adaptive])).toEqual([
      ["claude-opus-5-5", ["low", "medium"], true],
      ["set", ["low"], null],
      ["gone", null, null],
    ]);
    expect(rows[0].efforts).toBeNull();
    expect(withListedCapabilities(next, list)).toBe(next);
  });

  it("ticks levels and describes them", () => {
    expect(toggleEffort(["low", "medium", "high"], "max", true)).toEqual(["low", "medium", "high", "max"]);
    expect(toggleEffort(["low", "medium"], "low", false)).toEqual(["medium"]);
    expect(toggleEffort(["high"], "high", true)).toEqual(["high"]);
    const label = (e: string) => e.toUpperCase();
    expect(formatEfforts(["low", "medium", "high"], label, "none")).toBe("LOW–HIGH");
    expect(formatEfforts(["low", "medium", "high", "max"], label, "none")).toBe("LOW–HIGH · MAX");
    expect(formatEfforts(["max", "low"], label, "none")).toBe("LOW · MAX");
    expect(formatEfforts(["xhigh"], label, "none")).toBe("XHIGH");
    expect(formatEfforts([], label, "none")).toBe("none");
  });

  it("names a typed ID after itself and skips blanks", () => {
    const next = addModels(rows(model("a")), [model("b", { name: "" }), model(" "), model("a")]);
    expect(next.map((d) => [d.id, d.name])).toEqual([
      ["a", "a"],
      ["b", "b"],
    ]);
  });

  it("leaves token limits and thinking levels out of a System One provider's models", () => {
    const rows = [draft("jev-latest", "Jev", "bogus", "64K", { efforts: ["low"], adaptive: true })];
    expect(validateModels(decisionDrafts(rows))).toEqual([null]);
    expect(toModels(decisionDrafts(rows))).toEqual([model("jev-latest", { name: "Jev" })]);
    // The rows themselves keep them, for a switch back to a protocol that chats.
    expect(rows[0].context).toBe("bogus");
  });

  it("removes by ID", () => {
    expect(removeModel(rows(model("a"), model("b")), "a").map((d) => d.id)).toEqual(["b"]);
  });

  it("turns rows into models", () => {
    const models = toModels([
      draft(" claude-x ", "", "1M", "64k"),
      draft("", "ghost", "", ""),
      draft("local", "Local", "bogus", ""),
    ]);
    expect(models).toEqual([
      model("claude-x", { context_window: 1_000_000, max_output_tokens: 64_000 }),
      model("local", { name: "Local" }),
    ]);
  });

  it("finds empty and duplicate IDs and bad limits", () => {
    const problems = validateModels([draft("a", "a", "", ""), draft("a ", "a", "x", "-1"), draft(" ", "", "", "")]);
    expect(problems).toEqual([null, { id: "duplicate", context: "invalid", output: "invalid" }, { id: "empty" }]);
  });

  it("splits pasted IDs", () => {
    expect(parseModelIds("gpt-5, gpt-5-mini\ngpt-5  gpt-5;o3")).toEqual(["gpt-5", "gpt-5-mini", "o3"]);
    expect(parseModelIds("  ")).toEqual([]);
  });

  it("filters by words in the ID or name", () => {
    const m = model("claude-sonnet-5-5", { name: "Claude Sonnet 5.5" });
    expect(matchesFilter(m, "")).toBe(true);
    expect(matchesFilter(m, "sonnet 5.5")).toBe(true);
    expect(matchesFilter(m, "SONNET opus")).toBe(false);
  });
});

describe("default model", () => {
  const providers = [provider("a", [model("a1"), model("a2")]), provider("b", []), provider("c", [model("c1")])];

  it("lists every model with its provider", () => {
    expect(modelChoices(providers).map((c) => `${c.providerName}/${c.ref.model_id}`)).toEqual(["A/a1", "A/a2", "C/c1"]);
    expect(firstModelRef(providers)).toEqual({ provider_id: "a", model_id: "a1" });
    expect(firstModelRef([provider("b", [])])).toBeNull();
  });

  const search: SearchProviderView[] = [{ id: "s1", kind: "brave", base_url: null, has_api_key: true, updated_at: 5 }];

  it("keeps a default that still exists", () => {
    const settings = {
      default_model: { provider_id: "c", model_id: "c1" },
      default_effort: "max" as const,
      search_provider_id: "s1",
      native_search: true,
      builtin_skill_enabled: false,
      custom_instructions: "",
      send_terminal_screen: true,
      memory: true,
      text_size: 13,
      auto_compact_limit: null,
      judge_model: null,
      quick_model: null,
    };
    expect(sanitizeSettings(settings, providers, search)).toEqual(settings);
  });

  it("drops a default whose provider, model or search provider is gone", () => {
    expect(
      sanitizeSettings(
        {
          default_model: { provider_id: "z", model_id: "a1" },
          default_effort: "low",
          search_provider_id: "s9",
          native_search: true,
          builtin_skill_enabled: true,
          custom_instructions: "",
          send_terminal_screen: true,
          memory: true,
          text_size: 13,
          auto_compact_limit: null,
          judge_model: null,
          quick_model: null,
        },
        providers,
        search,
      ),
    ).toEqual({
      default_model: null,
      default_effort: "low",
      search_provider_id: null,
      native_search: true,
      builtin_skill_enabled: true,
      custom_instructions: "",
      send_terminal_screen: true,
      memory: true,
      text_size: 13,
      auto_compact_limit: null,
      judge_model: null,
      quick_model: null,
    });
    expect(
      sanitizeSettings(
        {
          default_model: { provider_id: "a", model_id: "gone" },
          default_effort: null,
          search_provider_id: null,
          native_search: true,
          builtin_skill_enabled: true,
          custom_instructions: "",
          send_terminal_screen: true,
          memory: true,
          text_size: 13,
          auto_compact_limit: null,
          judge_model: null,
          quick_model: null,
        },
        providers,
        search,
      ).default_model,
    ).toBeNull();
  });

  it("tells a changed default thinking level apart", () => {
    const base = {
      default_model: null,
      default_effort: null,
      search_provider_id: null,
      native_search: true,
      builtin_skill_enabled: true,
      custom_instructions: "",
      send_terminal_screen: true,
      memory: true,
      text_size: 13,
      auto_compact_limit: null,
      judge_model: null,
      quick_model: null,
    };
    expect(changedSettings(base, { ...base })).toBeNull();
    expect(changedSettings(base, { ...base, default_effort: "high" })).toEqual({ default_effort: "high" });
    expect(changedSettings({ ...base, default_effort: "high" }, base)).toEqual({ default_effort: null });
  });

  it("keeps and compares the custom instructions", () => {
    const base = {
      default_model: null,
      default_effort: null,
      search_provider_id: "gone",
      native_search: true,
      builtin_skill_enabled: true,
      custom_instructions: "Answer in English.",
      send_terminal_screen: true,
      memory: true,
      text_size: 13,
      auto_compact_limit: null,
      judge_model: null,
      quick_model: null,
    };
    expect(sanitizeSettings(base, providers, search).custom_instructions).toBe("Answer in English.");
    expect(changedSettings(base, { ...base, custom_instructions: "Answer in English. " })).toEqual({
      custom_instructions: "Answer in English. ",
    });
  });

  it("keeps and compares the screen switch", () => {
    const base = {
      default_model: null,
      default_effort: null,
      search_provider_id: null,
      native_search: true,
      builtin_skill_enabled: true,
      custom_instructions: "",
      send_terminal_screen: false,
      memory: true,
      text_size: 13,
      auto_compact_limit: null,
      judge_model: null,
      quick_model: null,
    };
    expect(sanitizeSettings(base, providers, search).send_terminal_screen).toBe(false);
    expect(changedSettings(base, { ...base, send_terminal_screen: true })).toEqual({ send_terminal_screen: true });
    expect(sanitizeSettings({ ...base, memory: false }, providers, search).memory).toBe(false);
    expect(changedSettings(base, { ...base, memory: false })).toEqual({ memory: false });
  });

  it("keeps a judge that exists, drops one that is gone, and compares it", () => {
    const judge = { provider_id: "a", model_id: "a2" };
    const base = {
      default_model: null,
      default_effort: null,
      search_provider_id: null,
      native_search: true,
      builtin_skill_enabled: true,
      custom_instructions: "",
      send_terminal_screen: true,
      memory: true,
      text_size: 13,
      auto_compact_limit: null,
      judge_model: judge,
      quick_model: null,
    };
    expect(sanitizeSettings(base, providers, search).judge_model).toEqual(judge);
    expect(
      sanitizeSettings({ ...base, judge_model: { provider_id: "a", model_id: "gone" } }, providers, search).judge_model,
    ).toBeNull();
    expect(changedSettings(base, sanitizeSettings(base, [provider("c", [model("c1")])], search))).toEqual({
      judge_model: null,
    });
    expect(changedSettings(base, { ...base, judge_model: { ...judge } })).toBeNull();
  });

  it("keeps a quick model that exists, drops one that is gone, and compares it", () => {
    const quick = { provider_id: "a", model_id: "a2" };
    const base = {
      default_model: null,
      default_effort: null,
      search_provider_id: null,
      native_search: true,
      builtin_skill_enabled: true,
      custom_instructions: "",
      send_terminal_screen: true,
      memory: true,
      text_size: 13,
      auto_compact_limit: null,
      judge_model: null,
      quick_model: quick,
    };
    expect(sanitizeSettings(base, providers, search).quick_model).toEqual(quick);
    expect(changedSettings(base, sanitizeSettings(base, [provider("c", [model("c1")])], search))).toEqual({
      quick_model: null,
    });
    expect(changedSettings(base, { ...base, quick_model: { ...quick } })).toBeNull();
  });

  it("offers System One models only as the judge, and drops a default model on one", () => {
    const jev: AiProviderView = { ...provider("j", [model("jev-latest")]), protocol: "system_one" };
    const all = [jev, ...providers];
    expect(modelChoices(all).map((c) => c.ref.provider_id)).not.toContain("j");
    expect(judgeChoices(all).map((c) => `${c.providerName}/${c.ref.model_id}`)).toEqual([
      "J/jev-latest",
      "A/a1",
      "A/a2",
      "C/c1",
    ]);
    expect(firstModelRef(all)).toEqual({ provider_id: "a", model_id: "a1" });
    expect(firstModelRef([jev])).toBeNull();

    const onJev = { provider_id: "j", model_id: "jev-latest" };
    const base = {
      default_model: onJev,
      default_effort: null,
      search_provider_id: null,
      native_search: true,
      builtin_skill_enabled: true,
      custom_instructions: "",
      send_terminal_screen: true,
      memory: true,
      text_size: 13,
      auto_compact_limit: null,
      judge_model: onJev,
      quick_model: null,
    };
    const clean = sanitizeSettings(base, all, search);
    expect(clean.default_model).toBeNull();
    expect(clean.judge_model).toEqual(onJev);
    expect(changedSettings(base, resolveSettings(base, all, search))).toEqual({
      default_model: { provider_id: "a", model_id: "a1" },
    });
  });

  it("saves only the defaults that change when the providers do", () => {
    const base = {
      default_model: { provider_id: "z", model_id: "z1" },
      default_effort: "low" as const,
      search_provider_id: "s1",
      native_search: true,
      builtin_skill_enabled: false,
      custom_instructions: "Be brief.",
      send_terminal_screen: true,
      memory: true,
      text_size: 13,
      auto_compact_limit: null,
      judge_model: null,
      quick_model: null,
    };
    expect(changedSettings(base, resolveSettings(base, providers, search))).toEqual({
      default_model: { provider_id: "a", model_id: "a1" },
    });
    expect(changedSettings(base, sanitizeSettings(base, providers, []))).toEqual({
      default_model: null,
      search_provider_id: null,
    });
    expect(
      changedSettings(
        { ...base, default_model: { provider_id: "c", model_id: "c1" } },
        resolveSettings({ ...base, default_model: { provider_id: "c", model_id: "c1" } }, providers, search),
      ),
    ).toBeNull();
  });
});

describe("searchProviderFor", () => {
  const list: SearchProviderView[] = [
    { id: "old", kind: "tavily", base_url: null, has_api_key: true, updated_at: 1 },
    { id: "new", kind: "tavily", base_url: null, has_api_key: true, updated_at: 9 },
    { id: "b", kind: "brave", base_url: null, has_api_key: false, updated_at: 3 },
  ];

  it("finds the provider of a kind", () => {
    expect(searchProviderFor(list, "brave", null)?.id).toBe("b");
    expect(searchProviderFor(list, "searxng", null)).toBeNull();
  });

  it("prefers the chosen one, then the newest", () => {
    expect(searchProviderFor(list, "tavily", null)?.id).toBe("new");
    expect(searchProviderFor(list, "tavily", "old")?.id).toBe("old");
    expect(searchProviderFor(list, "tavily", "b")?.id).toBe("new");
  });
});
