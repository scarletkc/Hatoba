import values from "./values.json";

/** What the app sends: `Report` in apps/desktop/src-tauri/src/telemetry.rs. */
interface Report {
  version: string;
  os: string;
  distribution: string | null;
  os_version: string | null;
  arch: string;
  install: string;
  language: string;
  system_language: string;
  in_use_for: string;
  first_this_week: boolean;
  first_this_month: boolean;
  last_day_used: { features: string[]; ai_providers: string[]; servers: string[] } | null;
}

const VERSION = /^\d{1,3}\.\d{1,3}\.\d{1,3}(-(alpha|beta|rc)\.\d{1,3})?$/;
const OS_VERSION = /^\d{1,4}(\.\d{1,2})?$/;
/** An ISO 639 code, with the script for Chinese. */
const SYSTEM_LANGUAGE = /^([a-z]{2,3}|zh-Han[st])$/;

const known = (list: readonly string[], value: unknown): value is string =>
  typeof value === "string" && list.includes(value);
const matches = (pattern: RegExp, value: unknown): value is string => typeof value === "string" && pattern.test(value);

/** A value this Worker doesn't know, from an app newer than it, is left out, not refused. */
const listed = (name: string, list: readonly string[], sent: unknown): string[] =>
  Array.isArray(sent) ? list.filter((value) => sent.includes(value)).map((value) => `${name}/${value}`) : [];

/** "windows 11", "linux ubuntu 24.04" or, for a distribution without release numbers, "linux arch". */
function system({ os, distribution, os_version }: Partial<Record<keyof Report, unknown>>): string {
  const version = matches(OS_VERSION, os_version) ? ` ${os_version}` : "";
  if (os === "linux") return known(values.distributions, distribution) ? `linux ${distribution}${version}` : "";
  return version && `${os}${version}`;
}

/** The counters a report raises by one, or null when it isn't a report. */
export function counters(body: unknown): string[] | null {
  if (typeof body !== "object" || body === null) return null;
  const report = body as Partial<Record<keyof Report, unknown>>;
  const { version, os } = report;
  if (!matches(VERSION, version) || !known(values.os, os)) return null;

  const keys = [`version/${version} ${os}`];
  const named = system(report);
  if (named) keys.push(`os/${named}`);
  if (matches(SYSTEM_LANGUAGE, report.system_language)) keys.push(`system_language/${report.system_language}`);
  for (const name of ["arch", "install", "language", "in_use_for"] as const)
    if (known(values[name], report[name])) keys.push(`${name}/${report[name]}`);
  if (report.first_this_week === true) keys.push("first_this_week");
  if (report.first_this_month === true) keys.push("first_this_month");

  const used = report.last_day_used as Partial<Record<string, unknown>> | null | undefined;
  if (used)
    keys.push(
      "last_day_used",
      ...listed("feature", values.features, used.features),
      ...listed("ai_provider", values.ai_providers, used.ai_providers),
      ...listed("server", values.servers, used.servers),
    );
  return keys;
}
