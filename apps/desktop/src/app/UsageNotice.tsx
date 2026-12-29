import { useEffect, useState } from "react";
import { Button, LinkButton, toast } from "@hatoba/ui";
import { useT } from "@/i18n";
import { api } from "@/ipc/api";
import type { LocalPrefs } from "@/ipc/types";
import { openExternal } from "@/lib/external";
import { PRIVACY_URL, USAGE_CLIENT_URL, USAGE_SERVER_URL } from "@/lib/github";
import { TextSheet } from "@/lib/TextSheet";
import { CornerCard } from "./CornerCard";
import { errorMessage } from "./errors";
import { useApp } from "./store";
import { usageLocale } from "./telemetry";

/** Tells of the usage statistics before any are kept or sent. Until the user closes it, none are. */
export function UsageNotice() {
  const t = useT();
  const answer = (usage_statistics: LocalPrefs["usage_statistics"]) => {
    const { prefs, setPrefs } = useApp.getState();
    setPrefs({ ...prefs, usage_statistics, usage_notice_seen: true }).catch((e) => toast(errorMessage(t, e), "error"));
  };
  return (
    <CornerCard
      icon="chart-bar"
      tone="accent"
      title={t("usage.notice.title")}
      body={t("usage.notice.body")}
      link={<UsagePreviewLink />}
      onClose={() => answer(true)}
      actions={
        <>
          <Button size="sm" variant="primary" onClick={() => answer(true)}>
            {t("usage.notice.ok")}
          </Button>
          <Button size="sm" onClick={() => answer(false)}>
            {t("usage.notice.off")}
          </Button>
        </>
      }
    />
  );
}

export function UsagePreviewLink() {
  const t = useT();
  const [open, setOpen] = useState(false);
  return (
    <>
      <LinkButton onClick={() => setOpen(true)}>{t("usage.preview.open")}</LinkButton>
      {open && <UsagePreview onClose={() => setOpen(false)} />}
    </>
  );
}

function UsagePreview({ onClose }: { onClose: () => void }) {
  const t = useT();
  const [report, setReport] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    api.telemetry_preview(usageLocale()).then(
      (text) => live && setReport(text),
      (e) => {
        if (!live) return;
        toast(errorMessage(t, e), "error");
        onClose();
      },
    );
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- read once for each opening
  }, []);
  if (report === null) return null;
  return (
    <TextSheet
      title={t("usage.preview.title")}
      subtitle={t("usage.preview.subtitle")}
      text={report}
      link={
        <>
          <LinkButton icon="arrow-up-right" onClick={() => void openExternal(USAGE_CLIENT_URL)}>
            {t("usage.preview.client")}
          </LinkButton>
          <LinkButton icon="arrow-up-right" onClick={() => void openExternal(USAGE_SERVER_URL)}>
            {t("usage.preview.server")}
          </LinkButton>
          <LinkButton icon="arrow-up-right" onClick={() => void openExternal(PRIVACY_URL)}>
            {t("usage.preview.policy")}
          </LinkButton>
        </>
      }
      onClose={onClose}
    />
  );
}
