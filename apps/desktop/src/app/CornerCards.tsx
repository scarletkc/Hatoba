import { useEffect } from "react";
import { StarPrompt } from "./StarPrompt";
import { UpgradeCard } from "./UpgradeCard";
import { useUpgradeNotice } from "./upgrade";

/** The cards share one corner, so one shows at a time: the star prompt waits for the upgrade's. */
export function CornerCards() {
  const notice = useUpgradeNotice((st) => st.notice);
  useEffect(() => {
    void useUpgradeNotice.getState().load();
  }, []);

  // Before the answer, the star prompt could show for a moment and then give way.
  if (notice === undefined) return null;
  return notice ? <UpgradeCard notice={notice} /> : <StarPrompt />;
}
