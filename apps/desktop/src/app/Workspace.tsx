import { useEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { toast } from "@hatoba/ui";
import { EditFilesHost } from "@/features/ai/calls/EditFiles";
import { useAiLifecycle } from "@/features/ai/lifecycle";
import { ForwardsPage } from "@/features/hosts/ForwardsPage";
import { HostEditPage } from "@/features/hosts/HostEditPage";
import { SerialEditPage } from "@/features/hosts/SerialEditPage";
import { TelnetEditPage } from "@/features/hosts/TelnetEditPage";
import { HostsPage } from "@/features/hosts/HostsPage";
import { KeysPage } from "@/features/keys/KeysPage";
import { EditDialogs } from "@/features/sftp/EditDialogs";
import { SnippetsPage } from "@/features/snippets/SnippetsPage";
import { SessionDialogs } from "@/features/terminal/SessionDialogs";
import { TerminalView } from "@/features/terminal/TerminalView";
import { useT } from "@/i18n";
import { api } from "@/ipc/api";
import { lazyModule, useLazyModule, type LazyModule } from "@/lib/lazyModule";
import { startForwardListeners } from "@/session/forwards";
import { startSessionListeners } from "@/session/listeners";
import { CornerCards } from "./CornerCards";
import { useLaunches } from "./launch";
import { canGoBack, canGoForward, useHistory } from "./history";
import { LoadFailed } from "./LoadFailed";
import { useMenuBarPlace } from "./menuBar";
import { runCommand } from "./commands";
import { useShortcuts } from "./shortcuts";
import { Sidebar } from "./Sidebar";
import { useSidebarAutoFold, useSidebarMode, useSidebarWidth } from "./sidebarLayout";
import { useApp, type Page } from "./store";
import { useTabs } from "./tabs";
import { TitleBar } from "./TitleBar";
import { useAutoUpdateCheck } from "./update";
import { UpdateDialog } from "./UpdateDialog";
import s from "./App.module.css";

// Opened on demand, and loaded when the workspace is idle so that the first open rarely waits.
const aiPanel = lazyModule(() => import("@/features/ai/AiPanel"));
const settings = lazyModule(() => import("@/features/settings/SettingsWindow"));
const syncPage = lazyModule(() => import("@/features/sync/SyncPage"));

/** Tells the menu bar whether there is a session to close and a page to go back or forward to. */
function useFeedMenuBar() {
  const onHome = useTabs((st) => st.active === "home");
  const back = useHistory(canGoBack);
  const forward = useHistory(canGoForward);
  useEffect(() => {
    useMenuBarPlace.setState({ onHome, back, forward });
  }, [onHome, back, forward]);
}

/** Awaited with the workspace's code, so a panel left open shows with the first frame. */
export async function warm() {
  if (useApp.getState().prefs.ai_panel_open) await aiPanel.load().catch(() => {});
}

/**
 * The windows past the lock screen, which the lock screen goes between. Once its code has loaded
 * it stays mounted, so its listeners register once and sessions outlive a lock.
 */
export function WorkspaceMain() {
  const phase = useApp((st) => st.phase);
  const hasSessions = useTabs((st) => st.tabs.length > 0);
  const unlocked = phase === "unlocked";

  useAiLifecycle();
  useFeedMenuBar();
  useActivityPing(unlocked);
  useAutoUpdateCheck(unlocked);
  useLaunches(unlocked);
  usePrewarm(unlocked);
  // Wired once unlocked, and kept, so a connection lost behind the lock screen still notifies.
  useEffect(() => {
    if (unlocked) startForwardListeners();
  }, [unlocked]);

  const locked = phase === "locked";
  // Sessions stay mounted (and connected) behind the lock screen, but are hidden.
  if (locked && !hasSessions) return null;
  return (
    <div
      className={s.main}
      aria-hidden={locked}
      data-locked={locked || undefined}
      style={locked ? { visibility: "hidden" } : undefined}
    >
      <Main />
    </div>
  );
}

export function WorkspaceDialogs() {
  const t = useT();
  const locked = useApp((st) => st.phase !== "unlocked");
  const settingsOpen = useApp((st) => st.settingsOpen);
  const settingsWindow = useLazyModule(settings, !locked && settingsOpen);
  const SettingsWindow = settingsWindow.module?.SettingsWindow;
  // Also behind the lock screen, where quitting asks about the files that a reload left in editing.
  useEffect(() => startSessionListeners(), []);
  // Closed again, so that the next open tries the code once more.
  useEffect(() => {
    if (!settingsWindow.failed) return;
    toast(t("err.internal"), "error");
    useApp.getState().openSettings(false);
  }, [settingsWindow.failed, t]);
  return (
    <>
      {!locked && settingsOpen && SettingsWindow && (
        <SettingsWindow onClose={() => useApp.getState().openSettings(false)} />
      )}
      {!locked && <SessionDialogs />}
      <EditDialogs locked={locked} />
      <UpdateDialog />
      <EditFilesHost />
    </>
  );
}

function Main() {
  const t = useT();
  const page = useApp((st) => st.page);
  const platform = useApp((st) => st.info.platform);
  const aiOpen = useApp((st) => st.prefs.ai_panel_open);
  // A panel restored open after unlocking appears right away; opening it by hand still slides in.
  const [restoredAiOpen, setRestoredAiOpen] = useState(aiOpen);
  useEffect(() => {
    if (!aiOpen && restoredAiOpen) setRestoredAiOpen(false);
  }, [aiOpen, restoredAiOpen]);
  const tabs = useTabs((st) => st.tabs);
  const active = useTabs((st) => st.active);
  // Only the terminals stay mounted behind the lock screen; the page and its dialogs go.
  const locked = useApp((st) => st.phase === "locked");
  const showPage = active === "home" && !locked;
  const panel = useLazyModule(aiPanel, aiOpen);
  const AiPanel = panel.module?.AiPanel;
  // Hiding the panel and showing it again tries the code once more.
  useEffect(() => {
    if (panel.failed) toast(t("err.internal"), "error");
  }, [panel.failed, t]);

  useShortcuts(platform, runCommand);

  return (
    <Frame sidebar={<Sidebar onNewTab={() => runCommand("newTab")} />}>
      <div className={s.content}>
        <div className={s.body}>
          {showPage && (
            // A new page fades in, keyed so that going from one to another plays it again.
            <div key={page.kind} className={s.page}>
              <HomePage page={page} />
            </div>
          )}
          {tabs.map((tab) => (
            <TerminalView key={tab.id} tab={tab} active={active === tab.id} />
          ))}
          {showPage && <CornerCards />}
        </div>
        {aiOpen && AiPanel && <AiPanel slotId={active} animate={!restoredAiOpen} />}
      </div>
    </Frame>
  );
}

/**
 * The title row and the sidebar around the content. Apart from Main, so that dragging the sidebar's edge
 * re-renders the frame and not the page inside it.
 */
function Frame({ sidebar, children }: { sidebar: ReactNode; children: ReactNode }) {
  const ref = useRef<HTMLDivElement>(null);
  const mode = useSidebarMode();
  const width = useSidebarWidth();
  useSidebarAutoFold(ref);
  return (
    <div
      ref={ref}
      className={s.window}
      data-sidebar={mode}
      style={{ "--sidebar-width": `${width}px` } as CSSProperties}
    >
      <TitleBar />
      {mode !== "hidden" && sidebar}
      {children}
    </div>
  );
}

function HomePage({ page }: { page: Page }) {
  switch (page.kind) {
    case "hosts":
      return <HostsPage group={page.group} />;
    case "host-edit":
      return (
        <HostEditPage
          key={page.hostId ?? `new:${page.prefill ? JSON.stringify(page.prefill) : ""}${page.draft ? ":draft" : ""}`}
          hostId={page.hostId}
          groupId={page.groupId}
          back={page.back}
          prefill={page.prefill}
          draft={page.draft}
        />
      );
    case "telnet-edit":
      return (
        <TelnetEditPage
          key={page.hostId ?? `new-telnet${page.draft ? ":draft" : ""}`}
          hostId={page.hostId}
          groupId={page.groupId}
          back={page.back}
          draft={page.draft}
        />
      );
    case "serial-edit":
      return (
        <SerialEditPage
          key={page.hostId ?? `new-serial${page.draft ? ":draft" : ""}`}
          hostId={page.hostId}
          groupId={page.groupId}
          back={page.back}
          draft={page.draft}
        />
      );
    case "keys":
      return <KeysPage />;
    case "snippets":
      return <SnippetsPage />;
    case "sync":
      return <SyncHome />;
    case "forwards":
      return <ForwardsPage hostId={page.hostId} />;
  }
}

function SyncHome() {
  const sync = useLazyModule(syncPage, true);
  if (sync.module) return <sync.module.SyncPage />;
  return sync.failed ? <LoadFailed onRetry={sync.retry} /> : null;
}

const PREWARM: LazyModule<unknown>[] = [aiPanel, settings, syncPage];

/** After the home page has shown, so the first open of these rarely waits for its code. */
function usePrewarm(unlocked: boolean) {
  useEffect(() => {
    if (!unlocked) return;
    const warmAll = () => PREWARM.forEach((part) => part.preload());
    // WebKit has no requestIdleCallback.
    if (typeof window.requestIdleCallback !== "function") {
      const timer = window.setTimeout(warmAll, 1000);
      return () => window.clearTimeout(timer);
    }
    const handle = window.requestIdleCallback(warmAll, { timeout: 5000 });
    return () => window.cancelIdleCallback(handle);
  }, [unlocked]);
}

function useActivityPing(enabled: boolean) {
  const last = useRef(0);
  useEffect(() => {
    if (!enabled) return;
    const ping = () => {
      const now = Date.now();
      if (now - last.current < 20_000) return;
      last.current = now;
      void api.activity_ping().catch(() => {});
    };
    window.addEventListener("keydown", ping, true);
    window.addEventListener("mousedown", ping, true);
    window.addEventListener("wheel", ping, { capture: true, passive: true });
    return () => {
      window.removeEventListener("keydown", ping, true);
      window.removeEventListener("mousedown", ping, true);
      window.removeEventListener("wheel", ping, true);
    };
  }, [enabled]);
}
