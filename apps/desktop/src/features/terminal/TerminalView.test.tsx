import { act, useState } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useVaultData } from "@/app/data";
import { useApp } from "@/app/store";
import { useTabs, type SessionTab } from "@/app/tabs";
import type { LiveSession } from "@/session/session";

const viewRenders = vi.hoisted(() => new Map<string, number>());
const bodyRenders = vi.hoisted(() => new Map<string, number>());
const sessions = vi.hoisted(() => new Map<string, LiveSession>());
const startStats = vi.hoisted(() => vi.fn());
const stopStats = vi.hoisted(() => vi.fn());
const clearStats = vi.hoisted(() => vi.fn());

vi.hoisted(() => {
  Object.defineProperty(window, "matchMedia", {
    value: () => ({ matches: false, addEventListener() {} }),
    configurable: true,
  });
});

vi.mock("@/session/session", () => ({
  ensureSession: (tabId: string) => {
    viewRenders.set(tabId, (viewRenders.get(tabId) ?? 0) + 1);
    let s = sessions.get(tabId);
    if (!s) {
      s = {
        tabId,
        term: { hasSelection: () => false, getSelection: () => "", selectAll: vi.fn(), clear: vi.fn() },
        attach: vi.fn(),
        detach: vi.fn(),
        setActive: vi.fn(),
        focus: vi.fn(),
        disconnect: vi.fn(),
        copySelection: vi.fn(),
        pasteFromClipboard: vi.fn(),
        remoteTracksMouse: false,
      } as unknown as LiveSession;
      sessions.set(tabId, s);
    }
    return s;
  },
}));

vi.mock("./StatusBar", () => ({ StatusBar: () => <div data-part="status" /> }));
vi.mock("./Suggestions", () => ({
  SuggestionGhost: ({ session }: { session: LiveSession }) => {
    bodyRenders.set(session.tabId, (bodyRenders.get(session.tabId) ?? 0) + 1);
    return null;
  },
  SuggestionList: () => null,
}));
vi.mock("./FindBar", () => ({ FindBar: () => null }));
vi.mock("./ForwardsPopover", () => ({ ForwardsPopover: () => null }));
vi.mock("./StatsPopover", () => ({ StatsPopover: () => null }));
vi.mock("./Overlays", () => ({
  ConnectingOverlay: () => null,
  DisconnectedBanner: () => null,
  ErrorCard: () => null,
  LocalErrorCard: () => null,
  DeviceErrorCard: () => null,
}));
vi.mock("./stats", () => ({
  startStats,
  stopStats,
  clearStats,
  useSessionStats: () => undefined,
}));
vi.mock("@/features/sftp/SftpPanel", () => ({ SftpPanel: () => null }));

vi.mock("@/features/ai/lifecycle", () => ({ useAiLifecycle: () => {} }));
vi.mock("@/features/ai/AiPanel", () => ({ AiPanel: () => <aside data-part="ai" /> }));
vi.mock("@/features/hosts/HostsPage", () => ({ HostsPage: () => <div data-part="hosts" /> }));
vi.mock("@/features/hosts/ForwardsPage", () => ({ ForwardsPage: () => <div data-part="forwards" /> }));
vi.mock("@/features/hosts/HostEditPage", () => ({ HostEditPage: () => null }));
vi.mock("@/features/hosts/TelnetEditPage", () => ({ TelnetEditPage: () => null }));
vi.mock("@/features/keys/KeysPage", () => ({ KeysPage: () => <div data-part="keys" /> }));
vi.mock("@/features/snippets/SnippetsPage", () => ({ SnippetsPage: () => <div data-part="snippets" /> }));
vi.mock("@/app/Sidebar", () => ({ Sidebar: () => <nav data-part="sidebar" /> }));
vi.mock("@/app/TitleBar", () => ({ TitleBar: () => <header data-part="titlebar" /> }));
vi.mock("@/app/CornerCards", () => ({ CornerCards: () => null }));
vi.mock("@/app/launch", () => ({ useLaunches: () => {} }));
vi.mock("@/app/update", () => ({ useAutoUpdateCheck: () => {} }));
vi.mock("@/session/forwards", () => ({
  openForwards: vi.fn(),
  startForwardListeners: vi.fn(),
  useHostForwardRules: () => undefined,
}));
vi.mock("@/session/connections", () => ({
  useHostConnection: () => undefined,
}));

import { WorkspaceMain } from "@/app/Workspace";
import { patchInfo } from "@/session/info";
import { TerminalView } from "./TerminalView";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let unmount: (() => void) | null = null;

function mount(node: React.ReactElement) {
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  act(() => root.render(node));
  unmount = () => {
    act(() => root.unmount());
    host.remove();
  };
  return {
    rerender: (next: React.ReactElement) => act(() => root.render(next)),
    host,
  };
}

