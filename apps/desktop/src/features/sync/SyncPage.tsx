import { useEffect, useState } from "react";
import { PageHeader } from "@hatoba/ui";
import { useApp } from "@/app/store";
import { useT } from "@/i18n";
import { SyncConflictsView } from "./SyncConflictsView";
import { SyncStatusView } from "./SyncStatusView";
import { SyncWizard } from "./SyncWizard";
import s from "./Sync.module.css";

export function SyncPage() {
  const t = useT();
  const sync = useApp((st) => st.sync);
  const [reviewing, setReviewing] = useState(false);
  const kind = sync?.kind;

  // Leaving sync (disconnect) must not keep us on the conflicts screen next time.
  useEffect(() => {
    if (kind === "none") setReviewing(false);
  }, [kind]);

  if (!sync) return <div className={s.page} />;
  if (sync.kind === "none")
    return (
      <div className={s.page}>
        <PageHeader title={t("sidebar.sync")} />
        <SyncWizard />
      </div>
    );
  if (reviewing) return <SyncConflictsView onClose={() => setReviewing(false)} />;
  return <SyncStatusView status={sync} onReview={() => setReviewing(true)} />;
}
