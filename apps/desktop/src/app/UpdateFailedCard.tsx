import { Button } from "@hatoba/ui";
import { useT } from "@/i18n";
import { CornerCard } from "./CornerCard";
import { offerInstall } from "./update";
import { useUpgradeNotice } from "./upgrade";

/** Says that an install failed, which nothing else can: Hatoba was closed when it did. */
export function UpdateFailedCard({ version }: { version: string }) {
  const t = useT();
  const { closeFailed } = useUpgradeNotice.getState();
  return (
    <CornerCard
      icon="warning"
      tone="orange"
      title={t("settings.about.upgradeFailed", { version })}
      onClose={closeFailed}
      actions={
        <Button
          size="sm"
          variant="primary"
          onClick={() => {
            closeFailed();
            void offerInstall(version);
          }}
        >
          {t("settings.about.install.confirm")}
        </Button>
      }
    />
  );
}
