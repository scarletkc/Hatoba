import {
  memo,
  useCallback,
  useState,
  type CSSProperties,
  type MouseEvent,
  type ReactNode,
  type RefCallback,
} from "react";
import { Button, Card, Chip, Icon, IconButton, LinkButton, Spinner, Tag } from "@hatoba/ui";
import { formatLoad, formatPercent, formatRate, formatUptime, type StatsReading } from "@/features/terminal/stats";
import { formatBytes, formatMessageTime, useT, type MessageKey } from "@/i18n";
import { isTelnetHost, type AnyHostView, type GroupView, type HostView } from "@/ipc/types";
import { cx } from "@/lib/cx";
import { OsIcon } from "@/lib/OsIcon";
import { formatTelnetTarget } from "@/session/quickConnect";
import { dashboardSwitch, retryHost } from "./actions";
import {
  COLUMN_GAP,
  COLUMN_WIDTHS,
  NAME_WIDTH,
  fitColumns,
  fullestMount,
  isStale,
  latestReading,
  memPercent,
  mountPercent,
  pastThreshold,
  rootPercent,
  type DashboardColumn,
} from "./logic";
import type { HostReadout } from "./readings";
import { statusColor, statusParts, statusText } from "./status";
import s from "./views.module.css";

type T = ReturnType<typeof useT>;

export interface Alerts {
  cpu: number;
  mem: number;
  disk: number;
}

/**
 * Stable between readings and clock ticks, so only the hosts that changed render again. Anything that
 * depends on the time reaches an item as its own text.
 */
export interface View {
  t: T;
  alerts: Alerts;
  groups: ReadonlyMap<string, GroupView>;
  stats: boolean;
  /** Some listed host has tags, so every card keeps a line for them and the cards line up. */
  tagRow: boolean;
  connectLabel: string;
  onSelect(e: MouseEvent, id: string): void;
  onConnect(id: string): void;
  onContext(e: MouseEvent, host: AnyHostView): void;
}

/** What makes a card or a row one of the list's options. */
function optionProps(view: View, host: AnyHostView, selected: boolean) {
  return {
    role: "option",
    "aria-selected": selected,
    "data-id": host.id,
    onClick: (e: MouseEvent) => view.onSelect(e, host.id),
    onDoubleClick: () => view.onConnect(host.id),
    onContextMenu: (e: MouseEvent) => view.onContext(e, host),
  } as const;
}

export interface ListState {
  dot: string;
  last: string;
  failed: boolean;
}

export function canRetry(readout: HostReadout | undefined): boolean {
  return readout?.phase === "failed" || (readout?.phase === "held" && readout.hold !== "password");
}

function RetryIcon({ host, readout, t }: { host: AnyHostView; readout: HostReadout | undefined; t: T }) {
  if (!canRetry(readout)) return null;
  return (
    <span className={s.actions} onClick={(e) => e.stopPropagation()} onDoubleClick={(e) => e.stopPropagation()}>
      <IconButton small icon="arrow-clockwise" label={t("btn.retry")} onClick={() => retryHost(host.id)} />
    </span>
  );
}

function CardLink({ label, onClick }: { label: string; onClick(): void }) {
  return (
    <LinkButton
      className={s.cardLink}
      onClick={(e) => {
        e.stopPropagation();
        onClick();
      }}
      onDoubleClick={(e) => e.stopPropagation()}
    >
      {label}
    </LinkButton>
  );
}

/** When the latest reading was taken, once it is old enough to show as old; null while readings are fresh. */
export function staleReadAt(t: T, readout: HostReadout | undefined, now: number, interval: number): string | null {
  const reading = latestReading(readout);
  if (!reading || !isStale(readout, now, interval)) return null;
  return t("dashboard.readAt", { time: formatMessageTime(t.locale, reading.at, now) });
}

function statusLine(t: T, readout: HostReadout | undefined, readAt: string | null) {
  const status = statusText(t, readout);
  return { ...status, full: readAt ? `${status.text} · ${readAt}` : status.text };
}

function ConnectButton({ id, view, shown, className }: { id: string; view: View; shown: boolean; className: string }) {
  return (
    <Button
      size="xs"
      variant="primary"
      tabIndex={-1}
      className={cx(className, shown && s.connectShown)}
      onClick={(e) => {
        e.stopPropagation();
        view.onConnect(id);
      }}
    >
      {view.connectLabel}
    </Button>
  );
}

function shownDisk(reading: StatsReading | undefined, threshold: number): { mount: string; percent: number | null } {
  const fullest = fullestMount(reading);
  return fullest && pastThreshold(fullest.percent, threshold) ? fullest : { mount: "/", percent: rootPercent(reading) };
}

