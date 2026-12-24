import { useMemo, useSyncExternalStore } from "react";
import { messages, type Locale, type MessageKey } from "./locales";

export type { Locale, MessageKey };
export const LOCALES: Locale[] = ["zh-CN", "zh-TW", "en", "ja"];

export function detectLocale(languages: readonly string[] = navigator.languages ?? [navigator.language]): Locale {
  for (const raw of languages) {
    const lang = raw.toLowerCase();
    // Traditional Chinese for Taiwan, Hong Kong and Macau, and wherever the script is named.
    if (lang.startsWith("zh")) return /^zh-(hant|tw|hk|mo)(-|$)/.test(lang) ? "zh-TW" : "zh-CN";
    if (lang.startsWith("ja")) return "ja";
    if (lang.startsWith("en")) return "en";
  }
  return "en";
}

let current: Locale = detectLocale();
// The first setLocale is a no-op when the language pref is the system one, so set it here too.
document.documentElement.lang = current;
const listeners = new Set<() => void>();

export function getLocale(): Locale {
  return current;
}

export function setLocale(locale: Locale) {
  if (locale === current) return;
  current = locale;
  document.documentElement.lang = locale;
  listeners.forEach((l) => l());
}

export type Params = Record<string, string | number>;

export function translate(locale: Locale, key: MessageKey, params?: Params): string {
  const table = messages[locale] as Record<string, string>;
  let text: string | undefined;
  if (params && typeof params.n === "number" && params.n === 1) text = table[`${key}_one`];
  text ??= table[key] ?? (messages.en as Record<string, string>)[key] ?? key;
  if (!params) return text;
  return text.replace(/\{(\w+)\}/g, (m, name: string) => (name in params ? String(params[name]) : m));
}

export function t(key: MessageKey, params?: Params): string {
  return translate(current, key, params);
}

function subscribe(cb: () => void) {
  listeners.add(cb);
  return () => listeners.delete(cb);
}

/**
 * The function stays the same until the language changes, so the memoized values and
 * components that take it keep their identity.
 */
export function useT() {
  const locale = useSyncExternalStore(subscribe, getLocale);
  return useMemo(
    () => Object.assign((key: MessageKey, params?: Params) => translate(locale, key, params), { locale }),
    [locale],
  );
}

let zone = { id: "", offset: NaN, at: NaN };

/**
 * Resolving the time zone costs as much as making a formatter, so it is looked up at most once
 * a second, or at once when the UTC offset changes.
 */
function timeZone(): string {
  const now = Date.now();
  const offset = new Date(now).getTimezoneOffset();
  if (offset !== zone.offset || !(Math.abs(now - zone.at) < 1000))
    zone = { id: Intl.DateTimeFormat().resolvedOptions().timeZone, offset, at: now };
  return zone.id;
}

/** Orders names as a person does: `web2` before `web10`, whatever the case. */
export function nameCollator(locale?: string): Intl.Collator {
  return new Intl.Collator(locale, { numeric: true, sensitivity: "base" });
}

const dateFormatters = new Map<string, Intl.DateTimeFormat>();
function fmt(locale: Locale, opts: Intl.DateTimeFormatOptions) {
  // A formatter keeps the time zone it was made in.
  const k = `${locale}|${timeZone()}|${JSON.stringify(opts)}`;
  let f = dateFormatters.get(k);
  if (!f) dateFormatters.set(k, (f = new Intl.DateTimeFormat(locale, opts)));
  return f;
}

/** A day is not always 24 hours (DST). */
export function startOfDay(ms: number, days = 0): number {
  const d = new Date(ms);
  return new Date(d.getFullYear(), d.getMonth(), d.getDate() + days).getTime();
}

const dayListeners = new Set<() => void>();
let dayTimer: number | undefined;

function subscribeDay(cb: () => void) {
  dayListeners.add(cb);
  // A check every minute rather than a timer to midnight, which sleep or a time zone change would throw off.
  dayTimer ??= window.setInterval(() => dayListeners.forEach((l) => l()), 60_000);
  return () => {
    dayListeners.delete(cb);
    if (dayListeners.size > 0) return;
    window.clearInterval(dayTimer);
    dayTimer = undefined;
  };
}

let clock = { zone: "", today: NaN };

function clockNow() {
  const next = { zone: timeZone(), today: startOfDay(Date.now()) };
  if (next.zone !== clock.zone || next.today !== clock.today) clock = next;
  return clock;
}

export function useToday(): number {
  return useSyncExternalStore(subscribeDay, clockNow).today;
}

export function formatRelative(locale: Locale, ms: number, now = Date.now()): string {
  const diff = Math.max(0, now - ms);
  const min = Math.floor(diff / 60_000);
  if (min < 1) return translate(locale, "time.justNow");
  if (min < 60) return translate(locale, "time.minutesAgo", { n: min });
  const d = new Date(ms);
  const hm = fmt(locale, { hour: "2-digit", minute: "2-digit", hour12: false }).format(d);
  if (ms >= startOfDay(now)) return translate(locale, "time.todayAt", { time: hm });
  if (ms >= startOfDay(now, -1)) return translate(locale, "time.yesterdayAt", { time: hm });
  const sameYear = d.getFullYear() === new Date(now).getFullYear();
  return fmt(
    locale,
    sameYear ? { month: "short", day: "numeric" } : { year: "numeric", month: "short", day: "numeric" },
  ).format(d);
}

export function formatMessageTime(locale: Locale, ms: number, now = Date.now()): string {
  const d = new Date(ms);
  const clock = { hour: "2-digit", minute: "2-digit", hour12: false } as const;
  // A time from a later day (another device's clock ahead, say) keeps its date.
  if (ms >= startOfDay(now) && ms < startOfDay(now, 1)) return fmt(locale, clock).format(d);
  if (ms >= startOfDay(now, -1) && ms < startOfDay(now))
    return translate(locale, "time.yesterdayAt", { time: fmt(locale, clock).format(d) });
  const year = d.getFullYear() === new Date(now).getFullYear() ? {} : ({ year: "numeric" } as const);
  return fmt(locale, { ...year, month: "short", day: "numeric", ...clock }).format(d);
}

export function formatDateTime(locale: Locale, ms: number): string {
  return fmt(locale, { dateStyle: "medium", timeStyle: "medium" }).format(new Date(ms));
}

export function formatDate(ms: number): string {
  const d = new Date(ms);
  const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`;
}

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let v = bytes / 1024;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v >= 10 ? Math.round(v) : v.toFixed(1)} ${units[i]}`;
}
