import { useTabs, type TabSource } from "@/app/tabs";
import {
  connectHost,
  connectTarget,
  connectTelnetHost,
  connectTelnetTarget,
  openLocalTerminal,
} from "@/session/connect";
import { api, toAppError } from "@/ipc/api";
import type { AiEffort, AiModelRef, AiPermissionMode, NotificationTarget } from "@/ipc/types";
import { resetAllowances } from "../rules/allowances";
import {
  blankSlot,
  defaultMode,
  dropDraft,
  dropNewDraft,
  getSlot,
  HOME_SLOT,
  inBackground,
  offersHomeConversation,
  patchNewDraft,
  patchSlot,
  saveDraft,
  saveNewDraft,
  setSlot,
  slotOf,
  tabOf,
  takeDraft,
  takeNewDraft,
  useAi,
  type Slot,
} from "../store";
import { focusInput, toggleAiPanel } from "./panel";
import { giveBackQueued } from "./queued";
import { lastChange, noteChange, rooms, runners } from "./runner";
import { stopSideQuestion } from "./sideQuestions";

let backgroundSeq = 0;

function release(slotId: string) {
  noteChange(slotId);
  stopSideQuestion(slotId);
  if (slotWorking(slotId)) {
    toBackground(slotId);
  } else {
    giveBackQueued(slotId);
    const leaving = getSlot(slotId);
    if (leaving.conversationId) saveDraft(leaving.conversationId, leaving);
    else if (leaving.draft || leaving.extras.length > 0) saveNewDraft(tabOf(slotId), leaving);
  }
}

/** Its tools still act on that tab, and its approval card waits there until the conversation is shown again. */
function toBackground(slotId: string) {
  const id = `bg-${++backgroundSeq}`;
  const source = getSlot(slotId);
  useAi.setState((st) => ({
    slots: { ...st.slots, [id]: { ...source, side: null, reveal: null } },
    background: { ...st.background, [id]: tabOf(slotId) },
  }));
  const runner = runners.get(slotId);
  if (runner) {
    runners.delete(slotId);
    runner.slotId = id;
    runners.set(id, runner);
  }
}

function joinInput(
  first: Pick<Slot, "draft" | "extras">,
  then: Pick<Slot, "draft" | "extras">,
): Pick<Slot, "draft" | "extras"> {
  const draft = !first.draft.trim() ? then.draft : then.draft.trim() ? `${first.draft}\n\n${then.draft}` : first.draft;
  return { draft, extras: [...first.extras, ...then.extras] };
}

export function clearBackground(id: string) {
  const left = getSlot(id);
  const tab = tabOf(id);
  dropBackground(id);
  if (tab in useAi.getState().slots) {
    if (!getSlot(tab).conversationId) patchSlot(tab, (s) => joinInput(left, s));
    else patchNewDraft(tab, (d) => joinInput(left, d));
  }
}

function dropBackground(id: string) {
  lastChange.delete(id);
  reloadSeq.delete(id);
  reloadInFlight.delete(id);
  useAi.setState((st) => {
    const slots = { ...st.slots };
    const background = { ...st.background };
    delete slots[id];
    delete background[id];
    return { slots, background };
  });
}

/** Also stops a turn an earlier page started. */
export function stopSlot(slotId: string) {
  const runner = runners.get(slotId);
  const { remoteRunning, conversationId } = getSlot(slotId);
  if (runner) runner.abandon();
  else if (remoteRunning && conversationId) void api.ai_stop(conversationId).catch(() => {});
  stopSideQuestion(slotId);
  giveBackQueued(slotId);
}

function resetToNewDraft(slotId: string) {
  const { draft, extras } = takeNewDraft(tabOf(slotId));
  setSlot(slotId, blankSlot(defaultMode(), draft, extras));
}

export function clearSlot(slotId: string) {
  invalidateReload(slotId);
  const id = getSlot(slotId).conversationId;
  if (id) dropDraft(id);
  if (inBackground(slotId)) dropBackground(slotId);
  else resetToNewDraft(slotId);
}

export function newConversation(slotId: string) {
  release(slotId);
  resetToNewDraft(slotId);
  focusInput();
}

export const remoteStops = new Set<string>();

const reloadSeq = new Map<string, number>();
const reloadInFlight = new Set<string>();

export function isReloadingSlot(slotId: string): boolean {
  return reloadInFlight.has(slotId);
}

function invalidateReload(slotId: string) {
  reloadSeq.set(slotId, (reloadSeq.get(slotId) ?? 0) + 1);
  reloadInFlight.delete(slotId);
}

function deepEqual(a: unknown, b: unknown): boolean {
  if (a === b) return true;
  if (a == null || b == null || typeof a !== "object" || typeof b !== "object") return false;
  if (Array.isArray(a)) {
    if (!Array.isArray(b) || a.length !== b.length) return false;
    for (let i = 0; i < a.length; i++) if (!deepEqual(a[i], b[i])) return false;
    return true;
  }
  if (Array.isArray(b)) return false;
  const ao = a as Record<string, unknown>;
  const bo = b as Record<string, unknown>;
  const keys = Object.keys(ao);
  if (keys.length !== Object.keys(bo).length) return false;
  for (let i = 0; i < keys.length; i++) {
    const k = keys[i];
    if (!Object.prototype.hasOwnProperty.call(bo, k) || !deepEqual(ao[k], bo[k])) return false;
  }
  return true;
}

