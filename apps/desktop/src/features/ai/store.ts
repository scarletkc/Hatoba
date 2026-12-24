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
import { sideRunning, type SideQuestion } from "./side";
import { approvalOf, type RetryWait, type TurnOutcome, type TurnState } from "./turn";

export const HOME_SLOT = "home";

/**
 * Slots are keyed by tab id ("home" for the pages), or by a background id for a conversation the tab no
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
  /** Of the running compaction, whose request goes again. */
  compactRetry: RetryWait | null;
  model: AiModelRef | null;
  effort: EffortPick;
  effortIgnored: boolean;
  /** Null follows the default until the user picks a mode or sends a message. */
  mode: AiPermissionMode | null;
  turn: TurnState | null;
  outcome: TurnOutcome | null;
  /** Rust runs a turn or a compaction that an earlier page started, so its events do not reach us. */
  remoteRunning: boolean;
  draft: string;
  extras: PendingAttachment[];
  /** Kept only in memory. */
  queued: QueuedMessage | null;
  mcpOff: string[];
  screen: boolean | null;
  reveal: string | null;
  side: SideQuestion | null;
  /** Kept only in memory. */
  suggestion: Suggestion | null;
}

/** The message the model suggests the user sends next; `text` is null while the request runs. */
export interface Suggestion {
  id: number;
  conversationId: string;
  /** The reply it follows. A later entry, such as one a sync brings, outdates it. */
  reply: string;
  text: string | null;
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
  /** Unstored new-conversation drafts, keyed by tab id, kept until the tab or app closes. */
  newDrafts: Record<string, Draft>;
  selections: Record<string, TabSelection>;
  diagnostics: Record<string, DiagnosticsAttachment>;
  history: AiConversationView[] | null;
  historyFailed: boolean;
  forking: string[];
  /** The slot whose model menu was asked for from outside the input area, which clears it. */
  modelMenu: string | null;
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
  newDrafts: {},
  selections: {},
  diagnostics: {},
  history: null,
  historyFailed: false,
  forking: [],
  modelMenu: null,
  focusTick: 0,
  focusSelectAll: false,
}));

/** A component passes the default it subscribes to. */
export function slotMode(
  slot: Pick<Slot, "mode"> | undefined,
  byDefault: AiPermissionMode = useApp.getState().prefs.ai_permission_mode,
): AiPermissionMode {
  return slot?.mode ?? byDefault;
}

export function blankSlot(mode: AiPermissionMode | null = null, draft = "", extras: PendingAttachment[] = []): Slot {
  return {
    conversationId: null,
    conversation: null,
    entries: [],
    fileChanges: [],
    reverting: false,
    loading: false,
    loadFailed: false,
    compacting: false,
    compactRetry: null,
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
    suggestion: null,
  };
}

export function sendsScreen(slot: Pick<Slot, "screen">, settings: AiSettingsView | null): boolean {
  return slot.screen ?? settings?.send_terminal_screen ?? true;
}

export function getSlot(id: string): Slot {
  return useAi.getState().slots[id] ?? blankSlot();
}

let catalogEdits = 0;
let catalogSaving = 0;
let catalogReloadWaiting = false;
let catalogReloadFn: (() => Promise<void>) | null = null;

export function registerCatalogReload(fn: () => Promise<void>) {
  catalogReloadFn = fn;
}

/** Records a local AI-settings edit so an in-flight catalog read cannot overwrite it. */
export function noteAiSettingsEdit() {
  catalogEdits++;
}

export function beginAiSettingsSave() {
  catalogSaving++;
}

export function endAiSettingsSave(failed = false) {
  if (failed) catalogReloadWaiting = true;
  catalogSaving = Math.max(0, catalogSaving - 1);
  if (catalogSaving === 0 && catalogReloadWaiting) void catalogReloadFn?.();
}

