import { Button, Card, Group, LinkButton, StatusLine, Switch, toast, type StatusTone } from "@hatoba/ui";
import { AppLogo } from "@/app/AppLogo";
import { useApp } from "@/app/store";
import { installsOnQuit, offerInstall, progressText, useUpdate, type Install } from "@/app/update";
import { Markdown } from "@/features/ai/messages/Markdown";
import { formatDate, useT, type MessageKey, type Params } from "@/i18n";
import type { AppError, AvailableUpdate, PackageManager } from "@/ipc/types";
import { writeClipboard } from "@/lib/clipboard";
import { openExternal } from "@/lib/external";
import { REPO_URL, WEBSITE_URL, bugReportUrl } from "@/lib/github";
import { Pane, SettingRow, usePrefs } from "./shared";
import shared from "./shared.module.css";
import s from "./AboutPane.module.css";

const LICENSE_URL = `${REPO_URL}/blob/main/LICENSE`;
const SPONSOR_URL = "https://github.com/sponsors/scarletkc";
const SCOOP_UPDATE = "scoop update hatoba";

type T = (key: MessageKey, params?: Params) => string;
interface Status {
  tone: StatusTone;
  text: string;
}

function updateStatus(
  t: T,
  {
    checking,
    error,
    install,
    found,
    waits,
    checked,
  }: {
    checking: boolean;
    error: AppError | null;
    install: Install | null;
    found: AvailableUpdate | null;
    waits: boolean;
    checked: boolean;
  },
): Status | null {
  const busy = (text: string): Status => ({ tone: "progress", text });
  const failed = (text: string): Status => ({ tone: "error", text });
  if (install) return busy(progressText(t, install));
  if (checking) return busy(t("settings.about.checking"));
  if (error) return failed(t(error.code === "sync_offline" ? "settings.about.offline" : "settings.about.failed"));
  if (found)
    return {
      tone: "update",
      text: t(waits ? "settings.about.waiting" : "settings.about.available", { version: found.version }),
    };
  if (checked) return { tone: "success", text: t("settings.about.latest") };
  return null;
}

function managerText(t: T, manager: PackageManager): string {
  if (manager === "scoop") return t("settings.about.manager.scoop", { command: SCOOP_UPDATE });
  if (manager === "aur") return t("settings.about.manager.aur");
  return t("settings.about.manager.other");
}

export function AboutPane() {
  const t = useT();
  const version = useApp((st) => st.info.version);
  const platform = useApp((st) => st.info.platform);
  const manager = useApp((st) => st.info.package_manager);
  const canInstallOnQuit = useApp((st) => st.info.installs_on_quit);
  const onQuit = useApp(installsOnQuit);
  const [prefs, setPrefs] = usePrefs();
  const { checking, result, error, install, waiting, check } = useUpdate();
  const update = !checking && !error ? (result?.update ?? null) : null;
  const downloaded = update !== null && update.version === waiting;

  const copy = async (text: string) => {
    try {
      await writeClipboard(text);
      toast(t("btn.copied"), "success");
    } catch {
      toast(t("clipboard.unavailable"), "error");
    }
  };

  const status = updateStatus(t, {
    checking,
    error,
    install,
    found: update,
    waits: downloaded && onQuit,
    checked: result !== null,
  });

  return (
    <Pane>
      <div className={s.header}>
        <AppLogo className={s.logo} />
        <div className={s.name}>Hatoba</div>
        <div className={s.facts}>
          <LinkButton
            tone="plain"
            className={s.version}
            title={t("settings.about.copyVersion")}
            onClick={() => void copy(version)}
          >
            {t("settings.about.version", { version })}
          </LinkButton>
          <span className={s.free}>{t("settings.about.free")}</span>
        </div>
      </div>

      <Group>
        <SettingRow
          label={t("settings.about.update")}
          hint={
            (status || manager) && (
              <span className={shared.hintLines}>
                {status && (
                  // Off while the numbers count, which a screen reader would read out one by one.
                  <span role="status" aria-live={install?.kind === "downloading" ? "off" : undefined}>
                    <StatusLine tone={status.tone} className={s.status}>
                      {status.text}
                    </StatusLine>
                  </span>
                )}
                {manager && <span>{managerText(t, manager)}</span>}
              </span>
            )
          }
        >
          {update && !manager && !install && (
            <Button variant="primary" onClick={() => void offerInstall()}>
              {t(downloaded ? "settings.about.install.confirm" : "settings.about.install")}
            </Button>
          )}
          {update && manager === "scoop" && (
            <Button variant="primary" onClick={() => void copy(SCOOP_UPDATE)}>
              {t("settings.about.copyCommand")}
            </Button>
          )}
          <Button disabled={checking || install !== null} onClick={() => void check()}>
            {t("settings.about.check")}
          </Button>
        </SettingRow>
        <SettingRow label={t("settings.about.auto")} hint={t("settings.about.auto.hint")}>
          <Switch
            label={t("settings.about.auto")}
            checked={prefs.auto_update_check}
            onChange={(auto_update_check) => setPrefs({ auto_update_check })}
          />
        </SettingRow>
        {canInstallOnQuit && prefs.auto_update_check && (
          <SettingRow label={t("settings.about.autoInstall")} hint={t("settings.about.autoInstall.hint")}>
            <Switch
              label={t("settings.about.autoInstall")}
              checked={prefs.auto_update_install}
              onChange={(auto_update_install) => setPrefs({ auto_update_install })}
            />
          </SettingRow>
        )}
      </Group>

      {update && (
        <Card role="region" className={s.notes} aria-label={t("settings.about.notes", { version: update.version })}>
          <div className={s.notesHead}>
            <span className={s.notesTitle}>{t("settings.about.notes", { version: update.version })}</span>
            {update.published_at !== null && (
              <span className={s.notesDate}>
                {t("settings.about.published", { date: formatDate(update.published_at) })}
              </span>
            )}
          </div>
          {update.notes && (
            <div className={s.notesBody}>
              <Markdown text={update.notes} details />
            </div>
          )}
          <LinkButton icon="arrow-up-right" onClick={() => void openExternal(update.release_url)}>
            {t("settings.about.releasePage")}
          </LinkButton>
        </Card>
      )}

      <div className={s.links}>
        <LinkButton icon="globe" onClick={() => void openExternal(WEBSITE_URL)}>
          {t("settings.about.website")}
        </LinkButton>
        <LinkButton icon="github-logo" onClick={() => void openExternal(REPO_URL)}>
          {t("settings.about.source")}
        </LinkButton>
        <LinkButton icon="scales" onClick={() => void openExternal(LICENSE_URL)}>
          {t("settings.about.license")}
        </LinkButton>
        <LinkButton icon="bug" onClick={() => void openExternal(bugReportUrl({ version, platform }))}>
          {t("settings.about.report")}
        </LinkButton>
        <LinkButton icon="heart" onClick={() => void openExternal(SPONSOR_URL)}>
          {t("settings.about.sponsor")}
        </LinkButton>
      </div>
    </Pane>
  );
}
