import { useEffect } from "react";
import { useApp } from "@/app/store";
import { useTabs } from "@/app/tabs";
import { useBackendEvent } from "@/ipc/useBackendEvent";
import { dropHistoryReads, loadCatalog, refreshAfterSync } from "./actions/conversations";
import { detachSlot, isReloadingSlot, openNotified, reloadAll, reloadSlot, resetForLock } from "./actions/slots";
import { dismissAllSuggestions } from "./actions/suggestions";
import { applyMcpStatus, loadMcp, resetMcp, useMcp } from "./mcp";
import { useAi } from "./store";

function dropVaultData() {
  dropHistoryReads();
  resetForLock();
  resetMcp();
}

/**
 * Mounted once in the workspace, which stays mounted behind the lock screen, so it also runs while
 * the panel is closed and after a lock.
 */
export function useAiLifecycle() {
  const phase = useApp((st) => st.phase);

  useEffect(() => {
    if (phase === "unlocked") {
      void loadCatalog();
      reloadAll();
      void loadMcp();
    } else if (phase === "locked") {
      dropVaultData();
    }
  }, [phase]);

  // Locking stops every turn in Rust; reset what was in flight here.
  useBackendEvent("vault://locked", dropVaultData);
  // A pull may bring entries, titles and providers from other devices. A round that brings
  // nothing new sends no change, so it reads nothing again. Scope `ai` covers only conversations,
  // messages and memories, so providers, settings and MCP servers do not need a reload.
  useBackendEvent("vault://changed", ({ scope }) => {
    if (useApp.getState().phase !== "unlocked") return;
    refreshAfterSync();
    if (scope !== "ai") {
      void loadCatalog();
      if (useMcp.getState().servers) void loadMcp();
    }
  });
  // Servers start, stop and fail on their own.
  useBackendEvent("ai://mcp-status", (status) => {
    if (useApp.getState().phase === "unlocked") applyMcpStatus(status);
  });
  useBackendEvent("app://notification-click", (target) => {
    if (useApp.getState().phase === "unlocked") openNotified(target);
  });

  useEffect(
    () =>
      useTabs.subscribe((st, prev) => {
        if (st.tabs === prev.tabs) return;
        const open = new Set(st.tabs.map((x) => x.id));
        const { slots, selections, background } = useAi.getState();
        const held = new Set(Object.values(background));
        for (const tab of prev.tabs)
          if (!open.has(tab.id) && (slots[tab.id] || selections[tab.id] || held.has(tab.id))) detachSlot(tab.id);
      }),
    [],
  );

  useEffect(
    () =>
      useApp.subscribe((st, prev) => {
        if (!prev.settingsOpen || st.settingsOpen || st.phase !== "unlocked") return;
        void loadCatalog();
        void loadMcp();
      }),
    [],
  );

  // Turning suggestions off takes away the ones shown or on their way.
  useEffect(
    () =>
      useApp.subscribe((st, prev) => {
        if (prev.prefs.ai_prompt_suggestions && !st.prefs.ai_prompt_suggestions) dismissAllSuggestions();
      }),
    [],
  );

  // A turn or a compaction an earlier page started runs on in Rust without events here: poll until it ends.
  const remote = useAi((st) => Object.values(st.slots).some((s) => s.remoteRunning));
  useEffect(() => {
    if (!remote) return;
    const timer = window.setInterval(() => {
      for (const [id, s] of Object.entries(useAi.getState().slots))
        if (s.remoteRunning && !isReloadingSlot(id)) void reloadSlot(id);
    }, 2000);
    return () => window.clearInterval(timer);
  }, [remote]);
}