export function catalogSyncState() {
  return {
    saving: catalogSaving,
    edits: catalogEdits,
    defer: () => {
      catalogReloadWaiting = true;
    },
    clearWaiting: () => {
      catalogReloadWaiting = false;
    },
  };
}

/**
 * A turn or a compaction runs, here or only in Rust since the window was reloaded. All that waits for the
 * assistant asks this: a message queues, Stop and Esc end what runs, and nothing else starts.
 */
export function isWorking(slot: Pick<Slot, "turn" | "remoteRunning" | "compacting"> | undefined): boolean {
  return !!slot && (!!slot.turn || slot.remoteRunning || slot.compacting);
}

/** Where the model's context starts: the last summary, or the first message while there is none. */
export function contextStartOf(slot: Pick<Slot, "conversation"> | undefined): string | null {
  return slot?.conversation?.context_start ?? null;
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

type DraftBucket = "drafts" | "newDrafts";

function dropDraftIn(bucket: DraftBucket, key: string) {
  useAi.setState((st) => {
    if (!(key in st[bucket])) return {};
    const next = { ...st[bucket] };
    delete next[key];
    return { [bucket]: next };
  });
}

function saveDraftIn(bucket: DraftBucket, key: string, input: Pick<Slot, "draft" | "extras">) {
  if (!input.draft && input.extras.length === 0) {
    dropDraftIn(bucket, key);
    return;
  }
  useAi.setState((st) => ({
    [bucket]: { ...st[bucket], [key]: { draft: input.draft, extras: input.extras } },
  }));
}

function takeDraftIn(bucket: DraftBucket, key: string): Draft {
  const saved = useAi.getState()[bucket][key];
  if (!saved) return { draft: "", extras: [] };
  dropDraftIn(bucket, key);
  return saved;
}

function patchDraftIn(bucket: DraftBucket, key: string, update: (draft: Draft) => Draft) {
  const cur = useAi.getState()[bucket][key] ?? { draft: "", extras: [] };
  saveDraftIn(bucket, key, update(cur));
}

export const dropDraft = (conversationId: string) => dropDraftIn("drafts", conversationId);
export const saveDraft = (conversationId: string, input: Pick<Slot, "draft" | "extras">) =>
  saveDraftIn("drafts", conversationId, input);
export const takeDraft = (conversationId: string) => takeDraftIn("drafts", conversationId);
export const patchDraft = (conversationId: string, update: (draft: Draft) => Draft) =>
  patchDraftIn("drafts", conversationId, update);

export const dropNewDraft = (tabId: string) => dropDraftIn("newDrafts", tabId);
export const saveNewDraft = (tabId: string, input: Pick<Slot, "draft" | "extras">) =>
  saveDraftIn("newDrafts", tabId, input);
export const takeNewDraft = (tabId: string) => takeDraftIn("newDrafts", tabId);
export const patchNewDraft = (tabId: string, update: (draft: Draft) => Draft) =>
  patchDraftIn("newDrafts", tabId, update);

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
  return isWorking(slot) ? "running" : "idle";
}

/** Whether closing Hatoba would cut off a turn, one that waits for an approval too, a compaction or a side question. */
export function assistantUnfinished(): boolean {
  return Object.values(useAi.getState().slots).some((s) => isWorking(s) || sideRunning(s.side));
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

/** Unset for a new conversation until its first message is stored, and for one that nothing here has loaded. */
export function conversationTitle(st: Pick<AiState, "slots" | "history">, conversationId: string): string | undefined {
  const slot = Object.values(st.slots).find((s) => s.conversationId === conversationId);
  return (slot?.conversation ?? st.history?.find((c) => c.id === conversationId))?.title;
}

/** A turn or a compaction finishes where it started. */
export function offersHomeConversation(slot: Slot | undefined, home: Slot | undefined): boolean {
  if (slot && (slot.conversationId || slot.entries.length > 0 || isWorking(slot))) return false;
  return !!home?.conversationId && home.entries.length > 0 && !isWorking(home);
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
