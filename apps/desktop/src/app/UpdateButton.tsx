import { useState } from "react";
import { Icon, Tooltip } from "@hatoba/ui";
import { offerInstall, useOfferedUpdate, useUpdateBusy, useUpdateLabel } from "./update";
import s from "./TitleBar.module.css";

/**
 * The one sign that a newer release is out, in the title row so that the sessions and a hidden
 * sidebar show it too. It can't be dismissed, as in VS Code and Tabby.
 */
export function UpdateButton() {
  const version = useOfferedUpdate()?.version ?? null;
  const label = useUpdateLabel();
  const busy = useUpdateBusy();
  // Not before the download in the background is through. Once here, it stays while the daily check runs.
  const [ready, setReady] = useState<string | null>(null);
  if (version !== null && !busy && ready !== version) setReady(version);
  if (label === null || ready !== version) return null;
  return (
    <Tooltip label={label}>
      <button type="button" className={s.updateButton} aria-label={label} onClick={() => void offerInstall()}>
        <Icon name="arrow-circle-down" size={18} />
      </button>
    </Tooltip>
  );
}
