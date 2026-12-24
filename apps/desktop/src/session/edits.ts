import { create } from "zustand";
import { toast } from "@hatoba/ui";
import { errorMessage } from "@/app/errors";
import { useApp } from "@/app/store";
import { useTabs, type SessionTab } from "@/app/tabs";
import { t } from "@/i18n";
import { api, toAppError } from "@/ipc/api";
import type { RemoteEditEvent, RemoteEditView } from "@/ipc/types";

interface EditsState {
  items: Record<string, RemoteEditView>;
  /** Edits whose question the user put off; each asks again once its state changes and comes back. */
  deferred: Record<string, true>;
  handle(event: RemoteEditEvent): void;
  load(list: RemoteEditView[], skip?: ReadonlySet<string>): void;
  defer(editId: string, deferred: boolean): void;
}

export const useEdits = create<EditsState>((set) => ({
  items: {},
  deferred: {},
  handle: ({ edit_id, edit }) =>
    set((s) => {
      const { [edit_id]: _gone, ...items } = s.items;
      const { [edit_id]: _put, ...deferred } = s.deferred;
      const keep = edit && edit.state === s.items[edit_id]?.state && s.deferred[edit_id];
      return { items: edit ? { ...items, [edit_id]: edit } : items, deferred: keep ? s.deferred : deferred };
    }),
  load: (list, skip) =>
    set((s) => {
      if (!skip || skip.size === 0) return { items: Object.fromEntries(list.map((e) => [e.edit_id, e])) };
      const items: Record<string, RemoteEditView> = {};
      for (const e of list) {
        if (!skip.has(e.edit_id)) items[e.edit_id] = e;
      }
      for (const id of skip) {
        if (id in s.items) items[id] = s.items[id];
      }
      return { items };
    }),
  defer: (editId, deferred) =>
    set((s) => {
      const { [editId]: _put, ...rest } = s.deferred;
      return { deferred: deferred ? { ...s.deferred, [editId]: true } : rest };
    }),
}));

let listening: Promise<unknown> | null = null;
let loading: Promise<void> | null = null;
let loaded = false;
const seen = new Set<string>();

/** Follows the files in editing, those that a reload left included. After a failure the next call tries again. */
export function loadEdits(): Promise<void> {
  // Listening first, so no change between the two is lost; any id touched meanwhile wins over the snapshot.
  listening ??= api
    .listen("sftp://edit", (ev) => {
      if (!loaded) seen.add(ev.edit_id);
      useEdits.getState().handle(ev);
    })
    .catch((e: unknown) => {
      listening = null;
      throw e;
    });
  loading ??= listening
    .then(() => api.sftp_edit_list())
    .then((list) => {
      loaded = true;
      useEdits.getState().load(list, seen);
      seen.clear();
    })
    .catch((e: unknown) => {
      loading = null;
      throw e;
    });
  return loading;
}

/** With `hostIds`, all that name one host, also the edits left since a reload of tabs on it. */
export function tabEdits(
  items: Record<string, RemoteEditView>,
  tabId: string,
  hostIds: readonly string[] = [],
): RemoteEditView[] {
  return Object.values(items)
    .filter((e) => e.tab_id === tabId || (e.session !== "tab" && hostIds.includes(e.host_id)))
    .sort((a, b) => a.edit_id.localeCompare(b.edit_id));
}

export const unsent = (e: RemoteEditView) => e.state !== "saved";

const ofOneTab = (edits: RemoteEditView[]) => edits.filter((e) => e.tab_id === edits[0].tab_id);

/** The saves held at an unlock that one question asks about: those of the open tabs, then of each closed one. */
export function heldSaves({ items }: Pick<EditsState, "items">): RemoteEditView[] {
  const held = Object.values(items).filter((e) => e.held && e.session !== "lost");
  const open = held.filter((e) => e.session === "tab");
  return open.length > 0 ? open : ofOneTab(held);
}

/**
 * The edits of one tab that a reload closed, whose saves wait for an answer: no tab shows them. A conflict
 * and a save held at an unlock have their own questions, which offer to upload, so here they wait only when
 * the session has closed too.
 */
