import {
  Fragment,
  useCallback,
  useDeferredValue,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type MouseEvent,
} from "react";
import {
  Button,
  EmptyState,
  LinkButton,
  Menu,
  PageHeader,
  confirm,
  layoutStyles,
  toast,
  useMenu,
  type MenuAnchor,
} from "@hatoba/ui";
import { listHosts, useAllHosts, useVaultData } from "@/app/data";
import { errorMessage } from "@/app/errors";
import { useApp } from "@/app/store";
import { tabHostId, useTabs, type TabStatus } from "@/app/tabs";
import { HostDetail } from "@/features/dashboard/HostDetail";
import { DASHBOARD_COLUMNS, leftOutBy, shownOnDashboard, sortForDashboard } from "@/features/dashboard/logic";
import { useDashboardWatch, useReadoutMap } from "@/features/dashboard/readings";
import {
  HostCard,
  StatsHead,
  StatsRow,
  fitStatsColumns,
  staleReadAt,
  useWidth,
  type Alerts,
  type ListState,
  type View,
} from "@/features/dashboard/views";
import { durationLabel } from "@/features/settings/durations";
import { usePrefs } from "@/features/settings/shared";
import { formatRelative, useT } from "@/i18n";
import { api } from "@/ipc/api";
import { isSshHost, type AnyHostView, type GroupView, type ImportSource } from "@/ipc/types";
import { cx } from "@/lib/cx";
import { writeClipboard } from "@/lib/clipboard";
import { focusListOnPress } from "@/lib/listPointer";
import { isMac } from "@/lib/platform";
import { ALONE, nextSelection, type PickKeys } from "@/lib/selection";
import { connectTarget, connectTelnetTarget } from "@/session/connect";
import {
  formatTarget,
  parseQuickConnect,
  parseTelnet,
  sameTarget,
  savedHostFor,
  savedTelnetHostFor,
  type TypedTarget,
} from "@/session/quickConnect";
import { useRecentTargets } from "@/session/recent";
import { GroupDialog, deleteGroup } from "./GroupDialog";
import {
  GroupBar,
  HostsSearchBox,
  HostsTitle,
  HostsToolbar,
  ImportHostsButton,
  NewHostSplitButton,
} from "./HostsChrome";
import { HostRow, QuickRowsList, TELNET_ROW, TYPED_ROW, type QuickRowItem } from "./HostsRows";
import { ImportDialog } from "./ImportDialog";
import { hostApi } from "./hostApi";
import { useHostPointer } from "./hostPointer";
import {
  buildColumnsMenuEntries,
  buildGroupMenuEntries,
  buildHostMenuEntries,
  buildMultiHostMenuEntries,
  buildSortMenuEntries,
  buildTagsMenuEntries,
} from "./menus";
import { applyFilter, moveHosts, orderHosts } from "./order";
import { buildHostIndex, searchHosts, targetForms } from "./search";
import { isListSort, useHostsUi, type HostSort, type ListSort } from "./ui";
import { useHostProbe } from "./useHostProbe";
import { useHostsKeyboard } from "./useHostsKeyboard";
import s from "./HostsPage.module.css";

let handledSearchTick = 0;

/** With resource usage a card shows readings instead, so a tab or probe change leaves it alone. */
const NO_LIST: ListState = { dot: "var(--fg3)", last: "", failed: false };

