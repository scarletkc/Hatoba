import "@xterm/xterm/css/xterm.css";
import { memo, useCallback, useEffect, useLayoutEffect, useRef, useState, type MouseEvent } from "react";
import { ContextMenu, toast, useMenu, type MenuEntry } from "@hatoba/ui";
import { useVaultData } from "@/app/data";
import { errorMessage } from "@/app/errors";
import { useApp } from "@/app/store";
import { isSshTab, type SessionTab } from "@/app/tabs";
import { useTerminalWheelZoom } from "@/app/zoomKeys";
import { askAi as askAiAbout, askAiAboutConnection } from "@/features/ai/actions";
import { SftpPanel } from "@/features/sftp/SftpPanel";
import { SnippetDialog } from "@/features/snippets/SnippetDialog";
import { useT } from "@/i18n";
import { api } from "@/ipc/api";
import { shortcutLabel } from "@/lib/platform";
import { cx } from "@/lib/cx";
import { editSessionHost, reconnectOnOtherPort, reconnectSession, saveTargetAsHost } from "@/session/connect";
import { useHostConnection } from "@/session/connections";
import { openForwards, useHostForwardRules } from "@/session/forwards";
import { patchInfo, useSessionInfo } from "@/session/info";
import { shellName } from "@/session/localShells";
import { formatTarget, formatTelnetTarget, quickHostId, savedHostFor } from "@/session/quickConnect";
import { formatSerialTarget } from "@/session/serial";
import { ensureSession, type LiveSession } from "@/session/session";
import { useTermSettings, useTerminalChrome } from "@/session/theme";
import { ForwardsPopover } from "./ForwardsPopover";
import { FindBar } from "./FindBar";
import { ConnectingOverlay, DeviceErrorCard, DisconnectedBanner, ErrorCard, LocalErrorCard } from "./Overlays";
import { exportTerminalText } from "./exportText";
import { clearStats, startStats, stopStats, useSessionStats } from "./stats";
import { StatsPopover } from "./StatsPopover";
import { StatusBar } from "./StatusBar";
import { SuggestionGhost, SuggestionList } from "./Suggestions";
import s from "./TerminalView.module.css";

/** Inactive tabs stay mounted so their sessions keep running. */
export const TerminalView = memo(function TerminalView({ tab, active }: { tab: SessionTab; active: boolean }) {
  const session = ensureSession(tab.id);
  if (!session) return null;
  return <TerminalBody tab={tab} active={active} session={session} />;
});