export function leftUnsent({ items, deferred }: Pick<EditsState, "items" | "deferred">): RemoteEditView[] {
  const waiting = Object.values(items).filter(
    (e) =>
      !deferred[e.edit_id] &&
      (e.session === "lost"
        ? e.held || (unsent(e) && e.state !== "uploading")
        : e.session === "kept" && !e.held && (e.state === "failed" || e.state === "pending")),
  );
  return ofOneTab(waiting);
}

/** Whether an upload can go out now: over the tab's connection, or the session kept since a reload. */
export const canUpload = (e: RemoteEditView, tabs: SessionTab[] = useTabs.getState().tabs) =>
  e.session === "tab" ? tabs.find((x) => x.id === e.tab_id)?.status === "connected" : e.session === "kept";

/** Whether the copy holds a save the server does not have, also one not noticed yet. */
const isChanged = (e: RemoteEditView) => api.sftp_edit_changed(e.edit_id).catch(() => true);

export function editSessionChanged(tabId: string, sessionId: string) {
  const items = useEdits.getState().items;
  if (Object.values(items).some((e) => e.tab_id === tabId))
    void api.sftp_edit_session(tabId, sessionId).catch(() => {});
}

function failMessage(e: unknown, name: string): string {
  return toAppError(e).code === "editor" ? t("sftp.edit.noEditor", { name }) : errorMessage(t, e);
}

export async function editFile(
  tab: { id: string; sessionId: string; hostId: string; host: string },
  path: string,
  name: string,
) {
  try {
    await api.sftp_edit_open(tab.id, tab.sessionId, tab.hostId, tab.host, path);
  } catch (e) {
    toast(failMessage(e, name), "error");
  }
}

export async function reopenEdit(edit: RemoteEditView) {
  try {
    await api.sftp_edit_reopen(edit.edit_id);
  } catch (e) {
    toast(failMessage(e, edit.name), "error");
  }
}

export async function uploadEdit(edit: RemoteEditView, overwrite: boolean) {
  await api.sftp_edit_upload(edit.edit_id, overwrite).catch(() => {});
}

export async function discardEdit(edit: RemoteEditView) {
  try {
    await api.sftp_edit_discard(edit.edit_id);
  } catch (e) {
    toast(errorMessage(t, e), "error");
  }
}

export type UnsentChoice = "upload" | "discard";
/** What Hatoba closes for. */
export type Closing = "quit" | "update";

interface UnsentAsk {
  edits: RemoteEditView[];
  canUpload: boolean;
  closing: Closing | null;
  resolve(choice: UnsentChoice | null): void;
}

export const useUnsentAsk = create<{ pending: UnsentAsk | null }>(() => ({ pending: null }));

export function askUnsent(
  edits: RemoteEditView[],
  canUpload: boolean,
  closing: Closing | null = null,
): Promise<UnsentChoice | null> {
  useUnsentAsk.getState().pending?.resolve(null);
  return new Promise((resolve) =>
    useUnsentAsk.setState({
      pending: {
        edits,
        canUpload,
        closing,
        resolve: (choice) => {
          useUnsentAsk.setState({ pending: null });
          resolve(choice);
        },
      },
    }),
  );
}

export async function stopEditing(edit: RemoteEditView, connected: boolean) {
  let upload = true;
  if (unsent(edit)) {
    const choice = await askUnsent([edit], connected);
    if (!choice) return;
    upload = choice === "upload";
  }
  const ended = await api.sftp_edit_stop(edit.edit_id, upload).catch(() => false);
  // Still uploading means a conflict or a failure that the edit now shows.
  if (!ended && upload && connected && useEdits.getState().items[edit.edit_id]?.state === "failed")
    toast(t("sftp.edit.notUploaded", { n: 1 }), "error");
}

function allDone(done: boolean[]): boolean {
  const left = done.filter((ok) => !ok).length;
  if (left > 0) toast(t("sftp.edit.notUploaded", { n: left }), "error");
  return left === 0;
}

/**
 * False keeps the tab open: the question was cancelled, or a save could not upload (a conflict asks
 * then).
 */