function mountsTitle(r: StatsReading): string {
  const lines = r.mounts.map((m) => {
    const p = mountPercent(m);
    return `${m.mount_point}  ${p == null ? "—" : formatPercent(p)}  (${formatBytes(m.used)} / ${formatBytes(m.total)})`;
  });
  return lines.join("\n");
}

export function NoValue() {
  return <span className={s.noValue}>—</span>;
}

function Rates({ reading }: { reading: StatsReading }) {
  const { net_rx_rate: rx, net_tx_rate: tx } = reading;
  if (rx == null && tx == null) return null;
  return (
    <>
      ↓ {rx != null ? formatRate(rx) : <NoValue />} ↑ {tx != null ? formatRate(tx) : <NoValue />}
    </>
  );
}

const hasRates = (r: StatsReading) => r.net_rx_rate != null || r.net_tx_rate != null;

function fillTransform(percent: number | null): string {
  const clamped = Math.max(0, Math.min(100, percent ?? 0));
  return `translateX(${clamped - 100}%)`;
}

function Meter({
  label,
  sub,
  percent,
  alert,
  title,
}: {
  label: string;
  sub?: string;
  percent: number | null;
  alert: boolean;
  title?: string;
}) {
  return (
    <>
      <span className={s.meterLabel} title={title}>
        {label}
        {sub && <span className={s.meterSub}>{sub}</span>}
      </span>
      <span
        className={cx(s.meter, alert && s.alert)}
        title={title}
        role="meter"
        aria-label={sub ? `${label} ${sub}` : label}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={percent == null ? undefined : Math.round(percent)}
      >
        <span className={s.meterFill} style={{ transform: fillTransform(percent) }} />
      </span>
      <span className={cx(s.meterValue, alert && s.alert)} title={title}>
        {alert && <Icon name="warning" fill />}
        {percent == null ? <NoValue /> : formatPercent(percent)}
      </span>
    </>
  );
}

function Meters({ reading, alerts, t }: { reading: StatsReading; alerts: Alerts; t: T }) {
  const mem = memPercent(reading);
  const disk = shownDisk(reading, alerts.disk);
  const over = (n: number) => t("dashboard.alert", { n });
  return (
    <div className={s.meters}>
      <Meter
        label={t("terminal.stats.cpu")}
        percent={reading.cpu_percent}
        alert={pastThreshold(reading.cpu_percent, alerts.cpu)}
        title={pastThreshold(reading.cpu_percent, alerts.cpu) ? over(alerts.cpu) : undefined}
      />
      <Meter
        label={t("terminal.stats.mem")}
        percent={mem}
        alert={pastThreshold(mem, alerts.mem)}
        title={pastThreshold(mem, alerts.mem) ? over(alerts.mem) : undefined}
      />
      <Meter
        label={t("terminal.stats.disk")}
        sub={disk.mount}
        percent={disk.percent}
        alert={pastThreshold(disk.percent, alerts.disk)}
        title={mountsTitle(reading) || undefined}
      />
    </div>
  );
}

function DetailLines({ reading, t }: { reading: StatsReading; t: T }) {
  const load = formatLoad(reading.load);
  const details = [
    load ? t("terminal.stats.load", { load }) : null,
    reading.uptime_secs != null
      ? t("terminal.stats.uptime", { time: formatUptime(t.locale, reading.uptime_secs) })
      : null,
  ].filter(Boolean);
  return (
    <>
      <div className={s.line}>
        <span className={s.lineText}>
          <Rates reading={reading} />
        </span>
      </div>
      <div className={s.line}>
        <span className={s.lineText}>{details.join(" · ")}</span>
      </div>
    </>
  );
}

function StaleLines({
  host,
  readout,
  readAt,
  t,
}: {
  host: HostView;
  readout: HostReadout | undefined;
  readAt: string;
  t: T;
}) {
  const status = statusText(t, readout);
  const { icon } = statusParts(t, readout);
  return (
    <>
      <div className={cx(s.line, s[status.tone])} title={status.text}>
        {readout?.phase === "connecting" ? <Spinner size={10} /> : icon && <Icon name={icon} />}
        <span className={s.lineText}>{status.text}</span>
      </div>
      <div className={s.line}>
        <span className={s.lineText}>{readAt}</span>
        {canRetry(readout) && <CardLink label={t("btn.retry")} onClick={() => retryHost(host.id)} />}
      </div>
    </>
  );
}

/** `quiet` is for a host that never has readings: no icon, so its card doesn't look like one that needs the user. */
function CardState({
  icon,
  title,
  detail,
  tone,
  action,
  quiet,
}: {
  icon?: string | null;
  title: string;
  detail?: string | null;
  tone: string;
  action?: ReactNode;
  quiet?: boolean;
}) {
  return (
    <div className={s.state}>
      {quiet ? null : icon ? <Icon name={icon} className={cx(s.stateIcon, s[tone])} /> : <Spinner size={16} />}
      <div className={cx(s.stateTitle, s[tone])} title={title}>
        {title}
      </div>
      {detail && (
        <div className={s.stateDetail} title={detail}>
          {detail}
        </div>
      )}
      {action}
    </div>
  );
}

