import { useRef, type ReactNode } from "react";
import { Button, Icon, LinkButton, Spinner, toast, useExitAnimation } from "@hatoba/ui";
import { errorMessage } from "@/app/errors";
import { useT } from "@/i18n";
import { appError } from "@/ipc/api";
import type { AppError, HostView, QuickTarget } from "@/ipc/types";
import { bracketHost } from "@/lib/address";
import { writeClipboard } from "@/lib/clipboard";
import { clockTime, diagnosticsText, errorCode } from "./diagnostics";
import s from "./Overlays.module.css";

export function ConnectingOverlay({ name, local = false }: { name: string; local?: boolean }) {
  const t = useT();
  const ref = useRef<HTMLDivElement>(null);
  useExitAnimation(ref);
  return (
    <div ref={ref} className={s.connecting} role="status">
      <div className={s.connectingPill}>
        <Spinner size={14} />
        {local ? t("terminal.local.starting", { shell: name }) : t("terminal.connectingTo", { host: name })}
      </div>
    </div>
  );
}

export function ErrorCard({
  name,
  host,
  target,
  error,
  at,
  attempts,
  onRetry,
  onEdit,
  onAskAi,
}: {
  name: string;
  host: HostView | undefined;
  target: QuickTarget | null;
  error: AppError | null;
  at: number | null;
  attempts: number;
  onRetry(): void;
  onEdit(): void;
  onAskAi(diagnostics: string): void;
}) {
  const t = useT();
  const err: AppError = error ?? appError("internal", "");
  const when = clockTime(at ?? Date.now());
  const meta =
    attempts > 1
      ? t("terminal.err.metaRetries", { code: errorCode(err), n: attempts - 1, time: when })
      : t("terminal.err.meta", { code: errorCode(err), time: when });

  const copyDiagnostics = async () => {
    try {
      await writeClipboard(diagnosticsText(host ?? target, name, err, at ?? Date.now(), attempts));
      toast(t("terminal.err.diagCopied"), "success");
    } catch {
      toast(t("clipboard.unavailable"), "error");
    }
  };

  return (
    <FailureCard icon="plugs" title={t("terminal.err.title", { name })}>
      <div className={s.cardBody}>
        {errorMessage(t, err, { host: (host ?? target)?.address, port: (host ?? target)?.port, timeoutSec: 15 })}
      </div>
      <div className={s.meta}>{meta}</div>
      <div className={s.cardActions}>
        <LinkButton tone="muted" icon="copy" onClick={() => void copyDiagnostics()}>
          {t("terminal.err.copyDiag")}
        </LinkButton>
        <div className={s.grow} />
        <Button
          icon="sparkle"
          onClick={() => onAskAi(diagnosticsText(host ?? target, name, err, at ?? Date.now(), attempts))}
        >
          {t("terminal.err.askAi")}
        </Button>
        {host && <Button onClick={onEdit}>{t("terminal.err.editHost")}</Button>}
        <Button variant="primary" icon="arrow-clockwise" onClick={onRetry}>
          {t("btn.retry")}
        </Button>
      </div>
    </FailureCard>
  );
}

/** The device behind a Telnet or serial tab could not be reached. */
export function DeviceErrorCard({
  name,
  telnetTarget,
  error,
  onRetry,
  onEdit,
  onChoosePort,
}: {
  name: string;
  telnetTarget: { address: string; port: number } | null;
  error: AppError | null;
  onRetry(): void;
  onEdit: (() => void) | null;
  onChoosePort: (() => void) | null;
}) {
  const t = useT();
  const where = { host: telnetTarget?.address, port: telnetTarget?.port, timeoutSec: 15 };
  const body = !error
    ? ""
    : error.ssh_kind === "refused"
      ? t("terminal.telnet.refused", { host: bracketHost(where.host ?? ""), port: where.port ?? 23 })
      : errorMessage(t, error, where);
  return (
    <FailureCard icon="plugs" title={t("terminal.err.title", { name })}>
      <div className={s.cardBody}>{body}</div>
      <div className={s.cardActions}>
        <div className={s.grow} />
        {onEdit && <Button onClick={onEdit}>{t("terminal.err.editHost")}</Button>}
        {onChoosePort && <Button onClick={onChoosePort}>{t("hosts.serial.choosePort")}</Button>}
        <Button variant="primary" icon="arrow-clockwise" onClick={onRetry}>
          {t("btn.retry")}
        </Button>
      </div>
    </FailureCard>
  );
}

export function LocalErrorCard({ name, error, onRetry }: { name: string; error: AppError | null; onRetry(): void }) {
  const t = useT();
  return (
    <FailureCard icon="terminal-window" title={t("terminal.local.startFailed", { shell: name })}>
      {/* What the system said, as it said it: why a program does not start is rarely worth a translation. */}
      <div className={s.cardBody}>
        {!error
          ? ""
          : error.code === "not_found"
            ? t("terminal.local.shellGone")
            : error.detail || errorMessage(t, error)}
      </div>
      <div className={s.cardActions}>
        <div className={s.grow} />
        <Button variant="primary" icon="arrow-clockwise" onClick={onRetry}>
          {t("btn.retry")}
        </Button>
      </div>
    </FailureCard>
  );
}

function FailureCard({ icon, title, children }: { icon: string; title: string; children: ReactNode }) {
  return (
    <div className={s.scrim}>
      <div role="alertdialog" aria-labelledby="term-err-title" className={s.card}>
        <div className={s.cardHead}>
          <Icon name={icon} size={20} color="#ff6b61" />
          <div id="term-err-title" className={s.cardTitle}>
            {title}
          </div>
        </div>
        {children}
      </div>
    </div>
  );
}

/** Reconnecting is always an explicit action. */
export function DisconnectedBanner({
  reason,
  local,
  onReconnect,
}: {
  reason: string | null;
  local: string | null;
  onReconnect(): void;
}) {
  const t = useT();
  const text = local
    ? reason
      ? t("terminal.local.exitedReason", { shell: local, reason })
      : t("terminal.local.exited", { shell: local })
    : reason
      ? t("terminal.disconnectedReason", { reason })
      : t("terminal.disconnected");
  return (
    <div className={s.banner} role="status">
      <Icon name={local ? "terminal-window" : "plugs"} size={16} color="var(--orange)" />
      <span className={s.bannerText}>{text}</span>
      <Button variant="primary" size="sm" icon="arrow-clockwise" onClick={onReconnect}>
        {t(local ? "terminal.local.restart" : "terminal.reconnect")}
      </Button>
    </div>
  );
}
