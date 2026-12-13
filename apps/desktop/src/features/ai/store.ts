import { create } from "zustand";
import { useApp } from "@/app/store";
import type {
  AiConversationView,
  AiEntryView,
  AiFileChange,
  AiModelRef,
  AiPermissionMode,
  AiProviderView,
  AiSettingsView,
} from "@/ipc/types";
import type { Attachment, DiagnosticsAttachment, SelectionAttachment, SelectionState } from "@/lib/ai/attachments";
import type { EffortPick } from "@/lib/ai/effort";
import type { SideQuestion } from "./side";
import { approvalOf, type TurnOutcome, type TurnState } from "./turn";

export const HOME_SLOT = "home";

/**
 * Slots are keyed by tab id ("home" for the home tab), or by a background id for a conversation the tab no
 * longer shows, and a conversation lives in at most one slot.
 */
export interface Slot {
  conversationId: string | null;
  conversation: AiConversationView | null;
  entries: AiEntryView[];
  fileChanges: AiFileChange[];
  reverting: boolean;
  loading: boolean;
  loadFailed: boolean;
  compacting: boolean;
  model: AiModelRef | null;
  effort: EffortPick;
  effortIgnored: boolean;
  mode: AiPermissionMode;
  turn: TurnState | null;
  outcome: TurnOutcome | null;
  /** Rust runs a turn of this conversation that an earlier page started, so its events do not reach us. */
  remoteRunning: boolean;
  draft: string;
  extras: PendingAttachment[];
  /** Kept only in memory. */
  queued: QueuedMessage | null;
  mcpOff: string[];
  screen: boolean | null;
  reveal: string | null;
  side: SideQuestion | null;
}

export interface PendingAttachment {
  id: string;
  attachment: Attachment;
  command?: string;
}

export interface Draft {
  draft: string;
  extras: PendingAttachment[];
}

export type InputChip = DiagnosticsAttachment | SelectionAttachment;

/**
 * Once it goes back into the input area, `restore` puts back in their places the chips it took that are still
 * in `kept` (one removed from the queued message stays removed), and returns those whose place another chip
 * of their kind took meanwhile.
 */
export interface QueuedMessage {
  typed: string;
  chips: InputChip[];
  extras: PendingAttachment[];
  restore: (kept: readonly Attachment[]) => InputChip[];
}

export interface TabSelection extends SelectionState {
  hidden: number | null;
}

export const NO_SELECTION: TabSelection = { text: "", seq: 0, hidden: null };

export interface Catalog {
  providers: AiProviderView[];
  settings: AiSettingsView | null;
  loaded: boolean;
}

interface AiState {
  slots: Record<string, Slot>;
  background: Record<string, string>;
  catalog: Catalog;
  /** Kept until the app quits. */
  modes: Record<string, AiPermissionMode>;
  /** Kept until the app quits. */
  mcpOff: Record<string, string[]>;
  /** Kept until the app quits. */
  screens: Record<string, boolean>;
  /** Kept until the app quits. */
  allowed: Record<string, string[]>;
  /** Kept until the app quits. */
  drafts: Record<string, Draft>;
  selections: Record<string, TabSelection>;
  diagnostics: Record<string, DiagnosticsAttachment>;
  history: AiConversationView[] | null;
  historyFailed: boolean;
  forking: string[];
  focusTick: number;
  focusSelectAll: boolean;
}

export const useAi = create<AiState>(() => ({
  slots: {},
  background: {},
  catalog: { providers: [], settings: null, loaded: false },
  modes: {},
  mcpOff: {},
  screens: {},
  allowed: {},
  drafts: {},
  selections: {},
  diagnostics: {},
  history: null,
  historyFailed: false,
  forking: [],
  focusTick: 0,
  focusSelectAll: false,
}));

export function defaultMode(): AiPermissionMode {
  return useApp.getState().prefs.ai_permission_mode;
}

export function blankSlot(mode: AiPermissionMode = defaultMode(), draft = "", extras: PendingAttachment[] = []): Slot {
  return {
    conversationId: null,
    conversation: null,
    entries: [],
    fileChanges: [],
    reverting: false,
    loading: false,
    loadFailed: false,
    compacting: false,
    model: null,
    effort: null,
    effortIgnored: false,
    mode,
    turn: null,
    outcome: null,
    remoteRunning: false,
    draft,
    extras,
    queued: null,
    mcpOff: [],
    screen: null,
    reveal: null,
    side: null,
  };
}

