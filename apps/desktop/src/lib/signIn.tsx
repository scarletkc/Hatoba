import { useCallback, useState } from "react";
import { Button, LinkButton, toast, wordRuns } from "@hatoba/ui";
import { getLocale, t as tr, useT } from "@/i18n";
import type { SignInLink, SignInPageInput, SignInPageText } from "@/ipc/types";
import { writeClipboard } from "./clipboard";
import s from "./signIn.module.css";

/**
 * The page the browser shows when a sign-in comes back to Hatoba, in the app's language and theme.
 * `service` names who sends the sign-in code, as in "Cloudflare".
 */
export function signInPage(service: string): SignInPageInput {
  const lang = getLocale();
  // The page has no WordBreaks, so a zero-width space marks each break between CJK words.
  const breaks = (text: string) => wordRuns(text, lang).join("\u200b");
  const text = (title: string, body: string): SignInPageText => ({ title: breaks(title), text: breaks(body) });
  return {
    lang,
    dark: document.documentElement.dataset.theme === "dark",
    finishing: text(tr("signIn.page.finishing.title"), tr("signIn.page.finishing.text")),
    cancelled: text(tr("signIn.page.cancelled.title"), tr("signIn.page.cancelled.text")),
    out_of_date: text(tr("signIn.page.outOfDate.title"), tr("signIn.page.outOfDate.text")),
    failed: text(tr("signIn.page.failed.title"), tr("signIn.page.failed.text", { service })),
  };
}

/** The link of the sign-in that waits, once the backend has sent it. */
export function useSignInLink() {
  const [link, setLink] = useState<SignInLink | null>(null);
  const clear = useCallback(() => setLink(null), []);
  return { link, setLink, clear };
}

async function copy(link: SignInLink) {
  try {
    await writeClipboard(link.url);
    toast(tr("signIn.linkCopied"), "success");
  } catch {
    toast(tr("terminal.clipboardDenied"), "error");
  }
}

/** Disabled until the link arrives, so the row keeps its size. */
export function CopySignInLink({ link, button }: { link: SignInLink | null; button?: boolean }) {
  const t = useT();
  const onClick = () => {
    if (link) void copy(link);
  };
  if (button)
    return (
      <Button disabled={!link} onClick={onClick}>
        {t("signIn.copyLink")}
      </Button>
    );
  return (
    <LinkButton disabled={!link} onClick={onClick}>
      {t("signIn.copyLink")}
    </LinkButton>
  );
}

/** Copy Link and Cancel beside the status line of a sign-in that waits. */
export function SignInLinks({ link, onCancel }: { link: SignInLink | null; onCancel: () => void }) {
  const t = useT();
  return (
    <span className={s.links}>
      <CopySignInLink link={link} />
      <LinkButton onClick={onCancel}>{t("btn.cancel")}</LinkButton>
    </span>
  );
}
