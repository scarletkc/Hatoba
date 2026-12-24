import { Icon, IconButton, Spinner } from "@hatoba/ui";
import { useVaultData } from "@/app/data";
import { useTabs } from "@/app/tabs";
import { useT } from "@/i18n";
import type { RemoteEditView } from "@/ipc/types";
import { cx } from "@/lib/cx";
import { canUpload, reopenEdit, stopEditing, tabEdits, uploadEdit, useEdits } from "@/session/edits";
import { formatTarget } from "@/session/quickConnect";
import s from "./EditList.module.css";

export function EditList({ tabId, hostId }: { tabId: string; hostId: string }) {
  const t = useT();
  const items = useEdits((st) => st.items);
  const saved = useVaultData((st) => st.hosts.find((h) => h.id === hostId));
  // The host may have been a quick connection, which goes by its address, when they were opened.
  const edits = tabEdits(items, tabId, saved ? [hostId, formatTarget(saved)] : [hostId]);
  if (edits.length === 0) return null;
  return (
    <div className={s.section}>
      <div className={s.header}>{t("sftp.editing")}</div>
      {edits.map((edit) => (
        <EditRow key={edit.edit_id} edit={edit} />
      ))}
    </div>
  );
}

function EditRow({ edit }: { edit: RemoteEditView }) {
  const t = useT();
  const connected = useTabs((st) => canUpload(edit, st.tabs));
  const lost = edit.session === "lost";
  const bad = !lost && edit.state === "failed";
  const conflict = !lost && edit.state === "conflict";
  const status = lost
    ? t("terminal.status.disconnected")
    : edit.state === "saved"
      ? t("sftp.edit.state.saved")
      : edit.state === "pending"
        ? t("sftp.edit.state.pending")
        : edit.state === "uploading"
          ? t("sftp.edit.state.uploading")
          : edit.state === "conflict"
            ? t("sftp.edit.state.conflict")
            : (edit.error ?? t("sftp.edit.state.cancelled"));
  return (
    <div className={s.row}>
      <button
        type="button"
        className={s.open}
        title={`${t("sftp.edit.openAgain")}\n${edit.remote_path}`}
        onClick={() => void reopenEdit(edit)}
      >
        <Icon name="note-pencil" size={14} color="var(--accent)" />
        <span className={s.name}>{edit.name}</span>
      </button>
      <span
        className={cx(s.status, bad && s.statusFailed, conflict && s.statusConflict)}
        title={bad ? status : undefined}
      >
        {edit.state === "uploading" && <Spinner size={10} />}
        {status}
      </span>
      {bad && (
        <IconButton
          small
          icon="arrows-clockwise"
          label={t("sftp.edit.retry")}
          className={s.action}
          onClick={() => void uploadEdit(edit, false)}
        />
      )}
      {conflict && (
        <IconButton
          small
          icon="warning"
          label={t("sftp.edit.resolve")}
          className={s.action}
          onClick={() => useEdits.getState().defer(edit.edit_id, false)}
        />
      )}
      <IconButton
        small
        icon="x"
        label={t("sftp.edit.stop")}
        className={s.action}
        onClick={() => void stopEditing(edit, connected)}
      />
    </div>
  );
}
