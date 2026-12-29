import { useEffect, useRef, useState } from "react";
import {
  Button,
  Group,
  Icon,
  Menu,
  PopupButton,
  PopupSelect,
  StatusLine,
  Switch,
  WordBreaks,
  toast,
  useMenu,
  type MenuEntry,
} from "@hatoba/ui";
import { errorMessage } from "@/app/errors";
import { useApp } from "@/app/store";
import { UsagePreviewLink } from "@/app/UsageNotice";
import { formatDateTime, formatRelative, useT } from "@/i18n";
import { api, toAppError } from "@/ipc/api";
import type { CliActivity, CliCommandView, CloseAction, Language } from "@/ipc/types";
import { useBackendEvent } from "@/ipc/useBackendEvent";
import { writeClipboard } from "@/lib/clipboard";
import { cx } from "@/lib/cx";
import { dateStamp } from "@/lib/fileName";
import { pickSavePath } from "@/lib/native";
import { Pane, Section, SettingRow, usePrefs, withCurrent } from "./shared";
import s from "./shared.module.css";

const INTERVALS = [1, 2, 3, 5, 10, 30, 60];
const THRESHOLDS = [0, 70, 75, 80, 85, 90, 95];
const ALERTS = [
  ["dashboard_cpu_alert", "dashboard.settings.cpuAlert"],
  ["dashboard_mem_alert", "dashboard.settings.memAlert"],
  ["dashboard_disk_alert", "dashboard.settings.diskAlert"],
] as const;

export function GeneralPane() {
  const t = useT();
  const [prefs, setPrefs] = usePrefs();
  const platform = useApp((a) => a.info.platform);
  const [exporting, setExporting] = useState(false);

  const exportBackup = async () => {
    setExporting(true);
    try {
      const name = `hatoba-backup-${dateStamp(new Date())}.hatoba`;
      const path = await pickSavePath(name, { name: "Hatoba Backup", extensions: ["hatoba"] });
      if (!path) return;
      await api.vault_export_backup(path);
      toast(t("settings.backup.done"), "success");
    } catch (e) {
      toast(errorMessage(t, e), "error");
    } finally {
      setExporting(false);
    }
  };

  return (
    <Pane>
      <Group>
        <LanguageRow />
        <LaunchAtLoginRow />
      </Group>

      {/* macOS has no close-button row, which leaves the notifications. */}
      <Section title={t(platform === "macos" ? "settings.section.notifications" : "settings.section.window")}>
        {/* macOS's close button hides the window. */}
        {platform !== "macos" && (
          <SettingRow label={t("settings.closeAction")} hint={t("settings.closeAction.hint")}>
            <PopupSelect<CloseAction>
              ariaLabel={t("settings.closeAction")}
              value={prefs.close_action}
              minWidth={150}
              options={[
                { value: "ask", label: t("settings.closeAction.ask") },
                { value: "tray", label: t("settings.closeAction.tray") },
                { value: "quit", label: t("settings.closeAction.quit") },
              ]}
              onChange={(close_action) => setPrefs({ close_action })}
            />
          </SettingRow>
        )}
        <SettingRow label={t("settings.aiNotifications")} hint={t("settings.aiNotifications.hint")}>
          <Switch
            label={t("settings.aiNotifications")}
            checked={prefs.ai_notifications}
            onChange={(ai_notifications) => setPrefs({ ai_notifications })}
          />
        </SettingRow>
      </Section>

      <Section title={t("settings.section.cli")}>
        <CliCommandRows />
      </Section>

      <Section title={t("settings.section.monitoring")}>
        <SettingRow label={t("settings.probe")} hint={t("settings.probe.hint")}>
          <Switch
            label={t("settings.probe")}
            checked={prefs.host_probe}
            onChange={(host_probe) => setPrefs({ host_probe })}
          />
        </SettingRow>
        <SettingRow label={t("dashboard.settings.interval")} hint={t("dashboard.settings.interval.hint")}>
          <PopupSelect<number>
            ariaLabel={t("dashboard.settings.interval")}
            value={prefs.dashboard_interval_secs}
            minWidth={110}
            options={withCurrent(INTERVALS, prefs.dashboard_interval_secs).map((n) => ({
              value: n,
              label: t("dashboard.settings.seconds", { n }),
            }))}
            onChange={(dashboard_interval_secs) => setPrefs({ dashboard_interval_secs })}
          />
        </SettingRow>
        {ALERTS.map(([key, label]) => (
          <SettingRow
            key={key}
            label={t(label)}
            hint={key === "dashboard_disk_alert" ? t("dashboard.settings.alert.hint") : undefined}
          >
            <PopupSelect<number>
              ariaLabel={t(label)}
              value={prefs[key]}
              minWidth={110}
              options={withCurrent(THRESHOLDS, prefs[key]).map((n) => ({
                value: n,
                label: n === 0 ? t("dashboard.settings.off") : `${n}%`,
              }))}
              onChange={(value) => setPrefs({ [key]: value })}
            />
          </SettingRow>
        ))}
      </Section>

      <Section title={t("settings.section.privacy")}>
        <SettingRow
          label={t("settings.usage")}
          hint={
            <span className={s.usageHint}>
              <WordBreaks>{t("settings.usage.hint")}</WordBreaks> <UsagePreviewLink />
            </span>
          }
        >
          <Switch
            label={t("settings.usage")}
            checked={prefs.usage_statistics}
            onChange={(usage_statistics) => setPrefs({ usage_statistics, usage_notice_seen: true })}
          />
        </SettingRow>
      </Section>

      <Group>
        <SettingRow label={t("settings.backup")} hint={t("settings.backup.hint")}>
          <Button icon="download-simple" busy={exporting} onClick={() => void exportBackup()}>
            {t("settings.backup.button")}
          </Button>
        </SettingRow>
      </Group>
    </Pane>
  );
}

