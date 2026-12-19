import { create } from "zustand";
import { toast } from "@hatoba/ui";
import { errorMessage } from "@/app/errors";
import { useTabs } from "@/app/tabs";
import { t } from "@/i18n";
import { api, toAppError } from "@/ipc/api";
import type { RemoteEditEvent, RemoteEditView } from "@/ipc/types";

interface EditsState {
  items: Record<string, RemoteEditView>;
  /** Conflicts whose question the user put off; one asks again once it is resolved and comes back. */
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
      // A conflict that was resolved asks again the next time.
      const keep = edit?.state === "conflict" && s.deferred[edit_id];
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

export function tabEdits(items: Record<string, RemoteEditView>, tabId: string): RemoteEditView[] {
  return Object.values(items)
    .filter((e) => e.tab_id === tabId)
    .sort((a, b) => a.edit_id.localeCompare(b.edit_id));
}

export const unsent = (e: RemoteEditView) => e.state !== "saved";

const isConnected = (tabId: string) => useTabs.getState().tabs.find((x) => x.id === tabId)?.status === "connected";

export function editSessionChanged(tabId: string, sessionId: string) {
  const items = useEdits.getState().items;
  if (Object.values(items).some((e) => e.tab_id === tabId))
    void api.sftp_edit_session(tabId, sessionId).catch(() => {});
}

function failMessage(e: unknown, name: string): string {
  return toAppError(e).code === "editor" ? t("sftp.edit.noEditor", { name }) : errorMessage(t, e);
}

export async function editFile(tabId: string, sessionId: string, path: string, name: string) {
  try {
    await api.sftp_edit_open(tabId, sessionId, path);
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

function allEnded(ended: boolean[]): boolean {
  const left = ended.filter((done) => !done).length;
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
  const changed = connected
    ? edits.map(unsent)
    : await Promise.all(edits.map((e) => unsent(e) || api.sftp_edit_changed(e.edit_id).catch(() => true)));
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
  return allEnded(ended);
}

/**
 * After the unlock: copies whose last save did not upload, which may have been made behind the lock
 * screen. Editing goes on either way; Discard downloads the server's file into the copy again, or ends
 * editing while the tab is disconnected.
 */
export async function settleHeld(edits: RemoteEditView[], choice: UnsentChoice) {
  await Promise.all(
    edits.map((e) =>
      choice === "upload"
        ? uploadEdit(e, false)
        : isConnected(e.tab_id)
          ? discardEdit(e)
          : api.sftp_edit_stop(e.edit_id, false).catch(() => false),
    ),
  );
}

export async function quitEditing() {
  if (await endAllEdits("quit")) await api.sftp_edit_quit();
}

/**
 * Closing Hatoba deletes the copies. False keeps it open: the question was cancelled, or a save could not
 * upload. Behind the lock screen, where only quitting asks, saves can only be discarded.
 */
export async function endAllEdits(closing: Closing): Promise<boolean> {
  const edits = Object.values(useEdits.getState().items);
  const changed = await Promise.all(edits.map((e) => unsent(e) || api.sftp_edit_changed(e.edit_id).catch(() => true)));
  const waiting = edits.filter((_, i) => changed[i]);
  let upload = false;
  if (waiting.length > 0) {
    // Upload sends what it can; a copy whose tab is disconnected keeps Hatoba open, and quitting
    // again asks about it alone.
    const choice = await askUnsent(
      waiting,
      waiting.some((e) => isConnected(e.tab_id)),
      closing,
    );
    if (!choice) return false;
    upload = choice === "upload";
  }
  // The answer is for the listed copies; another saved while it was asked uploads like any save, or
  // keeps Hatoba open when it cannot.
  const listed = new Set(waiting.map((e) => e.edit_id));
  const ended = await Promise.all(
    Object.values(useEdits.getState().items).map((e) =>
      api.sftp_edit_stop(e.edit_id, listed.has(e.edit_id) ? upload : true).catch(() => false),
    ),
  );
  return allEnded(ended);
}
