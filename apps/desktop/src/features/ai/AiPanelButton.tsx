import { IconButton } from "@hatoba/ui";
import { useApp } from "@/app/store";
import { useT } from "@/i18n";
import { shortcutLabel } from "@/lib/platform";
import { toggleAiPanel } from "./actions/panel";
import { useAi } from "./store";
import { approvalOf } from "./turn";

export function AiPanelButton({ className, dotClassName }: { className: string; dotClassName: string }) {
  const t = useT();
  const open = useApp((st) => st.prefs.ai_panel_open);
  const platform = useApp((st) => st.info.platform);
  const waiting = useAi((st) => Object.values(st.slots).some((x) => !!approvalOf(x.turn)));
  return (
    <IconButton
      icon="sparkle"
      label={t(open ? "ai.hide" : "ai.show")}
      shortcut={shortcutLabel(platform, "Ctrl+Shift+A", "⌘⇧A")}
      active={open}
      className={className}
      aria-pressed={open}
      onClick={() => toggleAiPanel()}
    >
      {waiting && !open && <span className={dotClassName} />}
    </IconButton>
  );
}
