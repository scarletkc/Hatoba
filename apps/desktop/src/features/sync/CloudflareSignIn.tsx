import { useEffect, useRef, useState } from "react";
import { LinkButton, StatusLine } from "@hatoba/ui";
import { useT } from "@/i18n";
import { api, toAppError } from "@/ipc/api";
import type { AppError, SignInLink, SignInPageInput } from "@/ipc/types";
import { CopySignInLink, signInPage, useSignInLink } from "@/lib/signIn";
import s from "./Wizard.module.css";

/**
 * One sign-in to Cloudflare at a time. Leaving the page gives up a sign-in that still waits for the
 * browser.
 */
export function useSignIn() {
  const [waiting, setWaiting] = useState(false);
  const { link, setLink, clear } = useSignInLink();
  const pending = useRef(false);

  useEffect(
    () => () => {
      if (pending.current) void api.deploy_sign_in_cancel();
    },
    [],
  );

  /** A cancelled sign-in calls neither `done` nor `failed`. */
  const signIn = async <R,>(
    start: (page: SignInPageInput, onLink: (link: SignInLink) => void) => Promise<R>,
    done: (result: R) => void,
    failed: (error: AppError) => void,
  ) => {
    if (pending.current) return;
    pending.current = true;
    clear();
    setWaiting(true);
    let outcome: { result: R } | { error: AppError };
    try {
      outcome = { result: await start(signInPage("Cloudflare"), setLink) };
    } catch (e) {
      outcome = { error: toAppError(e) };
    }
    pending.current = false;
    setWaiting(false);
    clear();
    if ("result" in outcome) done(outcome.result);
    else if (outcome.error.code !== "cancelled") failed(outcome.error);
  };

  return { waiting, link, signIn, cancel: () => void api.deploy_sign_in_cancel() };
}

export function SignInWaiting({ link, onCancel }: { link: SignInLink | null; onCancel: () => void }) {
  const t = useT();
  const noBrowser = link?.browser_opened === false;
  return (
    <span className={s.signInWaiting}>
      <StatusLine tone={noBrowser ? "warning" : "progress"}>
        {t(noBrowser ? "signIn.noBrowser" : "sync.dep.signIn.waiting")}
      </StatusLine>
      <CopySignInLink link={link} />
      <LinkButton onClick={onCancel}>{t("btn.cancel")}</LinkButton>
    </span>
  );
}
