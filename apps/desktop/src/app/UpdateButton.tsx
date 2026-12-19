import { useState } from "react";
import { Icon, Tooltip } from "@hatoba/ui";
import { useT } from "@/i18n";
import { offerInstall, useOfferedUpdate, useUpdate, useUpdateBusy } from "./update";
import s from "./TitleBar.module.css";

/**
 * The one sign that a newer release is out, in the title row so that the sessions and a hidden
 * sidebar show it too. It can't be dismissed, as in VS Code and Tabby.
 */
export function UpdateButton() {
  const t = useT();
  const version = useOfferedUpdate()?.version ?? null;
  const busy = useUpdateBusy();
  const downloaded = useUpdate((st) => st.waiting === version);
  // Not before the download in the background is through. Once here, it stays while the daily check runs.
  const [ready, setReady] = useState<string | null>(null);
  if (version !== null && !busy && ready !== version) setReady(version);
  if (version === null || ready !== version) return null;
  const label = t(downloaded ? "titlebar.updateRestart" : "tray.update", { version });
  return (
    <Tooltip label={label}>
      <button type="button" className={s.updateButton} aria-label={label} onClick={() => void offerInstall()}>
        <Icon name="arrow-circle-down" size={18} />
      </button>
    </Tooltip>
  );
}
