import { useT } from "@/i18n";
import type { ImportCandidate, ImportProblem, ImportWarning } from "@/ipc/types";
import { ENV_MAX_BYTES, ENV_MAX_VARS, ENV_NAME_MAX_CHARS, ENV_VALUE_MAX_CHARS } from "@/lib/envVars";
import { CandidateLocation } from "./CandidateLocation";
import s from "./ImportWarnings.module.css";

type T = ReturnType<typeof useT>;

type Reason<K extends ImportProblem["kind"]> = Extract<ImportProblem, { kind: K; reason: unknown }>["reason"];

function proxyReason(t: T, reason: Reason<"proxy_rejected">): string {
  switch (reason) {
    case "address":
      return t("settings.proxy.err.addressInvalid");
    case "username":
      return t("hosts.env.err.valueInvalid");
    case "username_colon":
      return t("settings.proxy.err.usernameColon");
    case "too_long":
      return t("settings.proxy.err.tooLong");
  }
}

function envReason(t: T, reason: Reason<"env_rejected">): string {
  switch (reason) {
    case "name":
      return t("hosts.env.err.nameInvalid");
    case "name_too_long":
      return t("hosts.env.err.nameTooLong", { max: ENV_NAME_MAX_CHARS });
    case "value":
      return t("hosts.env.err.valueInvalid");
    case "value_too_long":
      return t("hosts.env.err.valueTooLong", { max: ENV_VALUE_MAX_CHARS.toLocaleString(t.locale) });
    case "too_many":
      return t("hosts.env.full", { max: ENV_MAX_VARS });
    case "too_large":
      return t("hosts.env.err.tooLarge", { max: `${ENV_MAX_BYTES / 1024} KB` });
  }
}

function problemText(t: T, problem: ImportProblem, app: string): string {
  switch (problem.kind) {
    case "key_rejected":
      return t("hosts.import.problem.key_rejected", {
        path: problem.path,
        reason: t(`key.err.${problem.reason}`),
      });
    case "key_kept":
      return problem.key
        ? t("hosts.import.problem.key_kept", { key: problem.key, app })
        : t("hosts.import.problem.key_kept_unnamed", { app });
    case "proxy_rejected":
      return t("hosts.import.problem.proxy_rejected", {
        proxy: problem.proxy,
        reason: proxyReason(t, problem.reason),
      });
    case "env_rejected":
      return t("hosts.import.problem.env_rejected", { name: problem.name, reason: envReason(t, problem.reason) });
    default: {
      const { kind, ...values } = problem;
      return t(`hosts.import.problem.${kind}`, values);
    }
  }
}

/** What an import left out, by host. `app` is null for `~/.ssh/config`, which keeps no keys itself. */
export function ImportWarnings({
  warnings,
  candidates,
  app,
}: {
  warnings: ImportWarning[];
  candidates: ImportCandidate[];
  app: string | null;
}) {
  const t = useT();
  const problems = new Map(warnings.map((w) => [w.id, w.problems]));
  return (
    <ul className={s.hosts}>
      {candidates
        .filter((c) => problems.has(c.id))
        .map((c) => (
          <li key={c.id} className={s.host}>
            <div className={s.head}>
              <span className={s.name}>{c.name}</span>
              <CandidateLocation candidate={c} />
            </div>
            <ul className={s.problems}>
              {problems.get(c.id)?.map((p, i) => (
                <li key={i}>{problemText(t, p, app ?? "")}</li>
              ))}
            </ul>
          </li>
        ))}
    </ul>
  );
}
