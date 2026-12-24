import { EFFORTS, sortEfforts } from "@/lib/ai/effort";
import { chats } from "@/lib/ai/models";
import type {
  AiEffort,
  AiModel,
  AiModelRef,
  AiProtocol,
  AiProviderView,
  AiSettingsView,
  AiTestFailure,
  SearchKind,
  SearchProviderView,
} from "@/ipc/types";

export function parseBaseUrl(text: string): URL | null {
  const value = text.trim();
  if (!/^https?:\/\//i.test(value)) return null;
  try {
    const url = new URL(value);
    return url.hostname ? url : null;
  } catch {
    return null;
  }
}

export function normalizeBaseUrl(text: string): string {
  return text.trim().replace(/\/+$/, "");
}

export function suggestProtocol(baseUrl: string): AiProtocol {
  const value = baseUrl.trim();
  if (!value) return "chat_completions";
  let url: URL;
  try {
    url = new URL(/^[a-z][a-z0-9+.-]*:\/\//i.test(value) ? value : `https://${value}`);
  } catch {
    return "chat_completions";
  }
  const host = url.hostname.toLowerCase();
  const path = url.pathname.replace(/\/+$/, "").toLowerCase();
  if (host === "api.openai.com") return "responses";
  if (host === "api.anthropic.com" || path.endsWith("/anthropic")) return "anthropic";
  if (host === "api.typesafe.ai" || path.endsWith("/systemone") || /\/ai\/run(\/|$)/.test(path)) return "system_one";
  return "chat_completions";
}

/** A key that is saved is never loaded into the page. */
export type KeyMode = "keep" | "replace" | "clear";

export interface KeyDraft {
  mode: KeyMode;
  value: string;
}

export function keyForInput(draft: KeyDraft, hasSaved: boolean): string | null {
  const typed = draft.value.trim();
  if (hasSaved && draft.mode === "clear") return "";
  if (hasSaved && draft.mode === "keep") return null;
  return typed === "" ? null : typed;
}

export interface ModelDraft {
  id: string;
  name: string;
  context: string;
  output: string;
  efforts: AiEffort[] | null;
  /** From the provider's list or models.dev; the form does not edit it. */
  adaptive: boolean | null;
}

export type TokenCount = { ok: true; value: number | null } | { ok: false };

const MAX_TOKENS = 1_000_000_000;

export function parseTokenCount(text: string): TokenCount {
  const value = text
    .trim()
    .replace(/[\s,_]/g, "")
    .toLowerCase();
  if (value === "") return { ok: true, value: null };
  const m = /^(\d+(?:\.\d+)?)([km]?)$/.exec(value);
  if (!m) return { ok: false };
  const factor = m[2] === "k" ? 1_000 : m[2] === "m" ? 1_000_000 : 1;
  const n = Number(m[1]) * factor;
  const whole = Math.round(n);
  // "1.5K" is 1,500, but "1.5" is not a number of tokens.
  if (Math.abs(n - whole) > 1e-6) return { ok: false };
  return whole >= 1 && whole <= MAX_TOKENS ? { ok: true, value: whole } : { ok: false };
}

export function formatTokenCount(n: number | null): string {
  if (n === null) return "";
  if (n >= 1_000_000 && n % 1_000_000 === 0) return `${n / 1_000_000}M`;
  if (n >= 1_000 && n % 1_000 === 0) return `${n / 1_000}K`;
  return String(n);
}

export function toDraft(m: AiModel): ModelDraft {
  return {
    id: m.id,
    name: m.name,
    context: formatTokenCount(m.context_window),
    output: formatTokenCount(m.max_output_tokens),
    efforts: m.efforts ? sortEfforts(m.efforts) : null,
    adaptive: m.adaptive_thinking,
  };
}

export function typedModel(id: string): AiModel {
  return { id, name: id, context_window: null, max_output_tokens: null, efforts: null, adaptive_thinking: null };
}

export function toModels(drafts: readonly ModelDraft[]): AiModel[] {
  return drafts
    .filter((d) => d.id.trim() !== "")
    .map((d) => {
      const id = d.id.trim();
      const ctx = parseTokenCount(d.context);
      const out = parseTokenCount(d.output);
      return {
        id,
        name: d.name.trim() || id,
        context_window: ctx.ok ? ctx.value : null,
        max_output_tokens: out.ok ? out.value : null,
        efforts: d.efforts ? sortEfforts(d.efforts) : null,
        adaptive_thinking: d.adaptive,
      };
    });
}

export interface ModelProblem {
  id?: "empty" | "duplicate";
  context?: "invalid";
  output?: "invalid";
}

export function validateModels(drafts: readonly ModelDraft[]): (ModelProblem | null)[] {
  const seen = new Set<string>();
  return drafts.map((d) => {
    const problem: ModelProblem = {};
    const id = d.id.trim();
    if (id === "") problem.id = "empty";
    else if (seen.has(id)) problem.id = "duplicate";
    seen.add(id);
    if (!parseTokenCount(d.context).ok) problem.context = "invalid";
    if (!parseTokenCount(d.output).ok) problem.output = "invalid";
    return Object.keys(problem).length ? problem : null;
  });
}

export function addModels(drafts: readonly ModelDraft[], incoming: readonly AiModel[]): ModelDraft[] {
  const rows = drafts.map((d) => ({ ...d }));
  for (const m of incoming) {
    const id = m.id.trim();
    if (!id) continue;
    const existing = rows.find((d) => d.id.trim() === id);
    if (existing) {
      if (existing.context.trim() === "") existing.context = formatTokenCount(m.context_window);
      if (existing.output.trim() === "") existing.output = formatTokenCount(m.max_output_tokens);
      fillCapabilities(existing, m);
    } else {
      rows.push(toDraft({ ...m, id, name: m.name.trim() || id }));
    }
  }
  return rows;
}

function fillCapabilities(row: ModelDraft, m: AiModel): boolean {
  const efforts = row.efforts === null && m.efforts !== null;
  const adaptive = row.adaptive === null && m.adaptive_thinking !== null;
  if (efforts) row.efforts = sortEfforts(m.efforts ?? []);
  if (adaptive) row.adaptive = m.adaptive_thinking;
  return efforts || adaptive;
}

export function withListedCapabilities(drafts: ModelDraft[], list: readonly AiModel[]): ModelDraft[] {
  let changed = false;
  const rows = drafts.map((d) => {
    const listed = list.find((m) => m.id === d.id.trim());
    if (!listed) return d;
    const row = { ...d };
    if (!fillCapabilities(row, listed)) return d;
    changed = true;
    return row;
  });
  return changed ? rows : drafts;
}

export function toggleEffort(current: readonly AiEffort[], effort: AiEffort, on: boolean): AiEffort[] {
  return sortEfforts(on ? [...current, effort] : current.filter((e) => e !== effort));
}

export function formatEfforts(levels: readonly AiEffort[], label: (e: AiEffort) => string, none: string): string {
  const sorted = sortEfforts(levels);
  if (sorted.length === 0) return none;
  const runs: AiEffort[][] = [];
  for (const e of sorted) {
    const run = runs[runs.length - 1];
    if (run && EFFORTS.indexOf(e) === EFFORTS.indexOf(run[run.length - 1]) + 1) run.push(e);
    else runs.push([e]);
  }
  return runs.map((r) => (r.length === 1 ? label(r[0]) : `${label(r[0])}–${label(r[r.length - 1])}`)).join(" · ");
}

/**
 * Its models only answer the judge's questions, so they have no token limits or thinking levels, which
 * the form hides and does not check.
 */
export function decisionDrafts(drafts: readonly ModelDraft[]): ModelDraft[] {
  return drafts.map((d) => ({ ...d, context: "", output: "", efforts: null, adaptive: null }));
}

export function removeModel(drafts: readonly ModelDraft[], id: string): ModelDraft[] {
  return drafts.filter((d) => d.id.trim() !== id);
}

export function parseModelIds(text: string): string[] {
  return [
    ...new Set(
      text
        .split(/[\s,;]+/)
        .map((x) => x.trim())
        .filter(Boolean),
    ),
  ];
}

export function matchesFilter(m: AiModel, filter: string): boolean {
  const words = filter.toLowerCase().split(/\s+/).filter(Boolean);
  if (words.length === 0) return true;
  const hay = `${m.id} ${m.name}`.toLowerCase();
  return words.every((w) => hay.includes(w));
}

export interface ModelChoice {
  ref: AiModelRef;
  providerName: string;
  model: AiModel;
}

function choicesOf(providers: readonly AiProviderView[]): ModelChoice[] {
  return providers.flatMap((p) =>
    p.models.map((model) => ({ ref: { provider_id: p.id, model_id: model.id }, providerName: p.name, model })),
  );
}

export function modelChoices(providers: readonly AiProviderView[]): ModelChoice[] {
  return choicesOf(providers.filter(chats));
}

export function judgeChoices(providers: readonly AiProviderView[]): ModelChoice[] {
  return choicesOf(providers);
}

export function sameRef(a: AiModelRef | null, b: AiModelRef | null): boolean {
  return a === b || (!!a && !!b && a.provider_id === b.provider_id && a.model_id === b.model_id);
}

export function sanitizeSettings(
  settings: AiSettingsView,
  providers: readonly AiProviderView[],
  searchProviders: readonly SearchProviderView[],
): AiSettingsView {
  const listed = (choices: ModelChoice[], ref: AiModelRef | null) =>
    ref && choices.some((c) => sameRef(c.ref, ref)) ? ref : null;
  const defaultModel = listed(modelChoices(providers), settings.default_model);
  const judgeModel = listed(judgeChoices(providers), settings.judge_model);
  const quickModel = listed(modelChoices(providers), settings.quick_model);
  const searchId =
    settings.search_provider_id && searchProviders.some((p) => p.id === settings.search_provider_id)
      ? settings.search_provider_id
      : null;
  return {
    default_model: defaultModel,
    default_effort: settings.default_effort,
    search_provider_id: searchId,
    native_search: settings.native_search,
    builtin_skill_enabled: settings.builtin_skill_enabled,
    custom_instructions: settings.custom_instructions,
    send_terminal_screen: settings.send_terminal_screen,
    text_size: settings.text_size,
    auto_compact_limit: settings.auto_compact_limit,
    judge_model: judgeModel,
    quick_model: quickModel,
    memory: settings.memory,
  };
}

export function firstModelRef(providers: readonly AiProviderView[]): AiModelRef | null {
  return modelChoices(providers)[0]?.ref ?? null;
}

export function resolveSettings(
  settings: AiSettingsView,
  providers: readonly AiProviderView[],
  searchProviders: readonly SearchProviderView[],
): AiSettingsView {
  const clean = sanitizeSettings(settings, providers, searchProviders);
  return clean.default_model ? clean : { ...clean, default_model: firstModelRef(providers) };
}

export function changedSettings(prev: AiSettingsView, next: AiSettingsView): Partial<AiSettingsView> | null {
  const patch: Partial<AiSettingsView> = {};
  if (!sameRef(prev.default_model, next.default_model)) patch.default_model = next.default_model;
  if (prev.default_effort !== next.default_effort) patch.default_effort = next.default_effort;
  if (prev.search_provider_id !== next.search_provider_id) patch.search_provider_id = next.search_provider_id;
  if (prev.native_search !== next.native_search) patch.native_search = next.native_search;
  if (prev.builtin_skill_enabled !== next.builtin_skill_enabled)
    patch.builtin_skill_enabled = next.builtin_skill_enabled;
  if (prev.custom_instructions !== next.custom_instructions) patch.custom_instructions = next.custom_instructions;
  if (prev.send_terminal_screen !== next.send_terminal_screen) patch.send_terminal_screen = next.send_terminal_screen;
  if (!sameRef(prev.judge_model, next.judge_model)) patch.judge_model = next.judge_model;
  if (!sameRef(prev.quick_model, next.quick_model)) patch.quick_model = next.quick_model;
  if (prev.memory !== next.memory) patch.memory = next.memory;
  if (prev.text_size !== next.text_size) patch.text_size = next.text_size;
  if (prev.auto_compact_limit !== next.auto_compact_limit) patch.auto_compact_limit = next.auto_compact_limit;
  return Object.keys(patch).length > 0 ? patch : null;
}

export const SEARCH_KINDS: readonly SearchKind[] = ["brave", "tavily", "searxng"];

/**
 * SearXNG is an instance the user runs, so it needs an address and no key; Brave and Tavily need a
 * key.
 */
export const searchNeedsUrl = (kind: SearchKind): boolean => kind === "searxng";

/** When a sync produced several, the chosen one wins, then the newest. */
export function searchProviderFor(
  list: readonly SearchProviderView[],
  kind: SearchKind,
  chosenId: string | null,
): SearchProviderView | null {
  const ofKind = list.filter((p) => p.kind === kind);
  return ofKind.find((p) => p.id === chosenId) ?? [...ofKind].sort((a, b) => b.updated_at - a.updated_at)[0] ?? null;
}

export const failureOf = (failure: AiTestFailure | null): AiTestFailure => failure ?? "other";
