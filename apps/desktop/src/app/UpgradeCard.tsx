import { Button } from "@hatoba/ui";
import { useT } from "@/i18n";
import type { UpgradeNotice } from "@/ipc/types";
import { openExternal } from "@/lib/external";
import { CornerCard } from "./CornerCard";
import { useUpgradeNotice } from "./upgrade";

/** Says which version runs after an upgrade, since one that installed on quit can go unnoticed. */
export function UpgradeCard({ notice }: { notice: UpgradeNotice }) {
  const t = useT();
  const { close } = useUpgradeNotice.getState();
  return (
    <CornerCard
      icon="check-circle"
      tone="green"
      title={t("settings.about.upgraded", { version: notice.version })}
      onClose={close}
      actions={
        <Button
          size="sm"
          onClick={() => {
            close();
            void openExternal(notice.release_url);
          }}
        >
          {t("settings.about.upgradedNotes")}
        </Button>
      }
    />
  );
}
