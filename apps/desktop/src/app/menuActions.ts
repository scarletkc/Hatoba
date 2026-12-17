import { toggleAiPanel } from "@/features/ai/actions";
import type { AppMenuAction } from "@/ipc/types";
import { openExternal } from "@/lib/external";
import { bugReportUrl } from "@/lib/github";
import { focusOutOfSidebar } from "./Sidebar";
import { toggleSidebar } from "./sidebarLayout";
import { useApp } from "./store";
import { offerInstall, useUpdate } from "./update";

/** What the title row's menu and the macOS menu bar run. Only Report a Problem works while locked. */
export function runAppMenuAction(action: AppMenuAction) {
  const app = useApp.getState();
  if (action === "report") return void openExternal(bugReportUrl(app.info));
  if (app.phase !== "unlocked") return;
  switch (action) {
    case "about":
      app.openSettings(true, "about");
      break;
    case "check_updates":
      app.openSettings(true, "about");
      void useUpdate.getState().check();
      break;
    case "update":
      offerInstall();
      break;
    case "settings":
      app.openSettings(true);
      break;
    case "lock":
      void app.lock();
      break;
    case "sidebar":
      focusOutOfSidebar();
      toggleSidebar();
      break;
    case "ai_panel":
      toggleAiPanel();
      break;
  }
}