interface ItemProps {
  host: AnyHostView;
  selected: boolean;
  readout: HostReadout | undefined;
  leftOut: "host" | "group" | null;
  /** {@link staleReadAt}'s text; always null for a host whose readings don't show. */
  readAt: string | null;
  view: View;
}

/**
 * Every card has the same parts at the same heights, whatever the host's state, so the cards of a row
 * line up.
 */
export const HostCard = memo(function HostCard({
  host,
  selected,
  readout,
  leftOut,
  readAt,
  dot,
  last,
  failed,
  view,
}: ItemProps & ListState) {
  const { t, alerts, stats } = view;
  const telnet = isTelnetHost(host);
  const read = stats && !leftOut && !telnet;
  const reading = read ? latestReading(readout) : undefined;
  const target = telnet
    ? `telnet ${formatTelnetTarget(host)}`
    : `${host.username ? `${host.username}@` : ""}${host.address}:${host.port}`;
  const body = () => {
    if (telnet) return <CardState title={t("hosts.telnet.noStats")} tone="dim" quiet />;
    if (leftOut) {
      const include = dashboardSwitch(host, view.groups);
      return (
        <CardState
          title={t("dashboard.leftOutBadge")}
          tone="dim"
          quiet
          action={<CardLink label={t(include.key)} onClick={include.run} />}
        />
      );
    }
    if (reading) {
      return (
        <>
          <div className={cx(readAt && s.stale)}>
            <Meters reading={reading} alerts={alerts} t={t} />
          </div>
          {readAt ? (
            <StaleLines host={host} readout={readout} readAt={readAt} t={t} />
          ) : (
            <DetailLines reading={reading} t={t} />
          )}
        </>
      );
    }
    const status = statusParts(t, readout);
    const retry = canRetry(readout) ? (
      <CardLink label={t("btn.retry")} onClick={() => retryHost(host.id)} />
    ) : undefined;
    return <CardState {...status} action={retry} quiet={readout?.phase === "unsupported"} />;
  };
  return (
    <Card
      interactive
      {...optionProps(view, host, selected)}
      className={cx(s.card, selected && s.cardSel, stats && (leftOut || telnet) && s.cardLeftOut)}
    >
      <div className={s.cardHead}>
        {telnet ? (
          <OsIcon os={null} icon="network" badge={stats ? statusColor(undefined, true) : dot} />
        ) : (
          <OsIcon os={(stats && readout?.os) || host.os} badge={stats ? statusColor(readout, !!leftOut) : dot} />
        )}
        <span className={s.name}>{host.name}</span>
        {host.favorite && <Icon name="star" fill className={s.fav} />}
        <ConnectButton id={host.id} view={view} shown={read && readout?.phase === "held"} className={s.connect} />
      </div>
      <div className={s.target}>{target}</div>
      {view.tagRow && (
        <div className={s.tags} title={host.tags.join(", ") || undefined}>
          {host.tags.map((tag) => (
            <Tag key={tag} name={tag} />
          ))}
        </div>
      )}
      {stats ? <div className={s.body}>{body()}</div> : <div className={cx(s.cardLast, failed && s.error)}>{last}</div>}
    </Card>
  );
});

const ACTION_WIDTH = 64;

function gridOf(columns: DashboardColumn[]): CSSProperties {
  const widths = [NAME_WIDTH, ...columns.map((c) => COLUMN_WIDTHS[c])];
  return {
    gridTemplateColumns: [...widths.map(([least, most]) => `minmax(${least}px, ${most})`), `${ACTION_WIDTH}px`].join(
      " ",
    ),
  };
}

export function fitStatsColumns(columns: DashboardColumn[], width: number | null): DashboardColumn[] {
  return width === null ? columns : fitColumns(columns, width - ACTION_WIDTH - COLUMN_GAP);
}

