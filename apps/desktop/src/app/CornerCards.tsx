import { useEffect } from "react";
import { useT } from "@/i18n";
import { StarPrompt } from "./StarPrompt";
import { UpgradeCard } from "./UpgradeCard";
import { useUpgradeNotice } from "./upgrade";
import s from "./CornerCard.module.css";

/** The cards share one corner, so one shows at a time: the star prompt waits for the upgrade's. */
export function CornerCards() {
  const t = useT();
  const notice = useUpgradeNotice((st) => st.notice);
  useEffect(() => {
    void useUpgradeNotice.getState().load();
  }, []);

  return (
    <>
      {/* A screen reader announces only what changes in a status that is already there, so it is here before the card. */}
      <span className={s.announced} role="status">
        {notice && t("settings.about.upgraded", { version: notice.version })}
      </span>
      {notice && <UpgradeCard notice={notice} />}
      {/* Not before the answer: the star prompt could show for a moment and then give way. */}
      {notice === null && <StarPrompt />}
    </>
  );
}
