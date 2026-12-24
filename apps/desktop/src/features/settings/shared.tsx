import type { ReactNode } from "react";
import { Group, HintText, layoutStyles, toast } from "@hatoba/ui";
import { errorMessage } from "@/app/errors";
import { useApp } from "@/app/store";
import { useT } from "@/i18n";
import type { LocalPrefs, SettingsView, TerminalSettings } from "@/ipc/types";
import { cx } from "@/lib/cx";
import s from "./shared.module.css";

export interface PaneProps {
  settings: SettingsView | null;
  updateTerminal(patch: Partial<TerminalSettings>): void;
}

export function usePrefs() {
  const t = useT();
  const prefs = useApp((st) => st.prefs);
  const set = (patch: Partial<LocalPrefs>) => {
    useApp
      .getState()
      .setPrefs({ ...useApp.getState().prefs, ...patch })
      .catch((e) => toast(errorMessage(t, e), "error"));
  };
  return [prefs, set] as const;
}

export function SettingRow({
  label,
  hint,
  children,
  top,
}: {
  label: ReactNode;
  hint?: ReactNode;
  children?: ReactNode;
  top?: boolean;
}) {
  return (
    <div className={cx(s.row, top && s.rowTop)}>
      <div className={s.text}>
        <span className={s.label}>{label}</span>
        {hint && <HintText>{hint}</HintText>}
      </div>
      {children && <div className={s.control}>{children}</div>}
    </div>
  );
}

export function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className={layoutStyles.section}>
      <div className={layoutStyles.sectionTitle}>{title}</div>
      <Group>{children}</Group>
    </section>
  );
}

export function Pane({ children }: { children: ReactNode }) {
  return <div className={s.pane}>{children}</div>;
}

/** The choices, with a stored value that is not one of them (set by another build) kept in its place. */
export function withCurrent(choices: number[], current: number): number[] {
  return choices.includes(current) ? choices : [...choices, current].sort((a, b) => a - b);
}
