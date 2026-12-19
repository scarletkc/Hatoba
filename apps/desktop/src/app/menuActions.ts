import { focusOwner } from "@hatoba/ui";
import type { AppMenuAction } from "@/ipc/types";
import { openExternal } from "@/lib/external";
import { bugReportUrl } from "@/lib/github";
import { runCommand } from "./commands";
import { COMMANDS, ZOOMS } from "./menuBar";
import { useApp } from "./store";
import { offerInstall, useUpdate } from "./update";
import { zoomAt } from "./zoomKeys";

/** What the title row's menu and the macOS menu bar run. Report a Problem and zoom work while locked, as their keys do. */
export function runAppMenuAction(action: AppMenuAction) {
  const app = useApp.getState();
  if (action === "report") return void openExternal(bugReportUrl(app.info));
  const zoom = ZOOMS[action];
  // The menu has handed the focus back by now, and the menu bar never takes it.
  if (zoom) return zoomAt(zoom, focusOwner(document.activeElement), app.info.platform);
  if (app.phase !== "unlocked") return;
  const command = COMMANDS[action];
  if (command) return runCommand(command);
  switch (action) {
    case "about":
      app.openSettings(true, "about");
      break;
    case "check_updates":
      app.openSettings(true, "about");
      void useUpdate.getState().check();
      break;
    case "update":
      void offerInstall();
      break;
  }
}
