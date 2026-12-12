import { Button, EmptyState } from "@hatoba/ui";
import { useT } from "@/i18n";

/** In place of a part of the app whose code didn't load. */
export function LoadFailed({ onRetry }: { onRetry: () => void }) {
  const t = useT();
  return (
    <EmptyState
      icon="warning-circle"
      title={t("err.internal")}
      actions={
        <Button variant="primary" onClick={onRetry}>
          {t("btn.retry")}
        </Button>
      }
    />
  );
}