function reuseByKey<T>(prev: T[], next: T[], keyOf: (item: T) => string): T[] {
  if (prev.length === 0) return next.length === 0 ? prev : next;
  const old = new Map(prev.map((item) => [keyOf(item), item]));
  let same = prev.length === next.length;
  const merged = next.map((item, i) => {
    const before = old.get(keyOf(item));
    if (before && deepEqual(before, item)) {
      if (prev[i] !== before) same = false;
      return before;
    }
    same = false;
    return item;
  });
  return same ? prev : merged;
}

export async function reloadSlot(slotId: string) {
  const id = getSlot(slotId).conversationId;
  if (!id) return;
  const mine = (reloadSeq.get(slotId) ?? 0) + 1;
  reloadSeq.set(slotId, mine);
  reloadInFlight.add(slotId);
  try {
    const detail = await api.ai_conversation_get(id);
    if (reloadSeq.get(slotId) !== mine || getSlot(slotId).conversationId !== id) return;
    // A turn an earlier page started ended on its own, and nothing tells how, so its queued message goes back.
    // A poll that sees the end of one the user is stopping leaves it to the stop, which sends it.
    const remoteEnded = getSlot(slotId).remoteRunning && !detail.running && !remoteStops.has(id);
    patchSlot(slotId, (s) => ({
      conversation: deepEqual(s.conversation, detail.conversation) ? s.conversation : detail.conversation,
      entries: s.turn ? s.entries : reuseByKey(s.entries, detail.entries, (e) => e.entry_id),
      fileChanges: reuseByKey(s.fileChanges, detail.file_changes, (c) => `${c.response_id}:${c.tool_call_id}`),
      loading: false,
      loadFailed: false,
      remoteRunning: detail.running && !runners.has(slotId),
    }));
    if (remoteEnded) giveBackQueued(slotId);
  } catch (e) {
    if (reloadSeq.get(slotId) !== mine || getSlot(slotId).conversationId !== id) return;
    if (toAppError(e).code === "not_found") {
      giveBackQueued(slotId);
      clearSlot(slotId);
      return;
    }
    patchSlot(slotId, { loading: false, loadFailed: true });
  } finally {
    if (reloadSeq.get(slotId) === mine) reloadInFlight.delete(slotId);
  }
}

export function slotWorking(slotId: string): boolean {
  const s = getSlot(slotId);
  return !!s.turn || s.remoteRunning || s.compacting || runners.has(slotId);
}

export function slotBusy(slotId: string): boolean {
  return slotWorking(slotId) || getSlot(slotId).reverting;
}

export function conversationBusy(id: string): boolean {
  const slotId = slotOf(id);
  return !!slotId && slotBusy(slotId);
}

/**
 * A running turn moves with it, but it never uses the terminal of a tab it moved to: its runner stays pinned
 * to the tab it started on.
 */
function moveSlot(from: string, to: string) {
  noteChange(from);
  noteChange(to);
  invalidateReload(from);
  invalidateReload(to);
  const source = getSlot(from);
  const runner = runners.get(from);
  setSlot(to, source);
  if (inBackground(from)) dropBackground(from);
  else resetToNewDraft(from);
  if (runner) {
    runners.delete(from);
    runner.slotId = to;
    runners.set(to, runner);
  }
}

/**
 * One that is busy in another tab stays there, since its turn acts on that tab's terminal: its tab comes to
 * the front instead, and shows it when it went on in that tab's background.
 */
export async function openConversation(slotId: string, id: string, reveal: string | null = null) {
  const current = getSlot(slotId);
  if (current.conversationId === id) {
    if (reveal) patchSlot(slotId, { reveal });
    return;
  }
  const from = slotOf(id);
  const owner = from ? tabOf(from) : null;
  if (from && owner && owner !== slotId && slotBusy(from)) {
    useTabs.getState().activate(owner);
    if (from !== owner) return openConversation(owner, id, reveal);
    if (reveal) patchSlot(from, { reveal });
    return;
  }
  release(slotId);
  if (from && from !== slotId) {
    moveSlot(from, slotId);
    if (reveal) patchSlot(slotId, { reveal });
    return;
  }
  const st = useAi.getState();
  const known = st.history?.find((c) => c.id === id) ?? null;
  const { draft, extras } = takeDraft(id);
  setSlot(slotId, {
    ...blankSlot(st.modes[id] ?? defaultMode(), draft, extras),
    conversationId: id,
    conversation: known,
    loading: true,
    mcpOff: st.mcpOff[id] ?? [],
    screen: st.screens[id] ?? null,
    reveal,
  });
  await reloadSlot(slotId);
}

