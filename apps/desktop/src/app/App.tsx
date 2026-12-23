import { useLayoutEffect, useRef } from "react";
import { ConfirmHost, ToastHost, setOverlaysLocked } from "@hatoba/ui";
import { clearReadouts } from "@/features/dashboard/readings";
import { EditDialogs } from "@/features/sftp/EditDialogs";
import { UnlockScreen } from "@/features/unlock/UnlockScreen";
import { api } from "@/ipc/api";
import { useBackendEvent } from "@/ipc/useBackendEvent";
import { useLazyModule } from "@/lib/lazyModule";
import { ClosePrompt, useTrayMenu } from "./ClosePrompt";
import { ContextMenuHost } from "./ContextMenu";
import { LoadFailed } from "./LoadFailed";
import { useMenuBar } from "./menuBar";
import { addLockListener, noteLocked, removeLockListener } from "./boot";
import { onboarding, workspace } from "./parts";
import { ResizeHandles } from "./ResizeHandles";
import { useVaultData } from "./data";
import { useZoomKeys } from "./zoomKeys";
import { ZoomHud } from "./ZoomHud";
import { TrafficLights } from "./TrafficLights";
import { applyExternalZoom, useApp } from "./store";
import { WindowChrome } from "./WindowChrome";

// Synchronous with the phase change, so no dialog shows above the lock screen for a frame.
useApp.subscribe((st) => setOverlaysLocked(st.phase === "locked"));

/**
 * What every phase needs, and the lock screen. The workspace and onboarding load on their own, so
 * a locked vault shows its lock screen without them.
 */
export function App() {
  const phase = useApp((st) => st.phase);
  const platform = useApp((st) => st.info.platform);
  const ws = useLazyModule(workspace, phase === "unlocked");
  const wizard = useLazyModule(onboarding, phase === "onboarding");

  useGlobalEvents();
  useWindowChrome();
  useZoomKeys(platform);
  useTrayMenu();
  useMenuBar();

  if (phase === "boot") return null;
  const overlays = (
    <>
      {/* Not with the workspace: quitting waits for its question, whether or not that code has loaded. */}
      <EditDialogs locked={phase !== "unlocked"} />
      <ConfirmHost />
      <ClosePrompt />
      <ToastHost />
      <ZoomHud />
      <ContextMenuHost platform={platform} />
      <ResizeHandles platform={platform} />
      <TrafficLights platform={platform} />
    </>
  );
  if (phase === "onboarding")
    return (
      <>
        {wizard.module ? <wizard.module.Onboarding /> : wizard.failed && <Failed onRetry={wizard.retry} />}
        {overlays}
      </>
    );

  const locked = phase === "locked";
  const Workspace = ws.module;
  // Each part keeps its place in the list, so the lock screen stays mounted (and its unlock goes
  // on) when the workspace's code arrives during an unlock.
  return (
    <>
      {Workspace && <Workspace.WorkspaceMain />}
      {locked && <UnlockScreen />}
      {!locked && ws.failed && <Failed onRetry={ws.retry} />}
      {Workspace && <Workspace.WorkspaceDialogs />}
      {overlays}
    </>
  );
}

function Failed({ onRetry }: { onRetry: () => void }) {
  return (
    <div style={{ position: "fixed", inset: 0, display: "flex", flexDirection: "column", background: "var(--win)" }}>
      <WindowChrome />
      <LoadFailed onRetry={onRetry} />
    </div>
  );
}

function useGlobalEvents() {
  const chromePushed = useRef(false);

  useBackendEvent(
    "vault://locked",
    ({ reason }) => {
      noteLocked();
      // The readings are not kept behind the lock screen.
      clearReadouts();
      useApp.setState({ lockReason: reason });
      useApp.getState().setPhase("locked");
      useApp.getState().openSettings(false);
      void useApp.getState().refreshVault();
    },
    { onSubscribed: addLockListener, onUnsubscribed: removeLockListener },
  );

  // The status says nothing about the items: a round that brings nothing new reads nothing again.
  useBackendEvent("sync://status", (status) => useApp.getState().setSync(status));

  // A pull or a write here, the assistant's included, which settings panes may show.
  useBackendEvent("vault://changed", ({ scope }) => {
    if (useApp.getState().phase !== "unlocked") return;
    if (scope === "all") void useVaultData.getState().reload();
    useApp.getState().refreshSynced();
  });

  useBackendEvent("window://zoom", applyExternalZoom);

  useBackendEvent(
    "window://chrome",
    ({ floating }) => {
      chromePushed.current = true;
      useApp.setState({ floating });
    },
    {
      // A chrome change between the boot-time read and this listener would be lost, so
      // re-read once the listener is registered. Errors are ignored: the next event wins.
      onSubscribed: (isActive) => {
        if (useApp.getState().info.platform !== "linux") return;
        chromePushed.current = false;
        void api
          .window_floating()
          .then((floating) => {
            if (isActive() && !chromePushed.current) useApp.setState({ floating });
          })
          .catch(() => {});
      },
    },
  );
}

/**
 * Mirrors the store's floating state to :root[data-floating], which gates the painted window
 * chrome's CSS (Linux). A layout effect puts the attribute on before the first painted frame.
 */
function useWindowChrome() {
  const floating = useApp((st) => st.floating);
  useLayoutEffect(() => {
    const root = document.documentElement;
    if (floating) root.dataset.floating = "";
    else delete root.dataset.floating;
  }, [floating]);
}