export function sendsScreen(slot: Slot, settings: AiSettingsView | null): boolean {
  return slot.screen ?? settings?.send_terminal_screen ?? true;
}

export function getSlot(id: string): Slot {
  return useAi.getState().slots[id] ?? blankSlot();
}

export function patchSlot(id: string, patch: Partial<Slot> | ((slot: Slot) => Partial<Slot>)) {
  useAi.setState((st) => {
    const cur = st.slots[id] ?? blankSlot();
    const p = typeof patch === "function" ? patch(cur) : patch;
    return { slots: { ...st.slots, [id]: { ...cur, ...p } } };
  });
}

const generations = new Map<string, number>();

/** Changes each time the slot shows another conversation, so that work begun for one can tell it has left. */
export function slotGeneration(id: string): number {
  return generations.get(id) ?? 0;
}

export function setSlot(id: string, slot: Slot | null) {
  generations.set(id, slotGeneration(id) + 1);
  useAi.setState((st) => {
    const slots = { ...st.slots };
    if (slot) slots[id] = slot;
    else delete slots[id];
    return { slots };
  });
}

export function dropDraft(conversationId: string) {
  useAi.setState((st) => {
    if (!(conversationId in st.drafts)) return {};
    const drafts = { ...st.drafts };
    delete drafts[conversationId];
    return { drafts };
  });
}

export function saveDraft(conversationId: string, input: Pick<Slot, "draft" | "extras">) {
  if (!input.draft && input.extras.length === 0) {
    dropDraft(conversationId);
    return;
  }
  useAi.setState((st) => ({
    drafts: { ...st.drafts, [conversationId]: { draft: input.draft, extras: input.extras } },
  }));
}

export function takeDraft(conversationId: string): Draft {
  const saved = useAi.getState().drafts[conversationId];
  if (!saved) return { draft: "", extras: [] };
  dropDraft(conversationId);
  return saved;
}

export function patchDraft(conversationId: string, update: (draft: Draft) => Draft) {
  const cur = useAi.getState().drafts[conversationId] ?? { draft: "", extras: [] };
  saveDraft(conversationId, update(cur));
}

export function slotOf(conversationId: string): string | undefined {
  return Object.entries(useAi.getState().slots).find(([, s]) => s.conversationId === conversationId)?.[0];
}

export function tabOf(slotId: string): string {
  return useAi.getState().background[slotId] ?? slotId;
}

export function inBackground(slotId: string): boolean {
  return slotId in useAi.getState().background;
}

export type Activity = "idle" | "running" | "waiting";

export function slotActivity(slot: Slot | undefined): Activity {
  if (!slot) return "idle";
  if (approvalOf(slot.turn)) return "waiting";
  return slot.turn || slot.remoteRunning ? "running" : "idle";
}

export function tabActivity(st: Pick<AiState, "slots" | "background">, tabId: string): Activity {
  const left = Object.keys(st.background).filter((id) => st.background[id] === tabId);
  const all = [tabId, ...left].map((id) => slotActivity(st.slots[id]));
  return all.includes("waiting") ? "waiting" : all.includes("running") ? "running" : "idle";
}

export function conversationActivity(st: Pick<AiState, "slots">, conversationId: string): Activity {
  for (const s of Object.values(st.slots)) if (s.conversationId === conversationId) return slotActivity(s);
  return "idle";
}

/** A turn or a compaction finishes where it started. */
export function offersHomeConversation(slot: Slot, home: Slot | undefined): boolean {
  if (slot.conversationId || slot.entries.length > 0 || slot.turn || slot.compacting) return false;
  return !!home?.conversationId && home.entries.length > 0 && !home.turn && !home.remoteRunning && !home.compacting;
}

export function updateConversation(view: AiConversationView) {
  useAi.setState((st) => ({
    history: st.history?.some((c) => c.id === view.id)
      ? st.history.map((c) => (c.id === view.id ? view : c))
      : st.history
        ? [view, ...st.history]
        : null,
    slots: Object.fromEntries(
      Object.entries(st.slots).map(([k, s]) => [k, s.conversationId === view.id ? { ...s, conversation: view } : s]),
    ),
  }));
}