function LanguageRow() {
  const t = useT();
  const [prefs, setPrefs] = usePrefs();
  const menu = useMenu();
  const button = useRef<HTMLButtonElement>(null);
  const languages: { value: Language; label: string }[] = [
    { value: "system", label: t("settings.language.system") },
    { value: "zh-CN", label: t("settings.language.zh") },
    { value: "zh-TW", label: t("settings.language.zhTW") },
    { value: "en", label: t("settings.language.en") },
    { value: "ja", label: t("settings.language.ja") },
  ];
  const entries: MenuEntry[] = languages.flatMap((l, i): MenuEntry[] => [
    { label: l.label, checked: prefs.language === l.value, onSelect: () => setPrefs({ language: l.value }) },
    ...(i === 0 ? [{ kind: "separator" } as const] : []),
  ]);
  return (
    <SettingRow label={t("settings.language")}>
      <PopupButton
        ref={button}
        open={!!menu.anchor}
        icon="translate"
        label={languages.find((l) => l.value === prefs.language)?.label}
        aria-label={t("settings.language")}
        className={s.langButton}
        onClick={() => button.current && menu.openBelow(button.current, true)}
      />
      {menu.anchor && <Menu anchor={menu.anchor} onClose={menu.close} minWidth={200} entries={entries} />}
    </SettingRow>
  );
}

/** Launch at login lives in the OS, so the row reads and writes it through the backend. */
function LaunchAtLoginRow() {
  const t = useT();
  const [enabled, setEnabled] = useState<boolean | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let live = true;
    api
      .autostart_get()
      .then((on) => live && setEnabled(on))
      .catch(() => live && setEnabled(false));
    return () => {
      live = false;
    };
  }, []);

  const toggle = async (next: boolean) => {
    setBusy(true);
    try {
      setEnabled(await api.autostart_set(next));
    } catch (e) {
      toast(errorMessage(t, e), "error");
    } finally {
      setBusy(false);
    }
  };

  return (
    <SettingRow label={t("settings.launchAtLogin")}>
      <Switch
        label={t("settings.launchAtLogin")}
        checked={enabled ?? false}
        disabled={enabled === null || busy}
        onChange={(on) => void toggle(on)}
      />
    </SettingRow>
  );
}

const SKILL_INSTALL = "npx skills add scarletkc/Hatoba --skill hatoba-cli -g";
const SKILL_UPDATE = "npx skills update hatoba-cli -g";

