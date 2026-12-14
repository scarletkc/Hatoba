import { WordBreaks, confirm, overlayStyles } from "@hatoba/ui";
import { t, useT } from "@/i18n";
import type { AiFileChange, AiFilePreview } from "@/ipc/types";
import { FileChange } from "./FileChange";
import s from "./RevertConfirm.module.css";
import { serverLabel } from "./revertText";

export function confirmRevert(change: AiFileChange, preview: AiFilePreview | null): Promise<boolean> {
  return confirm({
    title: t(change.created ? "ai.revert.deleteTitle" : "ai.revert.confirmTitle", { path: change.path }),
    body: <RevertBody change={change} preview={preview} />,
    confirmLabel: t(change.created ? "ai.revert.delete" : "ai.revert.action"),
    danger: true,
    width: 560,
  });
}

function RevertBody({ change, preview }: { change: AiFileChange; preview: AiFilePreview | null }) {
  const tr = useT();
  const back = preview && { ...preview, before: preview.after, after: preview.before ?? "" };
  return (
    <div className={s.body}>
      <div className={s.server}>{tr("ai.revert.where", { server: serverLabel(tr, change.server) })}</div>
      {back && (
        <div className={s.diff}>
          <FileChange state={{ preview: back, loading: false, failure: null }} />
        </div>
      )}
      <div className={overlayStyles.dialogText}>
        <WordBreaks>{tr(change.created ? "ai.revert.deleteBody" : "ai.revert.hint")}</WordBreaks>
      </div>
    </div>
  );
}
