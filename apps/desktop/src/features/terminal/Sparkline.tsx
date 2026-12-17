import type { KeyboardEvent, PointerEvent, ReactNode } from "react";
import { useT } from "@/i18n";
import { cx } from "@/lib/cx";
import { STATS_WINDOW_MS, type StatsReading } from "./stats";
import s from "./Sparkline.module.css";

/** Room at each edge so the end dot and its ring are not clipped. */
const PAD = 5;
/** So an idle line stays flat at the bottom. */
const MIN_RATE_SCALE = 1024;

export interface SparkSeries {
  values: (number | null)[];
  className: string;
}

/** Readings more than `gap` apart are not joined. */
export function Sparkline({
  series,
  times,
  span,
  gap,
  max,
  width,
  height,
  label,
  picked,
  onPick,
}: {
  series: SparkSeries[];
  times: number[];
  span: number;
  gap: number;
  max: number;
  width: number;
  height: number;
  label: string;
  picked: number | null;
  onPick(index: number | null): void;
}) {
  const count = times.length;
  const last = count - 1;
  const at = picked ?? last;
  const scale = (width - 2 * PAD) / span;
  const x = (i: number) => width - PAD - (times[last] - times[i]) * scale;
  const y = (v: number) => height - PAD - (Math.min(v, max) / (max || 1)) * (height - 2 * PAD);

  const path = (values: (number | null)[]) => {
    let d = "";
    let pen = false;
    values.forEach((v, i) => {
      if (v == null) {
        pen = false;
        return;
      }
      const joined = pen && times[i] - times[i - 1] <= gap;
      d += `${joined ? "L" : "M"}${x(i).toFixed(1)},${y(v).toFixed(1)}`;
      pen = true;
    });
    return d;
  };

  const pickAt = (e: PointerEvent<SVGSVGElement>) => {
    if (count === 0) return;
    const px = e.clientX - e.currentTarget.getBoundingClientRect().left;
    const t = times[last] - (width - PAD - px) / scale;
    let nearest = last;
    times.forEach((ti, i) => {
      if (Math.abs(ti - t) < Math.abs(times[nearest] - t)) nearest = i;
    });
    onPick(nearest);
  };

  const onKey = (e: KeyboardEvent<SVGSVGElement>) => {
    if (count === 0) return;
    const next =
      e.key === "ArrowLeft"
        ? at - 1
        : e.key === "ArrowRight"
          ? at + 1
          : e.key === "Home"
            ? 0
            : e.key === "End"
              ? last
              : null;
    if (next == null) return;
    e.preventDefault();
    onPick(Math.max(0, Math.min(last, next)));
  };

  return (
    <svg
      className={s.chart}
      width={width}
      height={height}
      viewBox={`0 0 ${width} ${height}`}
      role="img"
      aria-label={label}
      tabIndex={0}
      onPointerMove={pickAt}
      onPointerDown={pickAt}
      onPointerLeave={() => onPick(null)}
      onFocus={() => onPick(last >= 0 ? last : null)}
      onBlur={() => onPick(null)}
      onKeyDown={onKey}
    >
      <line className={s.baseline} x1={PAD} x2={width - PAD} y1={height - PAD + 0.5} y2={height - PAD + 0.5} />
      {picked != null && <line className={s.hairline} x1={x(picked)} x2={x(picked)} y1={PAD - 2} y2={height - PAD} />}
      {series.map((sr, k) => (
        <path key={k} className={cx(s.line, sr.className)} d={path(sr.values)} />
      ))}
      {at >= 0 &&
        series.map((sr, k) => {
          const v = sr.values[at];
          return v == null ? null : <circle key={k} className={cx(s.dot, sr.className)} cx={x(at)} cy={y(v)} r={3.5} />;
        })}
    </svg>
  );
}

/**
 * The network chart under the interfaces' names and the rates of the last reading, laid out by the `styles` of the view
 * it shows in (`row`, `label`, `sub`, `legend`, `key`, `rxLine`, `txLine`). `legendLabels` name the rates where the
 * arrows alone would be read out.
 */
export function NetChart({
  history,
  reading,
  styles: c,
  rate,
  legendLabels,
  gap,
  width,
  height,
  picked,
  onPick,
}: {
  history: StatsReading[];
  reading: StatsReading;
  styles: CSSModuleClasses;
  rate: (value: number | null) => ReactNode;
  legendLabels?: { rx: string; tx: string };
  gap: number;
  width: number;
  height: number;
  picked: number | null;
  onPick(index: number | null): void;
}) {
  const t = useT();
  const rx = history.map((r) => r.net_rx_rate);
  const tx = history.map((r) => r.net_tx_rate);
  const max = Math.max(MIN_RATE_SCALE, ...rx.map((v) => v ?? 0), ...tx.map((v) => v ?? 0));
  return (
    <>
      <div className={c.row}>
        <span className={c.label}>
          {t("terminal.stats.net")}
          <span className={c.sub}>{reading.net_interfaces.join(", ")}</span>
        </span>
        <span className={c.legend} aria-label={legendLabels?.rx}>
          <i className={cx(c.key, c.rxLine)} />↓ {rate(reading.net_rx_rate)}
        </span>
        <span className={c.legend} aria-label={legendLabels?.tx}>
          <i className={cx(c.key, c.txLine)} />↑ {rate(reading.net_tx_rate)}
        </span>
      </div>
      <Sparkline
        series={[
          { values: rx, className: c.rxLine },
          { values: tx, className: c.txLine },
        ]}
        times={history.map((r) => r.at)}
        span={STATS_WINDOW_MS}
        gap={gap}
        max={max}
        width={width}
        height={height}
        label={t("terminal.stats.chartNet")}
        picked={picked}
        onPick={onPick}
      />
    </>
  );
}
