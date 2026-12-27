import { useEffect } from "react";
import { useT } from "@/i18n";
import { StarPrompt } from "./StarPrompt";
import { useApp } from "./store";
import { UpdateFailedCard } from "./UpdateFailedCard";
import { UpgradeCard } from "./UpgradeCard";
import { UsageNotice } from "./UsageNotice";
import { useUpgradeNotice } from "./upgrade";
import s from "./CornerCard.module.css";

/** The cards share one corner, so one shows at a time, the one that asks for something first. */
export function CornerCards() {
  const t = useT();
  const { notice, failed } = useUpgradeNotice();
  // As the star prompt, not before the answer.
  const usage = useApp((st) => !st.prefs.usage_notice_seen) && failed === null;
  useEffect(() => {
    void useUpgradeNotice.getState().load();
  }, []);

  return (
    <>
      {/* A screen reader announces only what changes in a status that is already there, so it is here before the card. */}
      <span className={s.announced} role="status">
        {failed
          ? t("settings.about.upgradeFailed", { version: failed })
          : usage
            ? t("usage.notice.title")
            : notice && t("settings.about.upgraded", { version: notice.version })}
      </span>
      {failed && <UpdateFailedCard version={failed} />}
      {usage && <UsageNotice />}
      {!failed && !usage && notice && <UpgradeCard notice={notice} />}
      {/* Not before the answer: the star prompt could show for a moment and then give way. */}
      {failed === null && !usage && notice === null && <StarPrompt />}
    </>
  );
}
