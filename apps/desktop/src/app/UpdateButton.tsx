import { useState } from "react";
import { Button, Tooltip } from "@hatoba/ui";
import { useT } from "@/i18n";
import { offerInstall, useOfferedUpdate, useUpdateBusy } from "./update";
import s from "./TitleBar.module.css";

/**
 * The one sign that a newer release is out, in the title row so that the sessions and a hidden
 * sidebar show it too. It can't be dismissed, as in VS Code and Tabby.
 */
export function UpdateButton() {
  const t = useT();
  const version = useOfferedUpdate()?.version ?? null;
  const busy = useUpdateBusy();
  // Not before the download in the background is through. Once here, it stays while the daily check
  // runs or the update installs.
  const [ready, setReady] = useState<string | null>(null);
  if (version !== null && !busy && ready !== version) setReady(version);
  if (version === null || ready !== version) return null;
  const label = t("tray.update", { version });
  return (
    <Tooltip label={label}>
      <Button size="xs" className={s.updateButton} aria-label={label} disabled={busy} onClick={offerInstall}>
        {t("titlebar.update")}
      </Button>
    </Tooltip>
  );
}