export function HostsPage({ group: requested }: { group: string | null }) {
  const t = useT();
  const platform = useApp((st) => st.info.platform);
  const hostProbe = useApp((st) => st.prefs.host_probe);
  const searchTick = useApp((st) => st.searchFocusTick);
  const navigate = useApp((st) => st.navigate);
  const [prefs, savePrefs] = usePrefs();
  const hosts = useVaultData((st) => st.hosts);
  const telnetHosts = useVaultData((st) => st.telnetHosts);
  const allHosts = useAllHosts();
  const groups = useVaultData((st) => st.groups);
  const tagList = useVaultData((st) => st.tags);
  const tabs = useTabs((st) => st.tabs);
  const recents = useRecentTargets((st) => st.targets);
  const { selection, favorites, tags: pickedTags, select, setFavorites, setTags, clearFilters } = useHostsUi();
  const view = prefs.hosts_view;
  const sort = prefs.hosts_sort;
  const setSort = (hosts_sort: HostSort) => savePrefs({ hosts_sort });
  const stats = prefs.hosts_stats;
  const readouts = useReadoutMap();

  const [query, setQuery] = useState("");
  const deferredQuery = useDeferredValue(query);
  const [importing, setImporting] = useState<ImportSource | null>(null);
  const [ctxIds, setCtxIds] = useState<string[]>([]);
  const [ctxGroup, setCtxGroup] = useState<GroupView | null>(null);
  const [editingGroup, setEditingGroup] = useState<GroupView | "new" | null>(null);
  const [detail, setDetail] = useState<string | null>(null);
  const [now, setNow] = useState(() => Date.now());
  const [searchFocused, setSearchFocused] = useState(false);
  const [suggestDismissed, setSuggestDismissed] = useState(false);
  const [suggestAt, setSuggestAt] = useState(-1);
  /** The query at which the user last picked a row; until then the typed target stays selected. */
  const [pickedFor, setPickedFor] = useState<string | null>(null);
  /** A custom order just made, shown until the hosts it was made from reload with their new places. */
  const [arranged, setArranged] = useState<{ hosts: AnyHostView[]; order: string[] } | null>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const cardsRef = useRef<HTMLDivElement>(null);
  const rowMenu = useMenu();
  const openRowMenu = rowMenu.openAt;
  const groupMenu = useMenu();
  const sortMenu = useMenu();
  const sortButton = useRef<HTMLButtonElement>(null);
  const tagsMenu = useMenu();
  const tagsButton = useRef<HTMLButtonElement>(null);
  const columnsMenu = useMenu();

  const groupMap = useMemo(() => new Map(groups.map((g) => [g.id, g])), [groups]);
  const scope = requested ? groupMap.get(requested) : undefined;
  // A group that sync or another window deleted leaves every host.
  const group = scope ? requested : null;
  const title = scope?.name ?? t("hosts.title");
  const activeTags = useMemo(
    () => pickedTags.filter((tag) => tagList.some((x) => x.name === tag)),
    [pickedTags, tagList],
  );
  const filtering = favorites || activeTags.length > 0;

  // Filter + sort only when inputs change; typing in the search box touches neither.
  const filtered = useMemo(
    () => applyFilter(allHosts, { group, favorites, tags: activeTags }),
    [allHosts, group, favorites, activeTags],
  );
  const listSort: ListSort = isListSort(sort) ? sort : "recent";
  const pending = arranged?.hosts === allHosts ? arranged.order : null;
  const base = useMemo(
    () => orderHosts(filtered, listSort, t.locale, pending),
    [filtered, listSort, t.locale, pending],
  );
  const probe = useHostProbe(base, hostProbe, stats);
  const index = useMemo(() => buildHostIndex(base), [base]);
  // `user@host` and `ssh …` input is also a target to connect to, and so is `telnet host [port]`. The
  // list is then filtered by its destination, without the syntax around it.
  const telnetTyped = useMemo(() => parseTelnet(deferredQuery), [deferredQuery]);
  const parsed = useMemo(() => (telnetTyped ? null : parseQuickConnect(deferredQuery)), [telnetTyped, deferredQuery]);
  const searchText = telnetTyped ? telnetTyped.search : parsed ? parsed.search : deferredQuery;
  const searching = deferredQuery.trim() !== "";
  const found = useMemo(() => searchHosts(index, searchText), [index, searchText]);
  // A resource order sorts again with each reading; a search keeps its ranking.
  const statsSort = stats && !isListSort(sort) && !searching ? sort : null;
  const ordered = useMemo(
    () => (statsSort ? sortForDashboard(found, statsSort, readouts, t.locale) : found),
    [found, statsSort, readouts, t.locale],
  );
  // A typed target that is a saved host connects as that host, with its key and jump host.
  const exact = useMemo<AnyHostView | undefined>(
    () =>
      telnetTyped?.ok
        ? savedTelnetHostFor(telnetHosts, telnetTyped.target)
        : parsed?.ok
          ? savedHostFor(hosts, parsed.target)
          : undefined,
    [telnetTyped, telnetHosts, parsed, hosts],
  );
  const visible = useMemo(() => (exact && !ordered.includes(exact) ? [exact, ...ordered] : ordered), [exact, ordered]);
  const unsavedRecents = useMemo(() => recents.filter((r) => !savedHostFor(hosts, r)), [recents, hosts]);
  const quickRows = useMemo(() => {
    const rows: QuickRowItem[] = [];
    if (telnetTyped?.ok && !exact) rows.push({ id: TELNET_ROW, telnet: telnetTyped.target, recent: null });
    if (parsed?.ok && !exact)
      rows.push({
        id: TYPED_ROW,
        target: parsed.target,
        recent: unsavedRecents.find((r) => sameTarget(r, parsed.target)) ?? null,
      });
    const q = searchText.trim().toLowerCase();
    if (q)
      for (const r of unsavedRecents)
        if (!(parsed?.ok && sameTarget(r, parsed.target)) && targetForms(r).some((form) => form.includes(q)))
          rows.push({ id: `quick:recent:${formatTarget(r)}`, target: r, recent: r });
    return rows;
  }, [telnetTyped, parsed, exact, unsavedRecents, searchText]);
  const typedInput = telnetTyped ?? parsed;
  const problem = typedInput && !typedInput.ok ? typedInput.problem : null;
  const notice = parsed?.ok ? parsed.notice : undefined;

  const hostById = useMemo(() => new Map(allHosts.map((h) => [h.id, h])), [allHosts]);
  // Each group button's count, worked out once per reload rather than on every batch of readings.
  const groupCounts = useMemo(() => {
    const counts = new Map<string, number>();
    for (const h of allHosts) if (h.group_id) counts.set(h.group_id, (counts.get(h.group_id) ?? 0) + 1);
    return counts;
  }, [allHosts]);

  const tabStatus = useMemo(() => {
    const m = new Map<string, TabStatus>();
    for (const tab of tabs) {
      const id = tabHostId(tab);
      if (id) m.set(id, tab.status);
    }
    return m;
  }, [tabs]);

  // The listed hosts are read while resource usage shows; the search does not change which.
  const interval = prefs.dashboard_interval_secs;
  const watched = useMemo(
    () => filtered.filter((h) => isSshHost(h) && shownOnDashboard(h, groupMap)).map((h) => h.id),
    [filtered, groupMap],
  );
  useDashboardWatch(watched, interval, stats);
  const { dashboard_cpu_alert: cpuAlert, dashboard_mem_alert: memAlert, dashboard_disk_alert: diskAlert } = prefs;
  const alerts: Alerts = useMemo(
    () => ({ cpu: cpuAlert, mem: memAlert, disk: diskAlert }),
    [cpuAlert, memAlert, diskAlert],
  );
  const hiddenColumns = prefs.dashboard_hidden_columns;
  const [measureTable, tableWidth] = useWidth();
  const columns = useMemo(
    () =>
      fitStatsColumns(
        DASHBOARD_COLUMNS.filter((c) => !hiddenColumns.includes(c)),
        tableWidth,
      ),
    [hiddenColumns, tableWidth],
  );

  const hostIds = useMemo(() => visible.map((h) => h.id), [visible]);
  const rowIds = useMemo(() => [...quickRows.map((r) => r.id), ...hostIds], [quickRows, hostIds]);
  // The typed target, or the saved host it is, is selected until the user picks rows; otherwise a search selects
  // its best saved host, even with recent targets listed above it. Picked rows the list does not show are not
  // selected, so nothing acts on a host out of sight.
  const typedRow = quickRows[0]?.id === TYPED_ROW || quickRows[0]?.id === TELNET_ROW ? quickRows[0].id : null;
  const preferred = exact?.id ?? typedRow;
  const selected = useMemo(() => {
    const listed = new Set(rowIds);
    const shown = selection.filter((id) => listed.has(id));
    if (pickedFor === deferredQuery || (shown.length > 0 && !preferred && !problem)) return shown;
    // An ssh command quick connect cannot run selects nothing, so Enter does not connect a saved
    // host with other settings than the ones typed.
    if (problem || !searching) return [];
    const best = preferred ?? visible[0]?.id ?? quickRows[0]?.id;
    return best ? [best] : [];
  }, [rowIds, selection, preferred, problem, pickedFor, deferredQuery, searching, visible, quickRows]);
  const selectedSet = useMemo(() => new Set(selected), [selected]);
  const focusId = selected.length > 0 ? selected[selected.length - 1] : null;
  const several = selected.length > 1;

  // The row callbacks read these through a ref, so they stay stable and memoized rows skip re-rendering.
  const latest = useRef({ deferredQuery, quickRows, hostIds, selected });
  useLayoutEffect(() => {
    latest.current = { deferredQuery, quickRows, hostIds, selected };
  });
  const anchor = useRef<string | null>(null);

  const pickRows = useCallback(
    (ids: string[]) => {
      setPickedFor(latest.current.deferredQuery);
      select(ids);
    },
    [select],
  );

  const pickWith = useCallback(
    (id: string, keys: PickKeys) => {
      const { hostIds, selected } = latest.current;
      const from = anchor.current ?? selected[selected.length - 1] ?? id;
      anchor.current = keys.range ? from : id;
      pickRows(nextSelection(hostIds, selected, from, id, keys));
    },
    [pickRows],
  );

  const pick = useCallback((id: string) => pickWith(id, ALONE), [pickWith]);

  const clickHost = useCallback(
    (e: MouseEvent, id: string) => pickWith(id, { range: e.shiftKey, add: isMac(platform) ? e.metaKey : e.ctrlKey }),
    [pickWith, platform],
  );

  const selectNone = () => {
    anchor.current = null;
    pickRows([]);
  };

  const suggestions = query.trim() ? [] : unsavedRecents;
  const suggestOpen = searchFocused && !suggestDismissed && suggestions.length > 0;
  const suggestActive = Math.min(suggestAt, suggestions.length - 1);
  const removeRecent = useRecentTargets((st) => st.remove);

  const onQueryChange = (value: string) => {
    setQuery(value);
    setSuggestDismissed(false);
    setSuggestAt(-1);
  };

  const onSearchFocus = () => {
    setSearchFocused(true);
    setSuggestDismissed(false);
    setSuggestAt(-1);
    void useRecentTargets.getState().load();
  };

  const connectQuick = (target: TypedTarget) => {
    setSuggestDismissed(true);
    void connectTarget(target);
  };

  // Relative times ("2 min ago") refresh once a minute; with readings, old ones show as old within seconds.
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), stats ? 5000 : 60_000);
    return () => window.clearInterval(timer);
  }, [stats]);

  useEffect(() => {
    if (searchTick === handledSearchTick) return;
    handledSearchTick = searchTick;
    const text = useApp.getState().searchFocusText;
    if (text !== null) setQuery(text);
    searchRef.current?.focus();
    searchRef.current?.select();
  }, [searchTick]);

  useEffect(() => {
    if (searchTick === handledSearchTick) listRef.current?.focus({ preventScroll: true });
    // Only on mount: don't steal focus when the group changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const newHost = useCallback(
    () => navigate({ kind: "host-edit", hostId: null, groupId: group, back: group }),
    [navigate, group],
  );
  const editHost = useCallback((host: AnyHostView) => navigate(hostApi(host).editRoute(group)), [navigate, group]);

  const connect = useCallback(
    (id: string) => {
      const quick = latest.current.quickRows.find((r) => r.id === id);
      if (quick) {
        if (quick.telnet) connectTelnetTarget(quick.telnet.address, quick.telnet.port);
        else void connectTarget(quick.target);
        return;
      }
      anchor.current = id;
      select([id]);
      const target = listHosts().find((h) => h.id === id);
      if (target) void hostApi(target).connect();
      else toast(t("terminal.hostMissing"), "error");
    },
    [select, t],
  );

  /**
   * A tab on each host, one host after another, so the passwords asked before connecting come one at a time; the
   * host key and sign-in questions asked while connecting wait in line on their own.
   */
  const connectAll = async (list: AnyHostView[]) => {
    for (const host of list) await hostApi(host).connect();
  };

  /** The menu of the whole selection when the host is one of several selected, otherwise of the host alone. */
  const openHostMenu = useCallback(
    (hostId: string, at: MenuAnchor) => {
      const { hostIds, selected } = latest.current;
      if (selected.length > 1 && selected.includes(hostId)) {
        const picked = new Set(selected);
        setCtxIds(hostIds.filter((id) => picked.has(id)));
      } else {
        pick(hostId);
        setCtxIds([hostId]);
      }
      openRowMenu(at);
    },
    [pick, openRowMenu],
  );
  const onContext = useCallback(
    (e: MouseEvent, host: AnyHostView) => {
      e.preventDefault();
      openHostMenu(host.id, { x: e.clientX, y: e.clientY });
    },
    [openHostMenu],
  );

  // Rows and cards get the text that depends on the clock rather than the clock itself, so a tick renders
  // again only the hosts whose text changed.
  const agoOf = (h: AnyHostView) => (h.last_connected_at ? formatRelative(t.locale, h.last_connected_at, now) : null);
  const readAtOf = (h: AnyHostView, leftOut: "host" | "group" | null) =>
    leftOut || !isSshHost(h) ? null : staleReadAt(t, readouts[h.id], now, interval);
  const cardList = (h: AnyHostView): ListState => {
    const status = tabStatus.get(h.id);
    const failed = status === "failed";
    return {
      dot:
        status === "connected" ? "var(--green)" : failed ? "var(--red)" : probe[h.id] ? "var(--green)" : "var(--fg3)",
      last: failed ? t("hosts.failed") : (agoOf(h) ?? t("hosts.neverConnected")),
      failed,
    };
  };

  const tagRow = useMemo(() => visible.some((h) => h.tags.length > 0), [visible]);
  const itemView: View = useMemo(
    () => ({
      t,
      alerts,
      groups: groupMap,
      stats,
      tagRow,
      connectLabel: t("hosts.connect"),
      onSelect: clickHost,
      onConnect: connect,
      onContext,
    }),
    [t, alerts, groupMap, stats, tagRow, clickHost, connect, onContext],
  );

  const openGroupMenu = (e: MouseEvent, g: GroupView) => {
    e.preventDefault();
    setCtxGroup(g);
    groupMenu.openAt({ x: e.clientX, y: e.clientY });
  };

  const fail = (e: unknown) => toast(errorMessage(t, e), "error");

  /**
   * Every host has its place in the custom order, the ones this page does not list too: from any other
   * order, the custom order starts from the one the page shows.
   */
  const moveTo = (moving: string[], before: string | null) => {
    const all = orderHosts(allHosts, listSort, t.locale, pending);
    const shown = statsSort ? sortForDashboard(all, statsSort, readouts, t.locale) : all;
    const ids = shown.map((h) => h.id);
    const order = moveHosts(ids, hostIds, moving, before);
    if (order.every((id, i) => id === ids[i])) return;
    const prevSort = sort;
    setArranged({ hosts: allHosts, order });
    if (sort !== "custom") setSort("custom");
    api
      .hosts_arrange(order)
      .catch((e: unknown) => {
        // Only an order that wasn't saved takes the sort back; a failed reload leaves it saved.
        if (prevSort !== "custom" && useApp.getState().prefs.hosts_sort === "custom") setSort(prevSort);
        throw e;
      })
      .then(() => useVaultData.getState().reload())
      .catch((e: unknown) => {
        setArranged(null);
        fail(e);
      });
  };

  // The pointer reads the page at each press and move.
  const live = useRef({ view, searching, moveTo });
  useLayoutEffect(() => {
    live.current = { view, searching, moveTo };
  });
  const pointer = useHostPointer({
    list: () => listRef.current,
    layout: () => (live.current.view === "cards" ? "grid" : "rows"),
    ids: () => latest.current.hostIds,
    selected: () => latest.current.selected,
    canMove: () => !live.current.searching,
    anchor: () => anchor.current,
    mac: () => isMac(platform),
    select: (ids, from) => {
      anchor.current = from;
      pickRows(ids);
    },
    pick,
    drop: (moving, before) => live.current.moveTo(moving, before),
    classes: { line: s.dropLine },
  });

  // One call for the whole selection. Its change event reloads the list, also after a failure
  // partway, which keeps the hosts written before it.
  const markFavorite = async (list: AnyHostView[], favorite: boolean) => {
    const ids = list.filter((h) => h.favorite !== favorite).map((h) => h.id);
    if (ids.length > 0) await api.hosts_set_favorite(ids, favorite).catch(fail);
  };

  const duplicate = async (host: AnyHostView) => {
    try {
      const copy = await hostApi(host).duplicate();
      await useVaultData.getState().reload();
      anchor.current = copy.id;
      select([copy.id]);
      toast(t("hosts.duplicated", { name: copy.name }), "success");
    } catch (e) {
      fail(e);
    }
  };

  const remove = async (list: AnyHostView[]) => {
    if (list.length === 0) return;
    const one = list.length === 1 ? list[0] : null;
    const ok = await confirm({
      title: one ? t("hosts.deleteTitle", { name: one.name }) : t("hosts.deleteManyTitle", { n: list.length }),
      body: t("hosts.deleteBody"),
      confirmLabel: t("btn.delete"),
      danger: true,
    });
    if (!ok) return;
    try {
      await api.hosts_delete(list.map((h) => h.id));
      toast(one ? t("hosts.deleted", { name: one.name }) : t("hosts.deletedMany", { n: list.length }));
    } catch (e) {
      fail(e);
    }
  };

  const copyAddress = async (host: AnyHostView) => {
    const address = hostApi(host).addressText?.();
    if (!address) return;
    try {
      await writeClipboard(address);
      toast(t("hosts.copied"), "success");
    } catch {
      toast(t("clipboard.unavailable"), "error");
    }
  };

  // The backend copies the saved password and clears the clipboard after this device's delay.
  const copyPassword = async (host: AnyHostView) => {
    try {
      await hostApi(host).copyPassword?.();
      const secs = useApp.getState().prefs.clipboard_clear_secs;
      toast(
        secs ? t("hosts.passwordCopied", { time: durationLabel(t, secs) }) : t("hosts.passwordCopiedKept"),
        "success",
      );
    } catch (e) {
      fail(e);
    }
  };

  const ctxHosts = ctxIds.flatMap((id) => hostById.get(id) ?? []);

  const onKeyDown = useHostsKeyboard({
    searchRef,
    listRef,
    cardsRef,
    anchorRef: anchor,
    platform,
    view,
    stats,
    searching,
    query,
    hosts,
    telnetHosts,
    visible,
    hostIds,
    rowIds,
    quickRows,
    selected,
    selectedSet,
    focusId,
    several,
    suggestions,
    suggestOpen,
    suggestActive,
    setSuggestAt,
    setSuggestDismissed,
    connectQuick,
    pickRows,
    pickWith,
    selectNone,
    moveTo,
    setDetail,
    remove: (list) => void remove(list),
    connect,
    connectAll: (list) => void connectAll(list),
    openMenu: openHostMenu,
  });

  const newControls = <NewHostSplitButton onNewHost={newHost} onNewGroup={() => setEditingGroup("new")} />;
  const importControls = <ImportHostsButton onImport={setImporting} />;
  // The key keeps an open dialog as it is when the first hosts replace the empty page.
  const dialogs = (
    <Fragment key="dialogs">
      {importing && <ImportDialog source={importing} onClose={() => setImporting(null)} />}
      {editingGroup && (
        <GroupDialog
          group={editingGroup === "new" ? null : editingGroup}
          count={groups.length}
          onClose={() => setEditingGroup(null)}
        />
      )}
      {groupMenu.anchor && ctxGroup && (
        <Menu
          anchor={groupMenu.anchor}
          onClose={groupMenu.close}
          entries={buildGroupMenuEntries(ctxGroup, {
            t,
            stats,
            onRename: (g) => setEditingGroup(g),
            onDelete: (g) =>
              void deleteGroup(t, g).then((deleted) => {
                if (deleted && group === g.id) navigate({ kind: "hosts", group: null });
              }),
          })}
        />
      )}
    </Fragment>
  );

  const searchField = (
    <HostsSearchBox
      inputRef={searchRef}
      query={query}
      platform={platform}
      suggestions={suggestions}
      suggestOpen={suggestOpen}
      suggestActive={suggestActive}
      onChange={onQueryChange}
      onFocus={onSearchFocus}
      onBlur={() => setSearchFocused(false)}
      onHoverSuggestion={setSuggestAt}
      onConnectSuggestion={connectQuick}
      onRemoveSuggestion={(r) => void removeRecent(r)}
    />
  );

  const titleNode = (
    <HostsTitle
      scope={scope}
      title={title}
      onAllHosts={() => navigate({ kind: "hosts", group: null })}
      onGroupMenu={openGroupMenu}
    />
  );

  const groupBar = group === null && (
    <GroupBar
      groups={groups}
      counts={groupCounts}
      onOpenGroup={(id) => navigate({ kind: "hosts", group: id })}
      onGroupMenu={openGroupMenu}
    />
  );

  // No hosts at all, though groups made meanwhile stay reachable. Quick connect still works from the search field.
  if (allHosts.length === 0 && !query.trim()) {
    return (
      <div className={s.page} onKeyDown={onKeyDown}>
        <PageHeader title={titleNode} search={searchField}>
          {newControls}
        </PageHeader>
        {groupBar}
        <EmptyState
          icon="hard-drives"
          title={t("hosts.empty.title")}
          body={t("hosts.empty.body")}
          actions={
            <>
              <Button variant="primary" icon="plus" onClick={newHost}>
                {t("hosts.newHost")}
              </Button>
              {importControls}
            </>
          }
          foot={
            <>
              <span>{t("hosts.empty.sync")}</span>
              <LinkButton onClick={() => navigate({ kind: "sync" })}>{t("hosts.empty.syncLink")}</LinkButton>
            </>
          }
        />
        {dialogs}
      </div>
    );
  }

  const shownSort = stats ? sort : listSort;
  const hasQuick = quickRows.length > 0 || problem !== null;
  const emptyBody = (() => {
    if (base.length > 0 || allHosts.length === 0 || hasQuick || exact) return null;
    return filtering ? ("filter" as const) : ("group" as const);
  })();

  const quickList = (
    <QuickRowsList
      problem={problem}
      notice={Boolean(notice)}
      quickRows={quickRows}
      selectedSet={selectedSet}
      onSelect={pick}
      onConnect={connect}
      onRemoveRecent={(target) => void removeRecent(target)}
    />
  );

  let body;
  if (emptyBody === "filter") {
    body = (
      <EmptyState
        icon="funnel"
        title={t("hosts.emptyFilter.title")}
        body={t("hosts.emptyFilter.body")}
        actions={<Button onClick={clearFilters}>{t("hosts.emptyFilter.clear")}</Button>}
      />
    );
  } else if (emptyBody === "group") {
    body = (
      <EmptyState
        icon="folder-simple"
        title={t("hosts.emptyGroup.title")}
        body={t("hosts.emptyGroup.body")}
        actions={
          <Button variant="primary" icon="plus" onClick={newHost}>
            {t("hosts.newHost")}
          </Button>
        }
      />
    );
  } else if (visible.length === 0 && searching && !hasQuick) {
    body = (
      <EmptyState
        icon="magnifying-glass"
        title={t("hosts.noResults.title")}
        body={t("hosts.noResults.body", { q: deferredQuery.trim() })}
        actions={<Button onClick={() => setQuery("")}>{t("hosts.noResults.clear")}</Button>}
      />
    );
  } else {
    body = (
      <div
        ref={listRef}
        className={s.scroll}
        tabIndex={0}
        role="listbox"
        aria-label={title}
        aria-multiselectable
        data-several={several || undefined}
        onPointerDown={pointer.down}
        onMouseDown={(e) => {
          // A press picks, moves or boxes hosts rather than selecting their text.
          focusListOnPress(e, listRef.current);
        }}
        onClick={(e) => {
          if (!(e.target as Element).closest('[role="option"], button')) selectNone();
        }}
      >
        {view === "list" &&
          (stats ? (
            <StatsHead
              columns={columns}
              t={t}
              measure={measureTable}
              columnsOpen={!!columnsMenu.anchor}
              onColumns={(anchor) => columnsMenu.openBelow(anchor, true)}
            />
          ) : (
            <div className={cx(layoutStyles.tableHead, s.cols, s.head)}>
              <span className={s.headName}>{t("hosts.col.name")}</span>
              <span>{t("hosts.col.address")}</span>
              <span>{t("hosts.col.tags")}</span>
              <span>{t("hosts.col.last")}</span>
              <span />
            </div>
          ))}
        {view === "list" ? (
          <div className={s.rows}>
            {quickList}
            {visible.map((h) => {
              if (stats) {
                const leftOut = isSshHost(h) ? leftOutBy(h, groupMap) : null;
                return (
                  <StatsRow
                    key={h.id}
                    host={h}
                    selected={selectedSet.has(h.id)}
                    readout={readouts[h.id]}
                    leftOut={leftOut}
                    readAt={readAtOf(h, leftOut)}
                    columns={columns}
                    view={itemView}
                  />
                );
              }
              return (
                <HostRow
                  key={h.id}
                  host={h}
                  selected={selectedSet.has(h.id)}
                  jumpName={isSshHost(h) && h.jump_host_id ? (hostById.get(h.jump_host_id)?.name ?? null) : null}
                  status={tabStatus.get(h.id)}
                  online={probe[h.id]}
                  ago={agoOf(h)}
                  connectLabel={t("hosts.connect")}
                  failedLabel={t("hosts.failed")}
                  viaTitle={
                    isSshHost(h) && h.jump_host_id
                      ? t("hosts.viaTitle", { name: hostById.get(h.jump_host_id)?.name ?? "" })
                      : ""
                  }
                  onSelect={clickHost}
                  onConnect={connect}
                  onContext={onContext}
                />
              );
            })}
          </div>
        ) : (
          <>
            {(hasQuick || notice) && <div className={s.rows}>{quickList}</div>}
            <div ref={cardsRef} className={s.cards}>
              {visible.map((h) => {
                const leftOut = stats && isSshHost(h) ? leftOutBy(h, groupMap) : null;
                return (
                  <HostCard
                    key={h.id}
                    host={h}
                    selected={selectedSet.has(h.id)}
                    readout={stats ? readouts[h.id] : undefined}
                    leftOut={leftOut}
                    readAt={stats ? readAtOf(h, leftOut) : null}
                    {...(stats ? NO_LIST : cardList(h))}
                    view={itemView}
                  />
                );
              })}
            </div>
          </>
        )}
      </div>
    );
  }

  const detailHost = detail ? hosts.find((h) => h.id === detail) : undefined;

  return (
    <div className={s.page} onKeyDown={onKeyDown}>
      <PageHeader title={titleNode} count={t("hosts.count", { n: visible.length })} search={searchField}>
        {importControls}
        {newControls}
      </PageHeader>
      <HostsToolbar
        favorites={favorites}
        onToggleFavorites={() => setFavorites(!favorites)}
        activeTags={activeTags}
        onRemoveTag={(tag) => setTags(activeTags.filter((x) => x !== tag))}
        tagsButtonRef={tagsButton}
        tagsOpen={!!tagsMenu.anchor}
        onOpenTags={() => tagsButton.current && tagsMenu.openBelow(tagsButton.current)}
        sortButtonRef={sortButton}
        sortOpen={!!sortMenu.anchor}
        shownSort={shownSort}
        onOpenSort={() => sortButton.current && sortMenu.openBelow(sortButton.current, true)}
        stats={stats}
        onChangeStats={(hosts_stats) => savePrefs({ hosts_stats })}
        view={view}
        onChangeView={(hosts_view) => savePrefs({ hosts_view })}
      />
      {groupBar}
      {body}

      {sortMenu.anchor && (
        <Menu
          anchor={sortMenu.anchor}
          onClose={sortMenu.close}
          minWidth={150}
          entries={buildSortMenuEntries(t, { stats, sort, shownSort, onSelect: setSort })}
        />
      )}
      {tagsMenu.anchor && (
        <Menu
          anchor={tagsMenu.anchor}
          onClose={tagsMenu.close}
          minWidth={180}
          entries={buildTagsMenuEntries(t, { tagList, activeTags, onChange: setTags })}
        />
      )}
      {columnsMenu.anchor && (
        <Menu
          anchor={columnsMenu.anchor}
          onClose={columnsMenu.close}
          minWidth={150}
          entries={buildColumnsMenuEntries(t, {
            hiddenColumns,
            onChange: (dashboard_hidden_columns) => savePrefs({ dashboard_hidden_columns }),
          })}
        />
      )}
      {rowMenu.anchor && ctxHosts.length > 0 && (
        <Menu
          anchor={rowMenu.anchor}
          onClose={rowMenu.close}
          entries={
            ctxHosts.length === 1
              ? buildHostMenuEntries(ctxHosts[0], {
                  t,
                  stats,
                  readouts,
                  groupMap,
                  onConnect: connect,
                  onEdit: editHost,
                  onDuplicate: (host) => void duplicate(host),
                  onFavorite: (list, fav) => void markFavorite(list, fav),
                  onCopyAddress: (host) => void copyAddress(host),
                  onCopyPassword: (host) => void copyPassword(host),
                  onDetails: setDetail,
                  onRemove: (list) => void remove(list),
                })
              : buildMultiHostMenuEntries(ctxHosts, {
                  t,
                  onConnectAll: (list) => void connectAll(list),
                  onFavorite: (list, fav) => void markFavorite(list, fav),
                  onRemove: (list) => void remove(list),
                })
          }
        />
      )}
      {detailHost && (
        <HostDetail
          host={detailHost}
          readout={readouts[detailHost.id]}
          shown={shownOnDashboard(detailHost, groupMap)}
          groups={groupMap}
          interval={interval}
          alerts={alerts}
          onClose={() => setDetail(null)}
        />
      )}
      {dialogs}
    </div>
  );
}