export function useWidth(): [RefCallback<HTMLElement>, number | null] {
  const [width, setWidth] = useState<number | null>(null);
  const ref = useCallback((el: HTMLElement | null) => {
    if (!el) return;
    const update = () => setWidth(el.clientWidth);
    update();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(update);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);
  return [ref, width];
}

/**
 * The table's head, with **Columns** in the place of Connect, so turning resource usage on moves
 * nothing above the table.
 */
export function StatsHead({
  columns,
  t,
  measure,
  columnsOpen,
  onColumns,
}: {
  columns: DashboardColumn[];
  t: T;
  measure: RefCallback<HTMLElement>;
  columnsOpen: boolean;
  onColumns(anchor: HTMLElement): void;
}) {
  return (
    <div ref={measure} className={cx(s.tableHead, s.grid)} style={gridOf(columns)}>
      <span className={s.headName}>{t("dashboard.col.name")}</span>
      {columns.map((c) => (
        <span key={c}>{t(`dashboard.col.${c}` as MessageKey)}</span>
      ))}
      <span className={s.action}>
        <IconButton
          small
          icon="columns"
          label={t("dashboard.columns")}
          aria-haspopup="menu"
          aria-expanded={columnsOpen}
          onClick={(e) => onColumns(e.currentTarget)}
        />
      </span>
    </div>
  );
}

function MiniMeter({ percent, alert, title }: { percent: number | null; alert: boolean; title?: string }) {
  if (percent == null) return <NoValue />;
  return (
    <span className={cx(s.mini, alert && s.alert)} title={title}>
      <span className={s.meter}>
        <span className={s.meterFill} style={{ transform: fillTransform(percent) }} />
      </span>
      <span className={s.miniValue}>{formatPercent(percent)}</span>
    </span>
  );
}

export const StatsRow = memo(function StatsRow({
  host,
  selected,
  readout,
  leftOut,
  readAt,
  columns,
  view,
}: ItemProps & { columns: DashboardColumn[] }) {
  const { t, alerts } = view;
  const telnet = isTelnetHost(host);
  const reading = leftOut || telnet ? undefined : latestReading(readout);
  // Without readings the status, with its reason, takes the place of the values. Beside readings it is the state
  // alone, so the column stays narrow, and the reason and the last reading's time are in its tooltip.
  const wide = !reading && columns[0] === "status";
  // With the status column off: empty cells for a host that never has readings, a dash for a value not read this time.
  const never = telnet || !!leftOut || readout?.phase === "unsupported";
  const status = statusLine(t, readout, readAt);
  const word = readout?.phase === "reading" ? t("dashboard.state.reading") : statusParts(t, readout).title;
  const cell = (c: DashboardColumn) => {
    if (c !== "status" && never) return null;
    switch (c) {
      case "status":
        if (telnet) return <Chip>{t("hosts.telnet")}</Chip>;
        if (leftOut) return <Chip>{t("dashboard.leftOutBadge")}</Chip>;
        return (
          <span className={s.cellStatus}>
            <span className={cx(s.statusText, s[status.tone])} title={status.full}>
              {wide ? status.full : word}
            </span>
            <RetryIcon host={host} readout={readout} t={t} />
          </span>
        );
      case "cpu":
        return (
          <MiniMeter
            percent={reading?.cpu_percent ?? null}
            alert={pastThreshold(reading?.cpu_percent ?? null, alerts.cpu)}
          />
        );
      case "memory": {
        const p = memPercent(reading);
        return <MiniMeter percent={p} alert={pastThreshold(p, alerts.mem)} />;
      }
      case "disk": {
        const disk = shownDisk(reading, alerts.disk);
        return (
          <MiniMeter
            percent={disk.percent}
            alert={pastThreshold(disk.percent, alerts.disk)}
            title={reading ? mountsTitle(reading) || undefined : undefined}
          />
        );
      }
      case "network":
        return reading && hasRates(reading) ? <Rates reading={reading} /> : <NoValue />;
      case "load": {
        const load = reading && formatLoad(reading.load);
        return load ? <span>{load}</span> : <NoValue />;
      }
      case "uptime":
        return reading?.uptime_secs != null ? <span>{formatUptime(t.locale, reading.uptime_secs)}</span> : <NoValue />;
    }
  };
  return (
    <div
      {...optionProps(view, host, selected)}
      className={cx(s.row, s.grid, selected && s.rowSel, (leftOut || telnet) && s.cardLeftOut, readAt && s.staleRow)}
      style={gridOf(columns)}
    >
      <span className={s.rowName}>
        {telnet ? (
          <OsIcon os={null} icon="network" badge={statusColor(undefined, true)} />
        ) : (
          <OsIcon os={readout?.os ?? host.os} badge={statusColor(readout, !!leftOut)} />
        )}
        <span className={s.name}>{host.name}</span>
        {host.favorite && <Icon name="star" fill className={s.fav} />}
      </span>
      {wide ? (
        <span className={s.cell} style={{ gridColumn: `span ${columns.length}` }}>
          {cell("status")}
        </span>
      ) : (
        columns.map((c) => (
          <span key={c} className={cx(s.cell, c !== "status" && s.valueCell)}>
            {cell(c)}
          </span>
        ))
      )}
      <span className={s.action}>
        <ConnectButton
          id={host.id}
          view={view}
          shown={!leftOut && !telnet && readout?.phase === "held"}
          className={s.connect}
        />
      </span>
    </div>
  );
});
