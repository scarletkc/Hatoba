import { IconButton } from "@hatoba/ui";
import { useT } from "@/i18n";
import { shortcutLabel } from "@/lib/platform";
import { useApp } from "./store";
import s from "./AppButtons.module.css";

/** Settings last, in one column with the sessions' + and ×. */
export function AppButtons() {
  const t = useT();
  const platform = useApp((st) => st.info.platform);
  return (
    <>
      <IconButton
        icon="lock-simple"
        label={t("sidebar.lock")}
        shortcut={shortcutLabel(platform, "Ctrl+Shift+L", "⌘L")}
        className={s.barButton}
        onClick={() => void useApp.getState().lock()}
      />
      <IconButton
        icon="gear-six"
        label={t("sidebar.settings")}
        shortcut={shortcutLabel(platform, "Ctrl+,", "⌘,")}
        className={s.barButton}
        onClick={() => useApp.getState().openSettings(true)}
      />
    </>
  );
}
