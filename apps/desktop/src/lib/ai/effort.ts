import type { MessageKey } from "@/i18n";
import type { AiConversationView, AiEffort, AiModel, AiSettingsView } from "@/ipc/types";

/*
 * Rust decides what a request sends (`ModelSpec::effort_for` in hatoba-ai); these mirror it so
 * the selector shows the level a message is sent at.
 */

export const EFFORTS: readonly AiEffort[] = ["low", "medium", "high", "xhigh", "max"];

export const UNKNOWN_EFFORTS: readonly AiEffort[] = ["low", "medium", "high"];

export type EffortPick = AiEffort | "default" | null;

const rank = (e: AiEffort) => EFFORTS.indexOf(e);

export const effortKey = (effort: AiEffort | null): MessageKey => `ai.effort.${effort ?? "default"}`;

export function modelEfforts(model: AiModel | null | undefined): readonly AiEffort[] {
  return model?.efforts ?? UNKNOWN_EFFORTS;
}

export function effectiveEffort(chosen: AiEffort | null, offered: readonly AiEffort[]): AiEffort | null {
  if (!chosen) return null;
  let best: AiEffort | null = null;
  for (const e of offered) if (rank(e) <= rank(chosen) && (best === null || rank(e) > rank(best))) best = e;
  return best;
}

export function sortEfforts(list: readonly AiEffort[]): AiEffort[] {
  return EFFORTS.filter((e) => list.includes(e));
}

export function chosenEffort(
  pick: EffortPick,
  conversationId: string | null,
  conversation: AiConversationView | null,
  settings: AiSettingsView | null,
): AiEffort | null {
  if (pick === "default") return null;
  if (pick) return pick;
  if (conversationId) return conversation?.effort ?? null;
  return settings?.default_effort ?? null;
}
