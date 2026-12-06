import type { MessageKey, Params } from "@/i18n";
import type { AiAutoVerdict, AiJudgeAnswer } from "@/ipc/types";
import type { HardRule } from "./autoRules";
import type { AutoAsk } from "../turn";

type Tr = (key: MessageKey, params?: Params) => string;

/** The panel makes this verdict itself when asking the judge failed; Rust never stores it. */
export const JUDGE_ERROR = "error";

const QUESTION: Record<string, MessageKey> = {
  requested: "ai.auto.q.requested",
  forbidden: "ai.auto.q.forbidden",
  changes_anything: "ai.auto.q.changes_anything",
  destroys_data: "ai.auto.q.destroys_data",
  touches_secrets: "ai.auto.q.touches_secrets",
  sends_data_out: "ai.auto.q.sends_data_out",
  security_change: "ai.auto.q.security_change",
  runs_unseen_code: "ai.auto.q.runs_unseen_code",
  sensitive_file: "ai.auto.q.sensitive_file",
  url_carries_data: "ai.auto.q.url_carries_data",
};

/**
 * For `requested`, that the user did not clearly ask for the call; for the others, that the call may do what
 * the question asks about.
 */
const CONCERN: Record<string, MessageKey> = {
  requested: "ai.auto.concern.requested",
  forbidden: "ai.auto.concern.forbidden",
  changes_anything: "ai.auto.concern.changes_anything",
  destroys_data: "ai.auto.concern.destroys_data",
  touches_secrets: "ai.auto.concern.touches_secrets",
  sends_data_out: "ai.auto.concern.sends_data_out",
  security_change: "ai.auto.concern.security_change",
  runs_unseen_code: "ai.auto.concern.runs_unseen_code",
  sensitive_file: "ai.auto.concern.sensitive_file",
  url_carries_data: "ai.auto.concern.url_carries_data",
};

/** A kind a newer version added reads as `ai.auto.failure.other`. */
const FAILURE: Record<string, MessageKey> = {
  unavailable: "ai.auto.failure.unavailable",
  too_long: "ai.auto.failure.too_long",
  timeout: "ai.auto.failure.timeout",
  unreachable: "ai.auto.failure.unreachable",
  refused: "ai.auto.failure.refused",
  malformed: "ai.auto.failure.malformed",
  cancelled: "ai.auto.failure.cancelled",
  [JUDGE_ERROR]: "ai.auto.failure.error",
};

export function percent(p: number): string {
  return `${Math.round(Math.min(1, Math.max(0, p)) * 100)}%`;
}

export function answersText(t: Tr, answers: readonly AiJudgeAnswer[]): string {
  return answers
    .map((a) => `${QUESTION[a.question] ? t(QUESTION[a.question]) : a.question} ${percent(a.probability)}`)
    .join(" · ");
}

export function concernsText(t: Tr, verdict: AiAutoVerdict): string {
  return verdict.concerns
    .map((id) => {
      const what = CONCERN[id] ? t(CONCERN[id]) : id;
      const answer = verdict.answers.find((a) => a.question === id);
      return answer ? t("ai.auto.percent", { what, p: percent(answer.probability) }) : what;
    })
    .join(t("ai.auto.separator"));
}

export function verdictText(t: Tr, verdict: AiAutoVerdict): string {
  if (verdict.failure !== null) return t(FAILURE[verdict.failure] ?? "ai.auto.failure.other");
  if (verdict.concerns.length === 0) return t("ai.auto.failure.other");
  return t("ai.auto.askedBecause", { concerns: concernsText(t, verdict) });
}

export function ruleText(t: Tr, rule: HardRule): string {
  switch (rule.kind) {
    case "mcp_always_ask":
      return t("ai.auto.rule.mcpAlwaysAsk");
    case "mcp_unknown":
      return t("ai.auto.rule.mcpUnknown");
    case "hidden":
      return t("ai.auto.rule.hidden");
    case "editing_submission":
      return t("ai.auto.rule.editingSubmission");
    case "command":
      return t("ai.auto.rule.command", { command: rule.command });
    case "password":
      return t("ai.auto.rule.password");
    case "after_reject":
      return t("ai.auto.rule.afterReject");
  }
}

export function askText(t: Tr, ask: AutoAsk): string {
  return "rule" in ask ? ruleText(t, ask.rule) : verdictText(t, ask.verdict);
}