function TerminalBody({ tab, active, session }: { tab: SessionTab; active: boolean; session: LiveSession }) {
  const t = useT();
  const platform = useApp((st) => st.info.platform);
  const unlocked = useApp((st) => st.phase === "unlocked");
  const info = useSessionInfo(tab.id);
  const host = useVaultData((st) => (tab.hostId ? st.hosts.find((h) => h.id === tab.hostId) : undefined));
  const savedHost = useVaultData((st) => (tab.target ? savedHostFor(st.hosts, tab.target) : undefined));
  const jumpName = useVaultData((st) => st.hosts.find((h) => h.id === host?.jump_host_id)?.name ?? null);
  const telnet = tab.telnet ?? null;
  const telnetHost = useVaultData((st) =>
    telnet?.hostId ? st.telnetHosts.find((h) => h.id === telnet.hostId) : undefined,
  );
  const serial = tab.serial ?? null;
  const serialHost = useVaultData((st) => (serial ? st.serialHosts.find((h) => h.id === serial.hostId) : undefined));
  const deviceHost = telnetHost ?? serialHost;
  const chrome = useTerminalChrome();

  const containerRef = useRef<HTMLDivElement>(null);
  const [findOpen, setFindOpen] = useState(false);
  const menu = useMenu();
  const [menuEntries, setMenuEntries] = useState<MenuEntry[]>([]);
  const forwardsMenu = useMenu();
  const forwardRules = useHostForwardRules(tab.hostId);
  const hostConnection = useHostConnection(tab.hostId);
  const statsMenu = useMenu();
  const stats = useSessionStats(tab.sessionId);

  // The xterm instance lives in the session registry; React only gives it a place in the DOM.
  useLayoutEffect(() => {
    const el = containerRef.current;
    if (!el) return;
    session.attach(el);
    return () => session.detach(el);
  }, [session]);

  useTerminalWheelZoom(containerRef, platform);

  useEffect(() => {
    session.setActive(active);
  }, [session, active]);

  const seenFindTick = useRef(info.findTick);
  useEffect(() => {
    if (info.findTick !== seenFindTick.current) {
      seenFindTick.current = info.findTick;
      setFindOpen(true);
    }
  }, [info.findTick]);

  const closeFind = useCallback(() => {
    setFindOpen(false);
    session.focus();
  }, [session]);

  /** Open at the cursor with the keys, or below the status bar's button. */
  const [list, setList] = useState<{ button: HTMLElement | null } | null>(null);
  const [toSave, setToSave] = useState<string | null>(null);
  const seenSuggestTick = useRef(info.suggestTick);
  useEffect(() => {
    if (info.suggestTick !== seenSuggestTick.current) {
      seenSuggestTick.current = info.suggestTick;
      setList({ button: null });
    }
  }, [info.suggestTick]);
  const areaRef = useRef<HTMLDivElement>(null);

  const connected = tab.status === "connected";
  const closeMenu = menu.close;
  const closeForwards = forwardsMenu.close;
  const closeStats = statsMenu.close;
  useEffect(() => {
    // A popover must not outlive its tab being visible / connected, nor a menu its tab being visible: the
    // menu would stay over the next tab and keep the keys for this one. The dialog would come back with the
    // tab, but with the keys going to the terminal.
    if (!active) {
      closeMenu();
      setToSave(null);
    }
    if (!active || !connected) {
      closeForwards();
      closeStats();
      setList(null);
    }
  }, [active, connected, closeMenu, closeForwards, closeStats]);

  // A saved host remembers the switch on this device; a quick connection keeps it for the tab.
  const statsOn = host ? host.show_stats : info.statsOn;
  const setStatsOn = (on: boolean) => {
    if (!host) {
      patchInfo(tab.id, { statsOn: on });
      return;
    }
    api
      .host_set_show_stats(host.id, on)
      .then(() => useVaultData.getState().reloadHosts())
      .catch((e: unknown) => toast(errorMessage(t, e), "error"));
  };
  // Sampled while the tab is in front and the vault is unlocked, also with the window minimized or hidden, so the
  // readout is current when it comes back.
  const sampling = statsOn && connected && active && unlocked;
  const sessionId = tab.sessionId;
  useEffect(() => {
    if (!sampling || !sessionId) return;
    startStats(sessionId);
    return () => stopStats(sessionId);
  }, [sampling, sessionId]);
  useEffect(() => {
    return () => {
      if (sessionId) clearStats(sessionId);
    };
  }, [sessionId]);
  const local = tab.local ?? null;
  const telnetTarget = telnetHost ?? (telnet && telnet.hostId === null ? telnet : null);
  const target = local
    ? `${t("terminal.local.thisComputer")} · ${shellName(local, t)}`
    : telnet
      ? telnetTarget && `telnet ${formatTelnetTarget(telnetTarget)}`
      : serial
        ? serialHost
          ? formatSerialTarget(serialHost)
          : null
        : host
          ? formatTarget(host)
          : tab.target
            ? formatTarget(tab.target)
            : null;
  const quickTarget = tab.target;
  const sshHostId = tab.hostId ?? (tab.target && quickHostId(tab.target));

  const buildMenu = (context: boolean): MenuEntry[] => {
    const hasSelection = session.term.hasSelection();
    const copy: MenuEntry = {
      label: t("terminal.menu.copy"),
      icon: "copy",
      disabled: !hasSelection,
      onSelect: () => void session.copySelection(true).then(() => session.focus()),
    };
    const paste: MenuEntry = {
      label: t("terminal.menu.paste"),
      icon: "clipboard-text",
      disabled: !connected,
      onSelect: () => void session.pasteFromClipboard(),
    };
    const selectAll: MenuEntry = {
      label: t("terminal.menu.selectAll"),
      icon: "selection-all",
      onSelect: () => {
        session.term.selectAll();
        session.focus();
      },
    };
    const clear: MenuEntry = {
      label: t("terminal.menu.clear"),
      icon: "eraser",
      onSelect: () => {
        session.term.clear();
        session.focus();
      },
    };
    const find: MenuEntry = {
      label: t("terminal.menu.find"),
      icon: "magnifying-glass",
      onSelect: () => setFindOpen(true),
    };
    const exportText: MenuEntry = {
      label: t("terminal.menu.exportText"),
      icon: "export",
      onSelect: () => {
        session.focus();
        void exportTerminalText(session.term, tab.title);
      },
    };
    const selection = hasSelection ? session.term.getSelection() : "";
    const askAi: MenuEntry = {
      label: t("terminal.menu.askAi"),
      icon: "sparkle",
      disabled: !selection.trim(),
      onSelect: () => askAiAbout(tab.id, selection),
    };
    if (context) {
      return [copy, paste, selectAll, { kind: "separator" }, askAi, { kind: "separator" }, clear, find, exportText];
    }
    const reconnect = (label: string): MenuEntry => ({
      label,
      icon: "arrow-clockwise",
      disabled: tab.status === "connecting",
      onSelect: () => void reconnectSession(tab.id),
    });
    const disconnect: MenuEntry = {
      label: t("terminal.menu.disconnect"),
      icon: "plugs",
      disabled: !connected,
      onSelect: () => void session.disconnect(),
    };
    if (telnet || serial) {
      return [
        reconnect(t("terminal.menu.reconnect")),
        disconnect,
        ...(serial
          ? [
              {
                label: t("terminal.menu.sendBreak"),
                icon: "lightning",
                disabled: !connected,
                onSelect: () => {
                  session.focus();
                  void session.sendBreak();
                },
              },
            ]
          : []),
        { kind: "separator" },
        copy,
        paste,
        clear,
        selectAll,
        { kind: "separator" },
        find,
        exportText,
        askAi,
        { kind: "separator" },
        {
          label: t("terminal.menu.editHost"),
          icon: "pencil-simple",
          disabled: !deviceHost,
          onSelect: () => editSessionHost(deviceHost?.id ?? null),
        },
      ];
    }
    if (local) {
      return [
        reconnect(t("terminal.local.restart")),
        { kind: "separator" },
        copy,
        paste,
        clear,
        selectAll,
        { kind: "separator" },
        find,
        exportText,
        askAi,
      ];
    }
    return [
      reconnect(t("terminal.menu.reconnect")),
      disconnect,
      { kind: "separator" },
      copy,
      paste,
      clear,
      selectAll,
      { kind: "separator" },
      find,
      exportText,
      // Also here: with right click set to copy/paste there is no context menu.
      askAi,
      { kind: "separator" },
      quickTarget && !savedHost
        ? { label: t("terminal.menu.saveAsHost"), icon: "floppy-disk", onSelect: () => saveTargetAsHost(quickTarget) }
        : {
            label: t("terminal.menu.editHost"),
            icon: "pencil-simple",
            disabled: !host && !savedHost,
            onSelect: () => editSessionHost(host?.id ?? savedHost?.id ?? null),
          },
    ];
  };

  const onContextMenu = (e: MouseEvent) => {
    e.preventDefault();
    if (session.remoteTracksMouse && !e.shiftKey) return;
    if (useTermSettings.getState().settings.right_click === "copy_paste") {
      if (session.term.hasSelection()) void session.copySelection(true);
      else void session.pasteFromClipboard();
      return;
    }
    setMenuEntries(buildMenu(true));
    menu.openAt({ x: e.clientX, y: e.clientY });
  };

  return (
    <div className={cx(s.root, !active && s.hidden)} inert={!active}>
      <StatusBar
        local={!!local}
        ssh={isSshTab(tab)}
        status={tab.status}
        target={target}
        via={jumpName}
        latencyMs={info.latencyMs}
        findOpen={findOpen}
        listOpen={list !== null}
        sftpOpen={info.sftpOpen}
        forwards={!!forwardRules?.length}
        forwardCount={hostConnection?.forwards.length ?? 0}
        forwardsOpen={!!forwardsMenu.anchor}
        moreOpen={!!menu.anchor?.trigger}
        statsOn={statsOn}
        stats={stats}
        statsOpen={!!statsMenu.anchor}
        findHint={shortcutLabel(platform, "Ctrl+Shift+F", "⌘F")}
        listHint={shortcutLabel(platform, "Ctrl+Shift+Space", "⌘⇧Space")}
        onFind={() => (findOpen ? closeFind() : setFindOpen(true))}
        onList={(button) => {
          setList(list ? null : { button });
          if (list) session.focus();
        }}
        onShowStats={() => {
          setStatsOn(true);
          session.focus();
        }}
        onStats={(button) => (statsMenu.anchor ? statsMenu.close() : statsMenu.openBelow(button, true))}
        onForwards={(button) => (forwardsMenu.anchor ? forwardsMenu.close() : forwardsMenu.openBelow(button, true))}
        onToggleSftp={() => {
          patchInfo(tab.id, { sftpOpen: !info.sftpOpen });
          session.focus();
        }}
        onMore={(button) => {
          setMenuEntries(buildMenu(false));
          menu.openBelow(button, true);
        }}
      />
      <div className={s.main}>
        <div ref={areaRef} className={s.termArea} style={{ background: chrome.background }}>
          <div ref={containerRef} className={s.term} onContextMenu={onContextMenu} />
          <SuggestionGhost session={session} area={areaRef} />
          {list && active && connected && (
            <SuggestionList session={session} button={list.button} onSave={setToSave} onClose={() => setList(null)} />
          )}
          {findOpen && <FindBar session={session} onClose={closeFind} />}
          {tab.status === "connecting" && (
            <ConnectingOverlay name={host?.name ?? deviceHost?.name ?? tab.title} local={!!local} />
          )}
          {tab.status === "failed" && local && (
            <LocalErrorCard name={tab.title} error={info.error} onRetry={() => void reconnectSession(tab.id)} />
          )}
          {tab.status === "failed" && (telnet || serial) && (
            <DeviceErrorCard
              name={deviceHost?.name ?? tab.title}
              telnetTarget={telnetTarget}
              error={info.error}
              onRetry={() => void reconnectSession(tab.id)}
              onEdit={deviceHost ? () => editSessionHost(deviceHost.id) : null}
              onChoosePort={serialHost ? () => void reconnectOnOtherPort(tab.id) : null}
            />
          )}
          {tab.status === "failed" && isSshTab(tab) && (
            <ErrorCard
              name={host?.name ?? tab.title}
              host={host}
              target={tab.target}
              error={info.error}
              at={info.errorAt}
              attempts={info.attempts}
              onRetry={() => void reconnectSession(tab.id)}
              onEdit={() => editSessionHost(tab.hostId)}
              onAskAi={(diagnostics) => askAiAboutConnection(tab.id, host?.name ?? tab.title, diagnostics)}
            />
          )}
          {tab.status === "disconnected" && (
            <DisconnectedBanner
              reason={info.reason}
              local={local ? tab.title : null}
              onReconnect={() => void reconnectSession(tab.id)}
            />
          )}
        </div>
        {info.sftpOpen && connected && tab.sessionId && sshHostId && (
          <SftpPanel
            key={tab.sessionId}
            tabId={tab.id}
            sessionId={tab.sessionId}
            hostId={sshHostId}
            hostName={host?.name ?? tab.title}
            active={active}
          />
        )}
      </div>
      {forwardsMenu.anchor && tab.hostId && connected && (
        <ForwardsPopover
          anchor={forwardsMenu.anchor}
          hostId={tab.hostId}
          onClose={(restoreFocus) => {
            forwardsMenu.close();
            if (restoreFocus) session.focus();
          }}
          onManage={() => openForwards(tab.hostId)}
        />
      )}
      {statsMenu.anchor && statsOn && connected && (
        <StatsPopover
          anchor={statsMenu.anchor}
          stats={stats}
          onRetry={() => sessionId && startStats(sessionId)}
          onHide={() => setStatsOn(false)}
          onClose={(restoreFocus) => {
            statsMenu.close();
            if (restoreFocus) session.focus();
          }}
        />
      )}
      <ContextMenu menu={menu} entries={menuEntries} />
      {toSave !== null && active && (
        <SnippetDialog
          snippet={null}
          command={toSave}
          onClose={() => {
            setToSave(null);
            session.focus();
          }}
          onSaved={(saved) => {
            setToSave(null);
            toast(t("snippets.saved", { name: saved.name }), "success");
            session.focus();
          }}
        />
      )}
    </div>
  );
}
