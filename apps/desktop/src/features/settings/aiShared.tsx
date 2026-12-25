import { useState } from "react";
import { Button, Chip, StatusLine } from "@hatoba/ui";
import { errorMessage } from "@/app/errors";
import { useT, type MessageKey } from "@/i18n";
import { toAppError } from "@/ipc/api";
import type { AiTestResult } from "@/ipc/types";
import { cx } from "@/lib/cx";
import { failureOf } from "./aiLogic";
import s from "./aiShared.module.css";

type T = ReturnType<typeof useT>;

export function aiErrorDetail(t: T, e: unknown): { status: string | null; message: string | null } {
  const err = toAppError(e);
  if (err.code !== "ai") return { status: null, message: null };
  return {
    status: err.http_status ? t("aiSettings.err.status", { status: err.http_status }) : null,
    message: err.detail.trim() || null,
  };
}

export function aiErrorMessage(t: T, e: unknown): string {
  const err = toAppError(e);
  if (err.code !== "ai") return errorMessage(t, e);
  const { status, message } = aiErrorDetail(t, e);
  return [t("aiSettings.err.provider"), status, message].filter(Boolean).join(" · ");
}

export type TestState =
  | { state: "idle" }
  | { state: "running" }
  | { state: "done"; result: AiTestResult; model: string | null }
  | { state: "error"; status: string | null; detail: string | null };

export const IDLE: TestState = { state: "idle" };

export function testFailed(t: T, e: unknown): TestState {
  const { status, message } = aiErrorDetail(t, e);
  return { state: "error", status, detail: message ?? aiErrorMessage(t, e) };
}

export function TestConnection({
  scope,
  state,
  disabled,
  chatgpt,
  onRun,
}: {
  scope: "provider" | "search";
  state: TestState;
  disabled?: boolean;
  chatgpt?: boolean;
  onRun: () => void;
}) {
  const t = useT();
  const running = state.state === "running";
  // A new test keeps the last result on screen, dimmed, so the sheet doesn't shrink and grow again.
  const [shown, setShown] = useState(state);
  if (!running && state !== shown) setShown(state);
  const result = running ? shown : state;

  let line: string | null = null;
  let ok = false;
  let status: string | null = null;
  let detail: string | null = null;
  if (result.state === "done") {
    const r = result.result;
    ok = r.ok;
    if (r.ok) {
      line =
        scope === "search"
          ? t("aiSettings.search.test.ok")
          : result.model
            ? t("aiSettings.test.okModel", { model: result.model })
            : t("aiSettings.test.okList");
    } else {
      const failure = failureOf(r.failure);
      if (scope === "search") {
        const kind = failure === "unknown_model" ? "other" : failure;
        line = t(`aiSettings.search.test.fail.${kind}` as MessageKey);
      } else if (chatgpt && failure === "auth") {
        line = t("aiSettings.chatgpt.test.auth");
      } else {
        line = t(`aiSettings.test.fail.${failure}` as MessageKey, { model: result.model ?? "" });
      }
      status = r.status ? t("aiSettings.err.status", { status: r.status }) : null;
      detail = r.message?.trim() || null;
    }
  } else if (result.state === "error") {
    line = t("aiSettings.err.provider");
    status = result.status;
    detail = result.detail;
  }

  return (
    <div className={s.test}>
      <div>
        <Button icon="plugs-connected" busy={running} disabled={disabled} onClick={onRun}>
          {t("aiSettings.test")}
        </Button>
      </div>
      {line && (
        <div className={cx(s.testResult, running && s.testStale)} role="status" aria-busy={running}>
          <StatusLine tone={ok ? "success" : "error"}>
            {line}
            {status && (
              <Chip mono className={s.testStatus}>
                {status}
              </Chip>
            )}
          </StatusLine>
          {detail && <span className={cx(s.testDetail, "selectable")}>{detail}</span>}
        </div>
      )}
    </div>
  );
}
