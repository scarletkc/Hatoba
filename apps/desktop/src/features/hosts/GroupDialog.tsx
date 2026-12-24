import { useState } from "react";
import { FormDialog, TextField, confirm, toast } from "@hatoba/ui";
import { useVaultData } from "@/app/data";
import { errorMessage } from "@/app/errors";
import { useT } from "@/i18n";
import { api } from "@/ipc/api";
import type { GroupView } from "@/ipc/types";

export function GroupDialog({
  group,
  count,
  onSaved,
  onClose,
}: {
  group: GroupView | null;
  count: number;
  onSaved?: (group: GroupView) => void;
  onClose: () => void;
}) {
  const t = useT();
  const [name, setName] = useState(group?.name ?? "");
  const [busy, setBusy] = useState(false);
  const save = async () => {
    if (busy || !name.trim()) return;
    setBusy(true);
    try {
      const saved = await api.group_save({
        id: group?.id ?? null,
        name: name.trim(),
        parent_id: group?.parent_id ?? null,
        sort: group?.sort ?? count,
      });
      await useVaultData.getState().reload();
      onSaved?.(saved);
      onClose();
    } catch (e) {
      toast(errorMessage(t, e), "error");
      setBusy(false);
    }
  };
  return (
    <FormDialog
      title={group ? t("sidebar.renameGroup") : t("sidebar.newGroup")}
      icon="folder-simple"
      busy={busy}
      disabled={!name.trim()}
      submitLabel={t("btn.save")}
      onSubmit={() => void save()}
      onClose={onClose}
    >
      <TextField
        large
        autoFocus
        value={name}
        placeholder={t("sidebar.groupName")}
        aria-label={t("sidebar.groupName")}
        maxLength={64}
        onChange={(e) => setName(e.target.value)}
      />
    </FormDialog>
  );
}

export async function deleteGroup(t: ReturnType<typeof useT>, group: GroupView): Promise<boolean> {
  if (
    !(await confirm({
      title: t("sidebar.deleteGroup"),
      body: t("sidebar.deleteGroupConfirm", { name: group.name }),
      confirmLabel: t("btn.delete"),
      danger: true,
    }))
  )
    return false;
  try {
    await api.group_delete(group.id);
    await useVaultData.getState().reload();
    return true;
  } catch (e) {
    toast(errorMessage(t, e), "error");
    return false;
  }
}
