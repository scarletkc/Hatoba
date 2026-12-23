import { useEffect, useRef, useState } from "react";
import { Button, Dialog, Icon, Spinner, WordBreaks, overlayStyles, toast, type ButtonProps } from "@hatoba/ui";
import { useT } from "@/i18n";
import { api, toAppError } from "@/ipc/api";
import type { AiChatgptSignIn, AiChatgptStatus, AiProviderView } from "@/ipc/types";
import { openExternal } from "@/lib/external";
import { CopySignInLink, signInPage, useSignInLink } from "@/lib/signIn";
import { aiErrorMessage } from "./aiShared";
import s from "./AiPane.module.css";

export const CHATGPT_USAGE_URL = "https://chatgpt.com/settings/usage";

export function chatgptRowKey(status: AiChatgptStatus) {
  switch (status) {
    case "signed_in":
      return null;
    case "signed_out":
      return "aiSettings.chatgpt.row.signed_out" as const;
    case "ended":
      return "aiSettings.chatgpt.row.ended" as const;
    case "plan_disabled":
      return "aiSettings.chatgpt.row.plan_disabled" as const;
  }
}

export function ContinueWithChatgptButton(props: Omit<ButtonProps, "icon" | "children">) {
  const t = useT();
  return (
    <Button {...props}>
      {/* Not the `icon` prop: its outlined, gray icon blurs this logo at 14px. */}
      <Icon name="open-ai-logo" fill size={14} />
      {t("aiSettings.chatgpt.continue")}
    </Button>
  );
}

type Phase =
  { state: "waiting" } | { state: "failed"; message: string } | { state: "welcome"; provider: AiProviderView };

export function ChatgptSignInDialog({
  onDone,
  onClose,
}: {
  onDone: (provider: AiProviderView) => void;
  onClose: () => void;
}) {
  const t = useT();
  const [phase, setPhase] = useState<Phase>({ state: "waiting" });
  const [attempt, setAttempt] = useState(0);
  const { link, setLink, clear } = useSignInLink();
  // Read through refs, so new functions on each render (from the parent, and `t`) do not restart the
  // sign-in, which would open the browser again.
  const done = useRef(onDone);
  done.current = onDone;
  const close = useRef(onClose);
  close.current = onClose;
  const tr = useRef(t);
  tr.current = t;
  /** The sign-in of the current attempt: StrictMode runs the effect twice, and the second run waits for
   * the same sign-in instead of opening the browser again. */
  const pending = useRef<{ attempt: number; result: Promise<AiChatgptSignIn> } | null>(null);
  const mounted = useRef(true);
  const waiting = useRef(false);
  const cancelTimer = useRef<number | undefined>(undefined);

  useEffect(() => {
    mounted.current = true;
    window.clearTimeout(cancelTimer.current);
    cancelTimer.current = undefined;
    return () => {
      mounted.current = false;
      // Deferred so StrictMode's synchronous remount clears it without cancelling the sign-in.
      cancelTimer.current = window.setTimeout(() => {
        cancelTimer.current = undefined;
        if (!mounted.current && waiting.current) {
          waiting.current = false;
          void api.ai_chatgpt_sign_in_cancel();
        }
      }, 0);
    };
  }, []);

  useEffect(() => {
    // Per run: a run that ended (StrictMode's first, or the dialog closed) settles unseen, apart from a
    // provider the sign-in added.
    let live = true;
    if (pending.current?.attempt !== attempt) {
      clear();
      waiting.current = true;
      pending.current = { attempt, result: api.ai_chatgpt_sign_in(null, signInPage("ChatGPT"), setLink) };
    }
    const signIn = pending.current.result;
    void (async () => {
      try {
        const result = await signIn;
        waiting.current = false;
        // The provider exists now, also when the dialog closed first (Cancel after the browser came back).
        done.current(result.provider);
        if (!live) return;
        if (result.provider.chatgpt?.status === "plan_disabled") {
          toast(tr.current("aiSettings.chatgpt.status.plan_disabled"), "error", 6000);
          close.current();
        } else if (result.first_sign_in) {
          setPhase({ state: "welcome", provider: result.provider });
        } else {
          toast(tr.current("aiSettings.chatgpt.signedIn"), "success");
          close.current();
        }
      } catch (e) {
        waiting.current = false;
        if (!live) return;
        if (toAppError(e).code === "cancelled") close.current();
        else setPhase({ state: "failed", message: aiErrorMessage(tr.current, e) });
      }
    })();
    return () => {
      live = false;
    };
  }, [attempt, clear, setLink]);

  const cancel = () => {
    waiting.current = false;
    void api.ai_chatgpt_sign_in_cancel();
    onClose();
  };

  if (phase.state === "welcome") {
    return (
      <Dialog
        title={t("aiSettings.chatgpt.welcome.title")}
        body={t("aiSettings.chatgpt.welcome.body")}
        icon="sparkle"
        onClose={onClose}
        actions={
          <>
            <Button onClick={() => void openExternal(CHATGPT_USAGE_URL)}>{t("aiSettings.chatgpt.manageUsage")}</Button>
            <Button variant="primary" autoFocus onClick={onClose}>
              {t("aiSettings.chatgpt.welcome.ok")}
            </Button>
          </>
        }
      />
    );
  }
  if (phase.state === "failed") {
    return (
      <Dialog
        title={t("aiSettings.chatgpt.failed.title")}
        body={<span className="selectable">{phase.message}</span>}
        icon="warning-circle"
        iconColor="var(--red)"
        onClose={onClose}
        actions={
          <>
            <Button onClick={onClose}>{t("btn.close")}</Button>
            <Button
              variant="primary"
              autoFocus
              onClick={() => {
                setPhase({ state: "waiting" });
                setAttempt((n) => n + 1);
              }}
            >
              {t("btn.retry")}
            </Button>
          </>
        }
      />
    );
  }
  const noBrowser = link?.browser_opened === false;
  return (
    <Dialog
      title={t("aiSettings.chatgpt.waiting.title")}
      body={
        <span className={s.waiting}>
          {noBrowser ? <Icon name="warning" size={14} fill color="var(--orange)" /> : <Spinner />}
          <span className={overlayStyles.dialogText}>
            <WordBreaks>{t(noBrowser ? "signIn.noBrowser" : "aiSettings.chatgpt.waiting.body")}</WordBreaks>
          </span>
        </span>
      }
      onClose={cancel}
      actions={
        <>
          <CopySignInLink link={link} button />
          <Button onClick={cancel}>{t("btn.cancel")}</Button>
        </>
      }
    />
  );
}
