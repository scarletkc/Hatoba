import { Icon, IconButton, StatusDot, Tooltip, controlStyles } from "@hatoba/ui";
import { useT } from "@/i18n";
import type { TabStatus } from "@/app/tabs";
import { cx } from "@/lib/cx";
import { formatPercent, formatRate, percentOf, type SessionStats } from "./stats";
import s from "./StatusBar.module.css";

const DOT: Record<TabStatus, string> = {
  connecting: "var(--orange)",
  connected: "var(--green)",
  failed: "var(--red)",
  disconnected: "var(--fg3)",
};

interface Props {
  local: boolean;
  /** Only an SSH session has resource usage and SFTP. */
  ssh: boolean;
  status: TabStatus;
  target: string | null;
  via: string | null;
  latencyMs: number | null;
  findOpen: boolean;
  listOpen: boolean;
  sftpOpen: boolean;
  forwards: boolean;
  forwardCount: number;
  forwardsOpen: boolean;
  moreOpen: boolean;
  statsOn: boolean;
  stats: SessionStats | undefined;
  statsOpen: boolean;
  findHint: string;
  listHint: string;
  onFind(): void;
  onList(button: HTMLElement): void;
  onShowStats(): void;
  onStats(button: HTMLElement): void;
  onForwards(button: HTMLElement): void;
  onToggleSftp(): void;
  onMore(button: HTMLElement): void;
}

export function StatusBar({
  local,
  ssh,
  status,
  target,
  via,
  latencyMs,
  findOpen,
  listOpen,
  sftpOpen,
  forwards,
  forwardCount,
  forwardsOpen,
  moreOpen,
  statsOn,
  stats,
  statsOpen,
  findHint,
  listHint,
  onFind,
  onList,
  onShowStats,
  onStats,
  onForwards,
  onToggleSftp,
  onMore,
}: Props) {
  const t = useT();
  const connected = status === "connected";
  return (
    <div className={s.bar}>
      <span className={s.state} role="status">
        <StatusDot color={DOT[status]} />
        <span>{t(local ? `terminal.local.status.${status}` : `terminal.status.${status}`)}</span>
      </span>
      <span className={s.sep} />
      {target && <span className={s.target}>{target}</span>}
      {via && (
        <span className={s.via}>
          <Icon name="path" size={12} />
          {t("terminal.via")} {via}
        </span>
      )}
      {connected && latencyMs != null && <span className={s.latency}>{latencyMs} ms</span>}
      <div className={s.spacer} />
      {!ssh ? null : statsOn && connected ? (
        <StatsReadout stats={stats} open={statsOpen} onClick={onStats} />
      ) : (
        <IconButton icon="gauge" label={t("terminal.stats.show")} disabled={!connected} onClick={onShowStats} />
      )}
      <IconButton
        icon="brackets-curly"
        label={t("terminal.suggest.list")}
        shortcut={listHint}
        disabled={!connected}
        active={listOpen}
        aria-expanded={listOpen}
        // The list closes when its search field loses the focus, and this click would then open it again.
        onMouseDown={(e) => e.preventDefault()}
        onClick={(e) => onList(e.currentTarget)}
      />
      <IconButton
        icon="magnifying-glass"
        label={t("terminal.find")}
        shortcut={findHint}
        active={findOpen}
        onClick={onFind}
      />
      {forwards && (
        <Tooltip
          label={
            forwardCount > 0
              ? `${t("terminal.fwd")} · ${t("terminal.fwd.running", { n: forwardCount })}`
              : t("terminal.fwd")
          }
        >
          <button
            type="button"
            className={cx(controlStyles.iconButton, forwardsOpen && controlStyles.iconButtonActive, s.fwd)}
            disabled={!connected}
            data-forwards-trigger=""
            aria-haspopup="dialog"
            aria-expanded={forwardsOpen}
            aria-label={
              forwardCount > 0
                ? `${t("terminal.fwd")} (${t("terminal.fwd.running", { n: forwardCount })})`
                : t("terminal.fwd")
            }
            onClick={(e) => onForwards(e.currentTarget)}
          >
            <Icon name="arrows-left-right" />
            {forwardCount > 0 && <span className={s.fwdCount}>{forwardCount}</span>}
          </button>
        </Tooltip>
      )}
      {ssh && (
        <Tooltip label={t("terminal.sftpToggle")}>
          <button
            type="button"
            className={cx(controlStyles.iconButton, sftpOpen && connected && controlStyles.iconButtonActive, s.sftp)}
            disabled={!connected}
            aria-label={t("terminal.sftp")}
            aria-pressed={sftpOpen && connected}
            onClick={onToggleSftp}
          >
            <Icon name="folder-simple" size={14} />
            <span className={s.sftpLabel}>{t("terminal.sftp")}</span>
          </button>
        </Tooltip>
      )}
      <IconButton
        icon="dots-three"
        size={16}
        label={t("terminal.more")}
        active={moreOpen}
        aria-haspopup="menu"
        aria-expanded={moreOpen}
        onClick={(e) => onMore(e.currentTarget)}
      />
    </div>
  );
}

function StatsReadout({
  stats,
  open,
  onClick,
}: {
  stats: SessionStats | undefined;
  open: boolean;
  onClick(button: HTMLElement): void;
}) {
  const t = useT();
  const kind = stats?.state.kind ?? "starting";
  const latest = stats?.history.at(-1);
  const mem = latest ? percentOf(latest.mem_used, latest.mem_total) : null;
  const value = (v: number | null | undefined, format: (v: number) => string) => (v != null ? format(v) : "—");
  const readings = kind !== "failed" && kind !== "unsupported";
  const net = latest?.net_interfaces.length ? latest : undefined;
  // Named with the readings, which a narrow status bar hides.
  const name = readings
    ? [
        `${t("terminal.stats.cpu")} ${value(latest?.cpu_percent, formatPercent)}`,
        `${t("terminal.stats.mem")} ${value(mem, formatPercent)}`,
        ...(net
          ? [
              t("terminal.stats.rx", { rate: value(net.net_rx_rate, formatRate) }),
              t("terminal.stats.tx", { rate: value(net.net_tx_rate, formatRate) }),
            ]
          : []),
      ].join(", ")
    : undefined;
  return (
    <Tooltip label={t("terminal.stats")}>
      <button
        type="button"
        aria-label={name && `${t("terminal.stats")}: ${name}`}
        className={cx(s.stats, open && s.statsOpen)}
        data-stats-trigger=""
        aria-haspopup="dialog"
        aria-expanded={open}
        onClick={(e) => onClick(e.currentTarget)}
      >
        <Icon
          name={kind === "failed" ? "warning-circle" : "gauge"}
          size={14}
          className={cx(kind === "failed" && s.statsFailed)}
        />
        {readings && (
          <span className={s.statsText}>
            <span>
              {t("terminal.stats.cpu")} <b className={s.pct}>{value(latest?.cpu_percent, formatPercent)}</b>
            </span>
            <span>
              {t("terminal.stats.mem")} <b className={s.pct}>{value(mem, formatPercent)}</b>
            </span>
            {net && (
              <span className={s.statsNet}>
                ↓ <b className={s.rate}>{value(net.net_rx_rate, formatRate)}</b> ↑{" "}
                <b className={s.rate}>{value(net.net_tx_rate, formatRate)}</b>
              </span>
            )}
          </span>
        )}
      </button>
    </Tooltip>
  );
}
