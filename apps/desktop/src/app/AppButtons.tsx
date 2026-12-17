import { Icon } from "@hatoba/ui";
import { useT } from "@/i18n";
import { shortcutLabel } from "@/lib/platform";
import { useApp } from "./store";
import { useOfferedUpdate } from "./update";
import s from "./AppButtons.module.css";

/** Lock stays farthest from the AI button and the window controls, as it can end every session. */
export function AppButtons() {
  const t = useT();
  const platform = useApp((st) => st.info.platform);
  const updateAvailable = useOfferedUpdate() !== null;
  const lockLabel = `${t("sidebar.lock")} (${shortcutLabel(platform, "Ctrl+Shift+L", "⌘L")})`;
  const settingsLabel = `${updateAvailable ? t("sidebar.settingsUpdate") : t("sidebar.settings")} (${shortcutLabel(platform, "Ctrl+,", "⌘,")})`;
  return (
    <>
      <button
        type="button"
        className={s.barButton}
        title={lockLabel}
        aria-label={lockLabel}
        onClick={() => void useApp.getState().lock()}
      >
        <Icon name="lock-simple" size={16} />
      </button>
      <button
        type="button"
        className={s.barButton}
        title={settingsLabel}
        aria-label={settingsLabel}
        onClick={() => useApp.getState().openSettings(true, updateAvailable ? "about" : undefined)}
      >
        <Icon name="gear-six" size={16} />
        {updateAvailable && <span className={s.updateDot} />}
      </button>
    </>
  );
}
