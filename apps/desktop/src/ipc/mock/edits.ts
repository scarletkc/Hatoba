import { appError, type HatobaApi } from "../api";
import type { EventMap, RemoteEditState, RemoteEditView } from "../types";
import type { StartTransfer } from "./sftp";
import { delay } from "./shared";

type Emit = <K extends keyof EventMap>(event: K, payload: EventMap[K]) => void;

/**
 * With `?edit=conflict` the save finds the file changed on the server; with `?edit=fail` the
 * upload fails; with `?edit=held` the files ask after the unlock, as if a save made behind the
 * lock screen had not uploaded.
 */
export function createEditsMock(
  emit: Emit,
  startTransfer: StartTransfer,
  demo: string | null,
): Pick<
  HatobaApi,
  | "sftp_edit_open"
  | "sftp_edit_reopen"
  | "sftp_edit_session"
  | "sftp_edit_upload"
  | "sftp_edit_discard"
  | "sftp_edit_stop"
  | "sftp_edit_changed"
  | "sftp_edit_list"
> & { unlock(): void; editing(): boolean } {
  const edits = new Map<string, RemoteEditView>();
  const sessions = new Map<string, string>();
  let seq = 0;

  const set = (id: string, state: RemoteEditState, error: string | null = null, held = false) => {
    const edit = edits.get(id);
    if (!edit) return;
    const next = { ...edit, state, error, held };
    edits.set(id, next);
    emit("sftp://edit", { edit_id: id, edit: next });
  };

  const end = (id: string) => {
    edits.delete(id);
    emit("sftp://edit", { edit_id: id, edit: null });
  };

  const upload = async (id: string, overwrite: boolean) => {
    const edit = edits.get(id);
    if (!edit) throw appError("not_found", "edit not found");
    const sid = sessions.get(edit.tab_id);
    if (!sid) {
      set(id, "pending");
      throw appError("ssh", "the tab is not connected", { ssh_kind: "disconnected" });
    }
    set(id, "uploading");
    await delay(400);
    if (!edits.has(id)) return;
    if (!overwrite && demo === "conflict") {
      set(id, "conflict");
      throw appError("sftp", "the file changed on the server");
    }
    if (demo === "fail") {
      const error = `create ${edit.remote_path}.3f9a1c2e.part: Permission denied`;
      set(id, "failed", error);
      throw appError("sftp", error);
    }
    startTransfer(sid, edit.remote_path, edit.name, 2_400, false);
    await delay(300);
    set(id, "saved");
  };

  return {
    sftp_edit_open: async (tabId, sessionId, hostId, host, path) => {
      sessions.set(tabId, sessionId);
      const open = [...edits.values()].find((e) => e.tab_id === tabId && e.remote_path === path);
      if (open) return open;
      const name = path.split("/").pop() || "file";
      const id = `edit-${++seq}`;
      const edit: RemoteEditView = {
        edit_id: id,
        tab_id: tabId,
        host_id: hostId,
        host,
        session: "tab",
        name,
        remote_path: path,
        state: "saved",
        error: null,
        held: false,
        partial: false,
      };
      startTransfer(sessionId, null, name, 2_400, false);
      await delay(300);
      edits.set(id, edit);
      emit("sftp://edit", { edit_id: id, edit });
      setTimeout(() => void upload(id, false).catch(() => {}), 3500);
      return edit;
    },
    sftp_edit_reopen: async () => {},
    sftp_edit_session: async (tabId, sessionId) => {
      if (sessionId) sessions.set(tabId, sessionId);
      else sessions.delete(tabId);
    },
    sftp_edit_upload: upload,
    sftp_edit_discard: async (id) => set(id, "saved"),
    sftp_edit_stop: async (id, doUpload) => {
      const edit = edits.get(id);
      if (!edit) return true;
      if (doUpload && edit.state !== "saved") {
        const sent = await upload(id, false).then(
          () => true,
          () => false,
        );
        if (!sent) return false;
      }
      end(id);
      return true;
    },
    sftp_edit_changed: async (id) => (edits.get(id)?.state ?? "saved") !== "saved",
    sftp_edit_list: async () => [...edits.values()],
    editing: () => edits.size > 0,
    unlock: () => {
      if (demo !== "held") return;
      for (const edit of [...edits.values()]) set(edit.edit_id, "pending", null, true);
    },
  };
}
