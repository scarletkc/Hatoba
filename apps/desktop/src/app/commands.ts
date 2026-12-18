import { toggleAiPanel } from "@/features/ai/actions";
import { useHostsUi } from "@/features/hosts/ui";
import { closeSessionTab, openLocalTerminal } from "@/session/connect";
import { goBack, goForward } from "./history";
import type { ShortcutAction } from "./shortcuts";
import { focusOutOfSidebar } from "./Sidebar";
import { toggleSidebar } from "./sidebarLayout";
import { useApp } from "./store";
import { useTabs } from "./tabs";

const SWITCHES_VIEW = new Set<ShortcutAction>(["search", "newTab", "back", "forward", "nextTab", "prevTab"]);

/** What Hatoba's shortcuts and the same items of the app menu do. */
export function runCommand(action: ShortcutAction) {
  const app = useApp.getState();
  // Behind the lock screen the tabs stay as they are.
  if (app.phase === "locked") return;
  // Behind a dialog, another session's terminal or the host search would take the focus, under the dialog.
  if (SWITCHES_VIEW.has(action) && document.querySelector("[aria-modal]")) return;
  const tabsState = useTabs.getState();
  switch (action) {
    case "search":
    case "newTab":
      if (app.page.kind !== "hosts") {
        app.navigate({ kind: "hosts", group: null });
        useHostsUi.getState().clearFilters();
      }
      tabsState.activate("home");
      app.focusSearch();
      break;
    case "newLocal":
      void openLocalTerminal();
      break;
    case "closeTab":
      if (tabsState.active !== "home") void closeSessionTab(tabsState.active);
      break;
    case "nextTab":
      tabsState.cycle(1);
      break;
    case "prevTab":
      tabsState.cycle(-1);
      break;
    case "settings":
      app.openSettings(true);
      break;
    case "lock":
      void app.lock();
      break;
    case "aiPanel":
      toggleAiPanel();
      break;
    case "sidebar":
      focusOutOfSidebar();
      toggleSidebar();
      break;
    case "back":
      goBack();
      break;
    case "forward":
      goForward();
      break;
  }
}