/** The command lives in the system, so the rows ask the backend for its state. */
function CliCommandRows() {
  const t = useT();
  const platform = useApp((a) => a.info.platform);
  const [cli, setCli] = useState<CliCommandView | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let live = true;
    api
      .cli_command_get()
      .then((view) => live && setCli(view))
      .catch(() => {});
    return () => {
      live = false;
    };
  }, []);

  const toggle = async (change: () => Promise<CliCommandView>) => {
    if (!cli) return;
    setBusy(true);
    try {
      setCli(await change());
    } catch (e) {
      const err = toAppError(e);
      // macOS: the administrator password prompt was closed.
      if (err.code === "cancelled") return;
      // `console`: on Windows, the console program is not beside the app.
      const message =
        err.field === "command"
          ? t("settings.cli.taken", { location: cli.location })
          : err.field === "console"
            ? t("settings.cli.missing", { path: err.detail })
            : errorMessage(t, e);
      toast(message, "error");
    } finally {
      setBusy(false);
    }
  };

  const copySkillCommand = async (command: string) => {
    try {
      await writeClipboard(command);
      toast(t("btn.copied"), "success");
    } catch {
      toast(t("clipboard.unavailable"), "error");
    }
  };

  const hint = (
    <>
      {t("settings.cli.hint")}
      {/* The switch shows only while the command is on, so say what it adds. */}
      {cli && !cli.enabled && (
        <>
          <br />
          {t("settings.cli.agents")}
        </>
      )}
      {cli?.enabled && (
        <>
          <br />
          {t(platform === "windows" ? "settings.cli.onPath" : "settings.cli.added", { location: cli.location })}
        </>
      )}
      {cli?.enabled && !cli.on_path && (
        <>
          <br />
          <span className={s.warn}>{t("settings.cli.offPath")}</span>
        </>
      )}
    </>
  );

  return (
    <>
      <SettingRow label={t("settings.cli")} hint={hint}>
        <Switch
          label={t("settings.cli")}
          checked={cli?.enabled ?? false}
          disabled={!cli || busy}
          onChange={(on) => void toggle(() => api.cli_command_set(on))}
        />
      </SettingRow>
      {cli?.enabled && (
        <SettingRow label={t("settings.cliAccess")} hint={t("settings.cliAccess.hint")}>
          <Switch
            label={t("settings.cliAccess")}
            checked={cli.access}
            disabled={busy}
            onChange={(on) => void toggle(() => api.cli_access_set(on))}
          />
        </SettingRow>
      )}
      {cli?.enabled && cli.access && (
        <SettingRow
          label={t("settings.cliAccess.skill")}
          hint={
            cli.skill_outdated ? (
              <span className={s.hintLines}>
                <StatusLine tone="update">{t("settings.cliAccess.skill.outdated")}</StatusLine>
                <span>
                  {t("settings.cliAccess.skill.update")}
                  <br />
                  <span className={cx(s.command, "selectable")}>{SKILL_UPDATE}</span>
                </span>
              </span>
            ) : (
              <>
                {t("settings.cliAccess.skill.hint")}
                <br />
                <span className={cx(s.command, "selectable")}>{SKILL_INSTALL}</span>
              </>
            )
          }
        >
          <Button
            variant={cli.skill_outdated ? "primary" : undefined}
            onClick={() => void copySkillCommand(cli.skill_outdated ? SKILL_UPDATE : SKILL_INSTALL)}
          >
            {t("settings.about.copyCommand")}
          </Button>
        </SettingRow>
      )}
      {cli?.enabled && cli.access && <CliActivityList />}
    </>
  );
}

const ACTIVITY_ICON: Record<CliActivity["kind"], string> = {
  exec: "terminal-window",
  upload: "upload-simple",
  download: "download-simple",
};

function CliActivityList() {
  const t = useT();
  const [entries, setEntries] = useState<CliActivity[] | null>(null);
  const [details, setDetails] = useState(false);

  const pushed = useRef(false);

  // Listening first, so no use is missed; an event is newer than the list.
  useBackendEvent(
    "cli://activity",
    (e) => {
      pushed.current = true;
      setEntries(e.entries);
    },
    {
      onSubscribed: (isActive) => {
        pushed.current = false;
        void api
          .cli_activity_list()
          .then((list) => {
            if (isActive() && !pushed.current) setEntries(list);
          })
          .catch(() => {});
      },
    },
  );

  const outcome = (a: CliActivity) => {
    if (a.state === "running") return t("settings.cliAccess.running");
    if (a.state === "failed") return a.error ?? "";
    return a.kind === "exec" ? t("settings.cliAccess.exit", { status: a.status ?? 0 }) : t("settings.cliAccess.copied");
  };

  return (
    <>
      <SettingRow
        label={t("settings.cliAccess.activity")}
        hint={
          entries === null
            ? undefined
            : entries.length === 0
              ? t("settings.cliAccess.activity.empty")
              : t("settings.cliAccess.activity.hint", { n: entries.length })
        }
      >
        {!!entries?.length && (
          <Button
            size="xs"
            trailingIcon={details ? "caret-up" : "caret-down"}
            aria-expanded={details}
            onClick={() => setDetails((open) => !open)}
          >
            {t("settings.cliAccess.activity.details")}
          </Button>
        )}
      </SettingRow>
      {details &&
        entries?.map((a) => (
          <div key={a.id} className={s.activity}>
            <Icon name={ACTIVITY_ICON[a.kind]} className={s.activityIcon} />
            <span className={s.activityText}>
              <span className={s.activityWhat}>{a.detail}</span>
              <span className={s.activityMeta} title={formatDateTime(t.locale, a.started_at)}>
                {a.host_name} · {formatRelative(t.locale, a.started_at)} ·{" "}
                <span className={a.state === "failed" ? s.warn : undefined}>{outcome(a)}</span>
              </span>
            </span>
          </div>
        ))}
    </>
  );
}
