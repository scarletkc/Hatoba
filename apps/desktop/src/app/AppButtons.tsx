import { Icon, Tooltip } from "@hatoba/ui";
import { useT } from "@/i18n";
import { shortcutLabel } from "@/lib/platform";
import { useApp } from "./store";
import { useOfferedUpdate } from "./update";
import s from "./AppButtons.module.css";

/** Settings last, in one column with the sessions' + and ×. */
export function AppButtons() {
  const t = useT();
  const platform = useApp((st) => st.info.platform);
  const updateAvailable = useOfferedUpdate() !== null;
  return (
    <>
      <Tooltip label={t("sidebar.lock")} shortcut={shortcutLabel(platform, "Ctrl+Shift+L", "⌘L")}>
        <button type="button" className={s.barButton} onClick={() => void useApp.getState().lock()}>
          <Icon name="lock-simple" size={16} />
        </button>
      </Tooltip>
      <Tooltip
        label={updateAvailable ? t("sidebar.settingsUpdate") : t("sidebar.settings")}
        shortcut={shortcutLabel(platform, "Ctrl+,", "⌘,")}
      >
        <button
          type="button"
          className={s.barButton}
          onClick={() => useApp.getState().openSettings(true, updateAvailable ? "about" : undefined)}
        >
          <Icon name="gear-six" size={16} />
          {updateAvailable && <span className={s.updateDot} />}
        </button>
      </Tooltip>
    </>
  );
}
