import { useEffect, useRef, useState } from "react";
import { LinkButton, StatusLine } from "@hatoba/ui";
import { useT } from "@/i18n";
import { api, toAppError } from "@/ipc/api";
import type { AppError } from "@/ipc/types";
import s from "./Wizard.module.css";

/**
 * One sign-in to Cloudflare at a time. Leaving the page gives up a sign-in that still waits for the
 * browser.
 */
export function useSignIn() {
  const [waiting, setWaiting] = useState(false);
  const pending = useRef(false);

  useEffect(
    () => () => {
      if (pending.current) void api.deploy_sign_in_cancel();
    },
    [],
  );

  /** A cancelled sign-in calls neither `done` nor `failed`. */
  const signIn = async <R,>(start: () => Promise<R>, done: (result: R) => void, failed: (error: AppError) => void) => {
    if (pending.current) return;
    pending.current = true;
    setWaiting(true);
    let outcome: { result: R } | { error: AppError };
    try {
      outcome = { result: await start() };
    } catch (e) {
      outcome = { error: toAppError(e) };
    }
    pending.current = false;
    setWaiting(false);
    if ("result" in outcome) done(outcome.result);
    else if (outcome.error.code !== "cancelled") failed(outcome.error);
  };

  return { waiting, signIn, cancel: () => void api.deploy_sign_in_cancel() };
}

export function SignInWaiting({ onCancel }: { onCancel: () => void }) {
  const t = useT();
  return (
    <span className={s.signInWaiting}>
      <StatusLine tone="progress">{t("sync.dep.signIn.waiting")}</StatusLine>
      <LinkButton onClick={onCancel}>{t("btn.cancel")}</LinkButton>
    </span>
  );
}