beforeEach(() => {
  vi.clearAllMocks();
  viewRenders.clear();
  bodyRenders.clear();
  sessions.clear();
  useVaultData.setState({ hosts: [], telnetHosts: [] });
  useTabs.setState({ tabs: [], active: "home", connectedOnce: false });
  useApp.setState((s) => ({
    phase: "unlocked",
    page: { kind: "hosts", group: null },
    prefs: { ...s.prefs, ai_panel_open: false },
  }));
});

afterEach(() => {
  unmount?.();
  unmount = null;
});

describe("TerminalView memoization", () => {
  it("skips re-rendering when a parent re-renders with identical tab and active props", () => {
    const tab: SessionTab = {
      id: "tab-memo",
      hostId: null,
      target: { address: "10.0.0.1", port: 22, username: "ops" },
      title: "ops@10.0.0.1",
      status: "connected",
      sessionId: "s1",
    };

    let bumpParent!: () => void;
    function Parent() {
      const [tick, setTick] = useState(0);
      bumpParent = () => setTick((n) => n + 1);
      return (
        <div data-tick={tick}>
          <TerminalView tab={tab} active />
        </div>
      );
    }

    mount(<Parent />);
    expect(viewRenders.get("tab-memo")).toBe(1);
    expect(bodyRenders.get("tab-memo")).toBe(1);

    act(() => bumpParent());
    act(() => bumpParent());
    expect(viewRenders.get("tab-memo")).toBe(1);
    expect(bodyRenders.get("tab-memo")).toBe(1);

    // Internal session info updates still re-render TerminalBody without re-running TerminalView.
    act(() => patchInfo("tab-memo", { latencyMs: 12 }));
    expect(viewRenders.get("tab-memo")).toBe(1);
    expect(bodyRenders.get("tab-memo")).toBe(2);
  });

  it("avoids re-rendering unaffected tabs in WorkspaceMain on navigation, AI toggle, tab switch, reorder, and sibling updates", async () => {
    const id1 = useTabs
      .getState()
      .openSession({ hostId: null, target: { address: "10.0.0.1", port: 22, username: "u1" } }, "u1");
    const id2 = useTabs
      .getState()
      .openSession({ hostId: null, target: { address: "10.0.0.2", port: 22, username: "u2" } }, "u2");
    const id3 = useTabs
      .getState()
      .openSession({ hostId: null, target: { address: "10.0.0.3", port: 22, username: "u3" } }, "u3");
    const counts = () => [viewRenders.get(id1), viewRenders.get(id2), viewRenders.get(id3)];

    mount(<WorkspaceMain />);
    expect(counts()).toEqual([1, 1, 1]);

    // Switching from tab 3 to Home re-renders only tab 3 (active: true -> false).
    act(() => useTabs.getState().activate("home"));
    expect(counts()).toEqual([1, 1, 2]);

    // Navigating across Home pages re-renders Main, not any mounted TerminalView.
    act(() => useApp.getState().navigate({ kind: "keys" }));
    act(() => useApp.getState().navigate({ kind: "forwards", hostId: null }));
    act(() => useApp.getState().navigate({ kind: "hosts", group: null }));
    expect(counts()).toEqual([1, 1, 2]);

    // Toggling the AI panel re-renders Main, not any mounted TerminalView.
    await act(async () => {
      useApp.setState((s) => ({ prefs: { ...s.prefs, ai_panel_open: true } }));
      await Promise.resolve();
    });
    act(() => useApp.setState((s) => ({ prefs: { ...s.prefs, ai_panel_open: false } })));
    expect(counts()).toEqual([1, 1, 2]);

    // Activating tab 1 re-renders only tab 1; tab 2 and tab 3 stay untouched.
    act(() => useTabs.getState().activate(id1));
    expect(counts()).toEqual([2, 1, 2]);

    // Switching from tab 1 to tab 2 re-renders only tab 1 and tab 2; tab 3 stays untouched.
    act(() => useTabs.getState().activate(id2));
    expect(counts()).toEqual([3, 2, 2]);

    // Updating tab 1's status re-renders only tab 1.
    act(() => useTabs.getState().update(id1, { status: "connected", sessionId: "sid-1" }));
    expect(counts()).toEqual([4, 2, 2]);

    // Reordering tabs keeps each tab reference and active state intact.
    act(() => useTabs.getState().moveTab(id1, 2));
    expect(counts()).toEqual([4, 2, 2]);

    // Locking stops stats sampling via TerminalBody's own unlocked subscription without re-running TerminalView.
    act(() => {
      patchInfo(id2, { statsOn: true });
      useTabs.getState().update(id2, { status: "connected", sessionId: "sid-2" });
    });
    expect(startStats).toHaveBeenCalledWith("sid-2");
    const beforeLock = counts();
    act(() => useApp.setState({ phase: "locked" }));
    expect(counts()).toEqual(beforeLock);
    expect(stopStats).toHaveBeenCalledWith("sid-2");
  });
});
