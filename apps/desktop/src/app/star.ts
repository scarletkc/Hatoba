import { useEffect, useReducer } from "react";
import { create } from "zustand";
import { api } from "@/ipc/api";
import type { StarPrompt } from "@/ipc/types";
import { useVaultData } from "./data";
import { useTabs } from "./tabs";

export const STAR_PROMPT_DELAY_MS = 24 * 60 * 60 * 1000;

interface StarPromptState {
  prompt: StarPrompt | null;
  load(): Promise<void>;
  finish(): void;
}

let loading: Promise<void> | null = null;

export const useStarPrompt = create<StarPromptState>((set, get) => ({
  prompt: null,
  load: () => {
    loading ??= api.star_prompt_get().then(
      (prompt) => set({ prompt }),
      () => {
        loading = null;
      },
    );
    return loading;
  },
  finish: () => {
    const { prompt } = get();
    if (prompt) set({ prompt: { ...prompt, done: true } });
    void api.star_prompt_done().catch(() => {});
  },
}));

/**
 * A saved host keeps the time this device last connected to it. The tabs add what no host records, such
 * as a target typed into the search box, for this launch only.
 */
export function useHasConnected(): boolean {
  const thisLaunch = useTabs((st) => st.connectedOnce);
  const recorded = useVaultData(
    (st) =>
      st.hosts.some((h) => h.last_connected_at !== null) || st.telnetHosts.some((h) => h.last_connected_at !== null),
  );
  return thisLaunch || recorded;
}

export function starPromptDue(prompt: StarPrompt | null, connected: boolean, now: number): boolean {
  return prompt !== null && !prompt.done && connected && now - prompt.first_seen_at >= STAR_PROMPT_DELAY_MS;
}

/** A timer renders again when the day is up, since no state changes then. */
export function useStarPromptDue(connected: boolean): boolean {
  const prompt = useStarPrompt((s) => s.prompt);
  const [, recheck] = useReducer((n: number) => n + 1, 0);
  const dueAt = prompt && !prompt.done ? prompt.first_seen_at + STAR_PROMPT_DELAY_MS : null;
  useEffect(() => {
    const wait = dueAt === null ? 0 : dueAt - Date.now();
    if (wait <= 0) return;
    const timer = setTimeout(recheck, wait);
    return () => clearTimeout(timer);
  }, [dueAt]);
  return starPromptDue(prompt, connected, Date.now());
}
