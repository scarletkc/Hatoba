import { useState } from "react";
import { Icon, useMenu, type MenuEntry } from "@hatoba/ui";
import { tabActivity, useAi } from "@/features/ai/store";
import { useT } from "@/i18n";
import type { LocalShellKind, LocalShellView } from "@/ipc/types";
import { OsIcon } from "@/lib/OsIcon";
import { shortcutLabel } from "@/lib/platform";
import { cx } from "@/lib/cx";
import { openLocalTerminal } from "@/session/connect";
import { loadLocalShells, preferredShell, shellName } from "@/session/localShells";
import { useVaultData } from "./data";
import { useApp } from "./store";
import type { TabStatus } from "./tabs";
import s from "./sessionParts.module.css";

const STATUS_DOT: Record<TabStatus, string> = {
  connecting: "var(--orange)",
  connected: "var(--green)",
  failed: "var(--red)",
  disconnected: "var(--fg3)",
};

export function TabOsIcon({
  hostId,
  local,
  telnet,
  status,
}: {
  hostId: string | null;
  local: boolean;
  telnet: boolean;
  status: TabStatus;
}) {
  const os = useVaultData((st) => (hostId ? (st.hosts.find((h) => h.id === hostId)?.os ?? null) : null));
  return (
    <OsIcon os={os} badge={STATUS_DOT[status]} icon={local ? "terminal-window" : telnet ? "network" : undefined} />
  );
}

const SHELL_ICON: Record<LocalShellKind, string> = {
  unix: "terminal-window",
  powershell: "terminal-window",
  cmd: "terminal",
  git_bash: "git-branch",
  wsl: "linux-logo",
};

/** Read again each time it opens so a shell installed meanwhile shows up. */
export function useLocalMenu(onNewTab: () => void) {
  const t = useT();
  const menu = useMenu();
  const platform = useApp((st) => st.info.platform);
  const preferred = useApp((st) => st.prefs.local_shell);
  const [shells, setShells] = useState<LocalShellView[] | null>(null);
  const open = (button: HTMLElement) => {
    menu.openBelow(button);
    setShells(null);
    void loadLocalShells()
      .then(setShells)
      .catch(() => setShells([]));
  };
  const first = shells ? preferredShell(shells, preferred) : undefined;
  const entries: MenuEntry[] = [
    { kind: "header", label: t("terminal.local.title") },
    ...(shells === null
      ? [{ label: t("terminal.local.loading"), disabled: true, onSelect: () => {} }]
      : shells.length === 0
        ? [{ label: t("terminal.local.noShell"), disabled: true, onSelect: () => {} }]
        : shells.map((shell) => ({
            label: shellName(shell, t),
            icon: SHELL_ICON[shell.kind],
            hint: shell.id === first?.id ? shortcutLabel(platform, "Ctrl+Shift+`", "⌃⇧`") : undefined,
            onSelect: () => void openLocalTerminal(shell),
          }))),
    { kind: "separator" },
    {
      label: t("tabs.hosts"),
      icon: "hard-drives",
      hint: shortcutLabel(platform, "Ctrl+Shift+T", "⌘T"),
      onSelect: onNewTab,
    },
  ];
  return { menu, open, entries };
}

export function AiActivity({ slotId }: { slotId: string }) {
  const t = useT();
  const activity = useAi((st) => tabActivity(st, slotId));
  if (activity === "idle") return null;
  const label = t(activity === "waiting" ? "ai.tabWaiting" : "ai.tabRunning");
  return (
    <span
      className={cx(s.tabAi, activity === "waiting" ? s.tabAiWaiting : s.tabAiRunning)}
      title={label}
      aria-label={label}
      role="img"
    >
      <Icon name={activity === "waiting" ? "hand-palm" : "sparkle"} fill={activity === "waiting"} />
    </span>
  );
}