export function openNotified({ tab, conversation_id }: NotificationTarget) {
  const tabs = useTabs.getState();
  const from = conversation_id ? slotOf(conversation_id) : undefined;
  if (from && conversation_id) {
    const owner = tabOf(from);
    tabs.activate(owner);
    if (from !== owner) void openConversation(owner, conversation_id);
    toggleAiPanel(true);
  } else if (tab && (tab === HOME_SLOT || tabs.tabs.some((x) => x.id === tab))) {
    tabs.activate(tab);
  }
}

export async function connectConversation(source: TabSource | "local") {
  const before = new Set(useTabs.getState().tabs.map((x) => x.id));
  if (source !== "local" && source.telnet) {
    if (source.telnet.hostId !== null) connectTelnetHost(source.telnet.hostId);
    else connectTelnetTarget(source.telnet.address, source.telnet.port);
  } else
    await (source === "local" || source.local
      ? openLocalTerminal()
      : source.hostId !== null
        ? connectHost(source.hostId)
        : connectTarget(source.target));
  const tab = useTabs.getState().tabs.find((x) => !before.has(x.id));
  if (tab) moveSlot(HOME_SLOT, tab.id);
}

/** Not while the home conversation is busy, since its turn finishes there. */
export function continueHomeConversation(tabId: string): boolean {
  if (tabId === HOME_SLOT || slotBusy(HOME_SLOT) || slotBusy(tabId)) return false;
  if (!offersHomeConversation(getSlot(tabId), useAi.getState().slots[HOME_SLOT])) return false;
  const cur = getSlot(tabId);
  if (cur.draft || cur.extras.length > 0) saveNewDraft(tabId, cur);
  moveSlot(HOME_SLOT, tabId);
  focusInput();
  return true;
}

export function detachSlot(slotId: string) {
  invalidateReload(slotId);
  stopSideQuestion(slotId);
  const current = getSlot(slotId);
  if (current.conversationId) saveDraft(current.conversationId, current);
  dropNewDraft(slotId);
  stopSlot(slotId);
  setSlot(slotId, null);
  lastChange.delete(slotId);
  reloadSeq.delete(slotId);
  for (const [id, tab] of Object.entries(useAi.getState().background)) {
    if (tab !== slotId) continue;
    const bg = getSlot(id);
    if (bg.conversationId) saveDraft(bg.conversationId, bg);
    stopSlot(id);
    dropBackground(id);
  }
  // Its stopped turns keep their own room until their calls settle.
  rooms.delete(slotId);
  useAi.setState((st) => {
    if (!st.selections[slotId] && !st.diagnostics[slotId]) return {};
    const selections = { ...st.selections };
    const diagnostics = { ...st.diagnostics };
    delete selections[slotId];
    delete diagnostics[slotId];
    return { selections, diagnostics };
  });
}

/** Locking stops every turn in Rust. */
export function resetForLock() {
  for (const runner of [...runners.values()]) runner.dispose();
  runners.clear();
  resetAllowances();
  for (const id of Object.keys(useAi.getState().slots)) {
    invalidateReload(id);
    giveBackQueued(id);
  }
  useAi.setState((st) => ({
    history: null,
    slots: Object.fromEntries(
      Object.entries(st.slots).map(([id, s]) => [
        id,
        // File changes name servers and paths: conversation plaintext too.
        {
          ...s,
          conversation: null,
          entries: [],
          fileChanges: [],
          reverting: false,
          turn: null,
          outcome: null,
          effortIgnored: false,
          remoteRunning: false,
          compacting: false,
          side: null,
          loading: !!s.conversationId,
        },
      ]),
    ),
  }));
}

export function reloadAll() {
  for (const id of Object.keys(useAi.getState().slots)) void reloadSlot(id);
}

export function setSlotMode(slotId: string, mode: AiPermissionMode) {
  const id = getSlot(slotId).conversationId;
  patchSlot(slotId, { mode });
  if (id) useAi.setState((st) => ({ modes: { ...st.modes, [id]: mode } }));
}

export function setSlotModel(slotId: string, model: AiModelRef) {
  patchSlot(slotId, { model, effortIgnored: false });
}

export function setSlotEffort(slotId: string, effort: AiEffort | "default") {
  patchSlot(slotId, { effort, effortIgnored: false });
}

export function setMcpServerOff(slotId: string, serverId: string, off: boolean) {
  const slot = getSlot(slotId);
  const mcpOff = off
    ? [...slot.mcpOff.filter((x) => x !== serverId), serverId]
    : slot.mcpOff.filter((x) => x !== serverId);
  patchSlot(slotId, { mcpOff });
  const id = slot.conversationId;
  if (id) useAi.setState((st) => ({ mcpOff: { ...st.mcpOff, [id]: mcpOff } }));
}

export function setSlotScreen(slotId: string, on: boolean) {
  const id = getSlot(slotId).conversationId;
  patchSlot(slotId, { screen: on });
  if (id) useAi.setState((st) => ({ screens: { ...st.screens, [id]: on } }));
}
