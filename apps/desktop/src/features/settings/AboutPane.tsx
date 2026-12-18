import {
  Button,
  Card,
  Group,
  LinkButton,
  StatusLine,
  Switch,
  WordBreaks,
  confirm,
  overlayStyles,
  toast,
  type StatusTone,
} from "@hatoba/ui";
import { AppLogo } from "@/app/AppLogo";
import { useApp } from "@/app/store";
import { useTabs } from "@/app/tabs";
import { installsOnQuit, useUpdate } from "@/app/update";
import { Markdown } from "@/features/ai/messages/Markdown";
import { formatBytes, formatDate, useT, type MessageKey, type Params } from "@/i18n";
import type { AppError, AvailableUpdate, PackageManager, UpdateProgress } from "@/ipc/types";
import { writeClipboard } from "@/lib/clipboard";
import { cx } from "@/lib/cx";
import { openExternal } from "@/lib/external";
import { REPO_URL, WEBSITE_URL, bugReportUrl } from "@/lib/github";
import { useTransfers } from "@/session/transfers";
import { Pane, SettingRow, usePrefs } from "./shared";
import shared from "./shared.module.css";
import s from "./AboutPane.module.css";

const LICENSE_URL = `${REPO_URL}/blob/main/LICENSE`;
const SPONSOR_URL = "https://github.com/sponsors/scarletkc";
const SCOOP_UPDATE = "scoop update hatoba";

type T = (key: MessageKey, params?: Params) => string;
type Install = UpdateProgress | { kind: "starting" };
interface Status {
  tone: StatusTone;
  text: string;
}

function installText(t: T, install: Install): string {
  if (install.kind === "installing") return t("settings.about.installing");
  if (install.kind === "starting") return t("settings.about.downloadStarting");
  const done = formatBytes(install.downloaded);
  return install.total
    ? t("settings.about.downloading", { done, total: formatBytes(install.total) })
    : t("settings.about.downloadingSize", { done });
}

function installErrorKey(error: AppError): MessageKey {
  if (error.code === "sync_offline") return "settings.about.offline";
  if (error.code === "update_signature") return "err.update_signature";
  return "settings.about.installFailed";
}

function updateStatus(
  t: T,
  {
    checking,
    error,
    install,
    installError,
    found,
    waits,
    checked,
  }: {
    checking: boolean;
    error: AppError | null;
    install: Install | null;
    installError: AppError | null;
    found: AvailableUpdate | null;
    waits: boolean;
    checked: boolean;
  },
): Status | null {
  const busy = (text: string): Status => ({ tone: "progress", text });
  const failed = (text: string): Status => ({ tone: "error", text });
  if (install) return busy(installText(t, install));
  if (checking) return busy(t("settings.about.checking"));
  if (error) return failed(t(error.code === "sync_offline" ? "settings.about.offline" : "settings.about.failed"));
  if (installError) return failed(t(installErrorKey(installError)));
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

function downloadPercent(install: Install): number | null {
  if (install.kind === "installing") return 100;
  if (install.kind !== "downloading" || !install.total) return null;
  return Math.max(0, Math.min(100, Math.round((install.downloaded / install.total) * 100)));
}

export async function confirmInstall(t: T, target: AvailableUpdate) {
  // One line per count, so that each picks its own plural form.
  const sessions = useTabs.getState().tabs.filter((tab) => tab.status === "connected").length;
  const transfers = useTransfers
    .getState()
    .items.filter((item) => item.state === "running" || item.state === "waiting").length;
  const ok =
    (sessions === 0 && transfers === 0) ||
    (await confirm({
      title: t("settings.about.install.title", { version: target.version }),
      body: (
        <>
          {sessions > 0 && (
            <span className={cx(s.consequence, overlayStyles.dialogText)}>
              <WordBreaks>{t("settings.about.install.sessions", { n: sessions })}</WordBreaks>
            </span>
          )}
          {transfers > 0 && (
            <span className={cx(s.consequence, overlayStyles.dialogText)}>
              <WordBreaks>{t("settings.about.install.transfers", { n: transfers })}</WordBreaks>
            </span>
          )}
        </>
      ),
      confirmLabel: t("settings.about.install.confirm"),
      icon: "arrow-circle-up",
    }));
  if (ok) await useUpdate.getState().installUpdate();
}

export function AboutPane() {
  const t = useT();
  const version = useApp((st) => st.info.version);
  const platform = useApp((st) => st.info.platform);
  const manager = useApp((st) => st.info.package_manager);
  const canInstallOnQuit = useApp((st) => st.info.installs_on_quit);
  const onQuit = useApp(installsOnQuit);
  const [prefs, setPrefs] = usePrefs();
  const { checking, result, error, install, installError, waiting, check } = useUpdate();
  const update = !checking && !error ? (result?.update ?? null) : null;
  const waits = onQuit && update !== null && update.version === waiting;

  const copy = async (text: string) => {
    try {
      await writeClipboard(text);
      toast(t("btn.copied"), "success");
    } catch {
      toast(t("clipboard.unavailable"), "error");
    }
  };

  const spinning = checking || install !== null;
  const status = updateStatus(t, {
    checking,
    error,
    install,
    installError,
    found: update,
    waits,
    checked: result !== null,
  });
  const percent = install && downloadPercent(install);

  return (
    <Pane>
      <div className={s.header}>
        <AppLogo className={s.logo} />
        <div className={s.name}>Hatoba</div>
        <button
          type="button"
          className={s.version}
          title={t("settings.about.copyVersion")}
          onClick={() => void copy(version)}
        >
          {t("settings.about.version", { version })}
        </button>
      </div>

      <Group>
        <SettingRow
          label={t("settings.about.update")}
          hint={
            (status || manager) && (
              <span className={shared.hintLines}>
                {status && (
                  <span role="status">
                    <StatusLine tone={status.tone} className={s.status}>
                      {status.text}
                    </StatusLine>
                  </span>
                )}
                {install && (
                  <span
                    className={s.track}
                    role="progressbar"
                    aria-valuemin={0}
                    aria-valuemax={100}
                    aria-valuenow={percent ?? undefined}
                  >
                    <span
                      className={percent === null ? `${s.fill} ${s.fillUnknown}` : s.fill}
                      style={percent === null ? undefined : { transform: `translateX(${percent - 100}%)` }}
                    />
                  </span>
                )}
                {manager && <span>{managerText(t, manager)}</span>}
              </span>
            )
          }
        >
          {update && !manager && (
            <Button variant="primary" disabled={install !== null} onClick={() => void confirmInstall(t, update)}>
              {t(waits ? "settings.about.install.confirm" : "settings.about.install")}
            </Button>
          )}
          {update && manager === "scoop" && (
            <Button variant="primary" onClick={() => void copy(SCOOP_UPDATE)}>
              {t("settings.about.copyCommand")}
            </Button>
          )}
          <Button disabled={spinning} onClick={() => void check()}>
            {t("settings.about.check")}
          </Button>
        </SettingRow>
        {!manager && (
          <SettingRow label={t("settings.about.auto")} hint={t("settings.about.auto.hint")}>
            <Switch
              label={t("settings.about.auto")}
              checked={prefs.auto_update_check}
              onChange={(auto_update_check) => setPrefs({ auto_update_check })}
            />
          </SettingRow>
        )}
        {canInstallOnQuit && (
          <SettingRow label={t("settings.about.autoInstall")} hint={t("settings.about.autoInstall.hint")}>
            <Switch
              label={t("settings.about.autoInstall")}
              checked={onQuit}
              disabled={!prefs.auto_update_check}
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