export async function endTabEdits(tabId: string, connected: boolean): Promise<boolean> {
  const edits = tabEdits(useEdits.getState().items, tabId);
  if (edits.length === 0) return true;
  // Connected, a save not noticed yet uploads as editing stops; disconnected, it would be lost, so the
  // copies are asked about it first.
  const changed = connected ? edits.map(unsent) : await Promise.all(edits.map((e) => unsent(e) || isChanged(e)));
  const waiting = edits.filter((_, i) => changed[i]);
  let upload = connected;
  if (waiting.length > 0) {
    const choice = await askUnsent(waiting, connected);
    if (!choice) return false;
    upload = choice === "upload";
  }
  // The answer is for the listed copies; a save of another not noticed yet uploads.
  const ended = await Promise.all(
    edits.map((e, i) => api.sftp_edit_stop(e.edit_id, changed[i] ? upload : connected).catch(() => false)),
  );
  return allDone(ended);
}

/**
 * After the unlock: copies whose last save did not upload, which may have been made behind the lock
 * screen. Editing goes on either way; Discard downloads the server's file into the copy again, or ends
 * editing when there is no whole file to get: the tab is disconnected, or an upload stopped partway. After
 * a reload: copies whose tab is gone, whose editing the answer ends.
 */
export async function settleSaves(edits: RemoteEditView[], choice: UnsentChoice) {
  await Promise.all(
    edits.map((e) =>
      choice === "upload"
        ? uploadEdit(e, false)
        : e.session === "tab" && canUpload(e) && !e.partial
          ? discardEdit(e)
          : api.sftp_edit_stop(e.edit_id, false).catch(() => false),
    ),
  );
}

async function uploadSave(edit: RemoteEditView): Promise<boolean> {
  // An upload that was already running may have sent it.
  if (!(await isChanged(edit))) return true;
  return api.sftp_edit_upload(edit.edit_id, false).then(
    () => true,
    () => false,
  );
}

/**
 * Asks about the saves that closing Hatoba would lose, since it deletes the copies. False keeps it open:
 * the question was cancelled, or a save could not upload. Only what is discarded stops being edited: an
 * update can still be cancelled or fail, and the editors stay open. Behind the lock screen, where only
 * quitting asks, saves can only be discarded. Rejects when the files in editing can't be listed.
 */
export async function settleUnsent(closing: Closing, calledOff = () => false): Promise<boolean> {
  // Right after a reload the store is still empty, whatever is edited.
  await loadEdits();
  const answered = new Set<string>();
  // Again after each answer: a file may have been saved meanwhile, even behind the lock screen.
  for (;;) {
    const edits = Object.values(useEdits.getState().items);
    // The state shown for an answered one may lag behind its upload, so only its copy counts.
    const changed = await Promise.all(edits.map((e) => (unsent(e) && !answered.has(e.edit_id)) || isChanged(e)));
    let waiting = edits.filter((_, i) => changed[i]);
    // Quitting, which the user asked for last, ends the update as well.
    if (closing === "update" && useUnsentAsk.getState().pending?.closing === "quit") return false;
    // Only now: reading the copies waits for an upload that is under way.
    if (calledOff()) return false;
    if (waiting.length === 0) return true;
    // Those whose session has ended can't upload, and get a question of their own, which offers the editor.
    // The one over the lock screen says the same about all.
    const uploadable = waiting.filter((e) => e.session !== "lost");
    if (uploadable.length > 0 && useApp.getState().phase === "unlocked") waiting = uploadable;
    // Upload sends what it can; a copy whose tab is disconnected keeps Hatoba open, and closing it
    // again asks about that one alone.
    const choice = await askUnsent(
      waiting,
      waiting.some((e) => canUpload(e)),
      closing,
    );
    if (!choice) return false;
    const done = await Promise.all(
      waiting.map((e) =>
        choice === "upload" ? uploadSave(e) : api.sftp_edit_stop(e.edit_id, false).catch(() => false),
      ),
    );
    if (!allDone(done)) return false;
    for (const e of waiting) answered.add(e.edit_id);
  }
}

/** For quitting, which ends the editing as well. False keeps Hatoba open, as `settleUnsent` does. */
export async function endAllEdits(): Promise<boolean> {
  try {
    await loadEdits();
  } catch {
    // Nothing can tell what quitting would lose, so the question names no file.
    return (await askUnsent([], false, "quit")) === "discard";
  }
  if (!(await settleUnsent("quit"))) return false;
  const ended = await Promise.all(
    Object.values(useEdits.getState().items).map((e) => api.sftp_edit_stop(e.edit_id, true).catch(() => false)),
  );
  return allDone(ended);
}
