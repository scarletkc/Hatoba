import { Icon, Tooltip } from "@hatoba/ui";
import { useApp } from "@/app/store";
import { useT } from "@/i18n";
import { cx } from "@/lib/cx";
import { shortcutLabel } from "@/lib/platform";
import { toggleAiPanel } from "./actions/panel";
import { useAi } from "./store";
import { approvalOf } from "./turn";

export function AiPanelButton({
  className,
  activeClassName,
  dotClassName,
}: {
  className: string;
  activeClassName: string;
  dotClassName: string;
}) {
  const t = useT();
  const open = useApp((st) => st.prefs.ai_panel_open);
  const platform = useApp((st) => st.info.platform);
  const waiting = useAi((st) => Object.values(st.slots).some((x) => !!approvalOf(x.turn)));
  return (
    <Tooltip label={t(open ? "ai.hide" : "ai.show")} shortcut={shortcutLabel(platform, "Ctrl+Shift+A", "⌘⇧A")}>
      <button
        type="button"
        className={cx(className, open && activeClassName)}
        aria-pressed={open}
        onClick={() => toggleAiPanel()}
      >
        <Icon name="sparkle" size={16} />
        {waiting && !open && <span className={dotClassName} />}
      </button>
    </Tooltip>
  );
}
