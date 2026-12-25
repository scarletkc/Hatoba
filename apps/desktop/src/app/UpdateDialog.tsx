import { Button, Dialog, StatusLine, WordBreaks, confirm, overlayStyles } from "@hatoba/ui";
import { assistantUnfinished } from "@/features/ai/store";
import { formatBytes, t, useT, type MessageKey, type Params } from "@/i18n";
import type { AppError } from "@/ipc/types";
import { cx } from "@/lib/cx";
import { getConnections } from "@/session/connections";
import { useTransfers } from "@/session/transfers";
import { useTabs } from "./tabs";
import { useUpdate, type Install } from "./update";
import s from "./UpdateDialog.module.css";

/** Asks only when closing Hatoba would end something. */
export function confirmInstall(version: string): Promise<boolean> {
  // One line per count, so that each picks its own plural form.
  const sessions = useTabs.getState().tabs.filter((tab) => tab.status === "connected").length;
  // They run without a session too, and nothing starts them again after the restart.
  const forwards = getConnections().reduce((n, connection) => n + connection.forwards.length, 0);
  const transfers = useTransfers
    .getState()
    .items.filter((item) => item.state === "running" || item.state === "waiting").length;
  const assistant = assistantUnfinished();
  if (sessions === 0 && forwards === 0 && transfers === 0 && !assistant) return Promise.resolve(true);
  return confirm({
    title: t("settings.about.install.title", { version }),
    body: (
      <>
        {sessions > 0 && (
          <span className={cx(s.consequence, overlayStyles.dialogText)}>
            <WordBreaks>{t("settings.about.install.sessions", { n: sessions })}</WordBreaks>
          </span>
        )}
        {forwards > 0 && (
          <span className={cx(s.consequence, overlayStyles.dialogText)}>
            <WordBreaks>{t("settings.about.install.forwards", { n: forwards })}</WordBreaks>
          </span>
        )}
        {transfers > 0 && (
          <span className={cx(s.consequence, overlayStyles.dialogText)}>
            <WordBreaks>{t("settings.about.install.transfers", { n: transfers })}</WordBreaks>
          </span>
        )}
        {assistant && (
          <span className={cx(s.consequence, overlayStyles.dialogText)}>
            <WordBreaks>{t("settings.about.install.assistant")}</WordBreaks>
          </span>
        )}
      </>
    ),
    confirmLabel: t("settings.about.install.confirm"),
    icon: "arrow-circle-down",
  });
}

function errorKey(error: AppError): MessageKey {
  if (error.code === "sync_offline") return "settings.about.offline";
  if (error.code === "update_signature") return "err.update_signature";
  return "settings.about.installFailed";
}

function progressText(t: (key: MessageKey, params?: Params) => string, install: Install | null): string {
  if (install?.kind === "installing") return t("settings.about.installing");
  if (install?.kind !== "downloading") return t("settings.about.preparing");
  const done = formatBytes(install.downloaded);
  return install.total
    ? t("settings.about.downloading", { done, total: formatBytes(install.total) })
    : t("settings.about.downloadingSize", { done });
}

function downloadPercent(install: Install | null): number | null {
  if (install?.kind === "installing") return 100;
  if (install?.kind !== "downloading" || !install.total) return null;
  return Math.max(0, Math.min(100, Math.round((install.downloaded / install.total) * 100)));
}

/** Not an inline ref, which would run on every render and take the focus back from Cancel. */
const focus = (el: HTMLElement | null) => el?.focus();

/** How the install that the user started goes, up to the moment Hatoba closes for the installer. */
export function UpdateDialog() {
  const t = useT();
  const asked = useUpdate((st) => st.asked);
  const install = useUpdate((st) => st.install);
  if (!asked) return null;
  const { version, error, handedOver } = asked;
  const { installUpdate, cancelInstall } = useUpdate.getState();
  // A session may have connected during the try that failed.
  const retry = async () => {
    if (await confirmInstall(version)) await installUpdate(version);
  };
  if (error) {
    // The release itself is wrong then, and the installed version stays the safe choice.
    const refused = error.code === "update_signature";
    return (
      <Dialog
        title={t("settings.about.upgradeFailed", { version })}
        body={t(errorKey(error))}
        icon="warning"
        iconColor="var(--orange)"
        onClose={cancelInstall}
        actions={
          <>
            {/* Without the key, React turns the Cancel button of the try into this one and autoFocus does nothing. */}
            <Button key="close" variant={refused ? "primary" : "default"} autoFocus={refused} onClick={cancelInstall}>
              {t("btn.close")}
            </Button>
            <Button variant={refused ? "default" : "primary"} autoFocus={!refused} onClick={() => void retry()}>
              {t("btn.retry")}
            </Button>
          </>
        }
      />
    );
  }
  const percent = downloadPercent(install);
  const title = t("settings.about.updating", { version });
  return (
    <Dialog
      title={title}
      body={t("settings.about.updating.body")}
      icon="arrow-circle-down"
      closeOnBackdrop={false}
      onClose={handedOver ? undefined : cancelInstall}
      actions={
        <Button disabled={handedOver} onClick={cancelInstall}>
          {t("btn.cancel")}
        </Button>
      }
    >
      <div className={s.progress}>
        <StatusLine tone="progress" className={s.status}>
          {progressText(t, install)}
        </StatusLine>
        <span
          // Where the focus starts: on Cancel, a second press of Enter in the question before would call it off.
          ref={focus}
          tabIndex={-1}
          className={s.track}
          role="progressbar"
          aria-label={title}
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={percent ?? undefined}
        >
          <span
            className={cx(s.fill, percent === null && s.fillUnknown)}
            style={percent === null ? undefined : { transform: `translateX(${percent - 100}%)` }}
          />
        </span>
      </div>
    </Dialog>
  );
}
