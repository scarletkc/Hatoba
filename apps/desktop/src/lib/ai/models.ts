import type { AiConversationView, AiEntryView, AiModel, AiModelRef, AiProviderView, AiSettingsView } from "@/ipc/types";

export function sameModel(a: AiModelRef | null | undefined, b: AiModelRef | null | undefined): boolean {
  return !!a && !!b && a.provider_id === b.provider_id && a.model_id === b.model_id;
}

export function chats(provider: AiProviderView): boolean {
  return provider.protocol !== "system_one";
}

export function findModel(
  providers: AiProviderView[],
  ref: AiModelRef | null | undefined,
): { provider: AiProviderView; model: AiModel } | null {
  if (!ref) return null;
  const provider = providers.find((p) => p.id === ref.provider_id);
  const model = provider?.models.find((m) => m.id === ref.model_id);
  return provider && model ? { provider, model } : null;
}

/** Rust answers every call of a judge that is gone with `unavailable`, so the card always asks. */
export function judgeChosen(providers: AiProviderView[], settings: AiSettingsView | null): boolean {
  return !!findModel(providers, settings?.judge_model);
}

export function hasModels(providers: AiProviderView[]): boolean {
  return providers.some((p) => chats(p) && p.models.length > 0);
}

export function lastModel(entries: AiEntryView[]): AiModelRef | null {
  for (let i = entries.length - 1; i >= 0; i--) {
    const e = entries[i];
    if (e.role === "assistant") return { provider_id: e.provider_id, model_id: e.model_id };
  }
  return null;
}

export function conversationModel(
  entries: AiEntryView[],
  providers: AiProviderView[],
  settings: AiSettingsView | null,
  chosen: AiModelRef | null = null,
): AiModelRef | null {
  for (const ref of [chosen, lastModel(entries), settings?.default_model ?? null]) {
    const found = findModel(providers, ref);
    if (found && chats(found.provider)) return ref;
  }
  const first = providers.find((p) => chats(p) && p.models.length > 0);
  return first ? { provider_id: first.id, model_id: first.models[0].id } : null;
}

export function sortConversations(list: AiConversationView[]): AiConversationView[] {
  return [...list].sort((a, b) => Number(b.pinned) - Number(a.pinned) || b.last_activity - a.last_activity);
}
