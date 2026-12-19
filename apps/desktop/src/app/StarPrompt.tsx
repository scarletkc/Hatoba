import { useEffect } from "react";
import { Button } from "@hatoba/ui";
import { useT } from "@/i18n";
import { openExternal } from "@/lib/external";
import { REPO_URL, bugReportUrl } from "@/lib/github";
import { CornerCard } from "./CornerCard";
import { useHasConnected, useStarPrompt, useStarPromptDue } from "./star";
import { useApp } from "./store";
import { useTabs } from "./tabs";

export function StarPrompt() {
  const t = useT();
  const info = useApp((st) => st.info);
  const due = useStarPromptDue(useHasConnected());
  const home = useTabs((st) => st.active === "home");
  useEffect(() => {
    void useStarPrompt.getState().load();
  }, []);

  if (!home || !due) return null;
  const { finish } = useStarPrompt.getState();
  const open = (url: string) => {
    finish();
    void openExternal(url);
  };
  return (
    <CornerCard
      icon="star"
      tone="orange"
      title={t("sidebar.star.title")}
      body={t("sidebar.star.body")}
      onClose={finish}
      actions={
        <>
          <Button size="sm" variant="primary" onClick={() => open(REPO_URL)}>
            {t("sidebar.star.star")}
          </Button>
          <Button size="sm" onClick={() => open(bugReportUrl(info))}>
            {t("sidebar.star.report")}
          </Button>
        </>
      }
    />
  );
}
