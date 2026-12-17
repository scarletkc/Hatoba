import {
  memo,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
  type MouseEvent,
} from "react";
import {
  ContextMenu,
  ErrorText,
  HintText,
  Icon,
  IconButton,
  LinkButton,
  Spinner,
  confirm,
  isImeEvent,
  toast,
  useMenu,
  type MenuEntry,
} from "@hatoba/ui";
import { errorMessage } from "@/app/errors";
import { useApp } from "@/app/store";
import { formatBytes, formatDate, useT } from "@/i18n";
import { api } from "@/ipc/api";
import type { AppError, FileEntry } from "@/ipc/types";
import { writeClipboard } from "@/lib/clipboard";
import { cx } from "@/lib/cx";
import { boxDrag, focusListOnPress, useListPointer, type DragFor } from "@/lib/listPointer";
import { PanelResizer, usePanelWidth } from "@/lib/PanelResizer";
import { isMac } from "@/lib/platform";
import { ALONE, nextSelection, type PickKeys } from "@/lib/selection";
import { editFile } from "@/session/edits";
import { browseDirectory } from "./directory";
import { EditList } from "./EditList";
import { fileIcon } from "./fileIcon";
import { pickDownloadFolder, pickSavePath, pickUploadFiles } from "./native";
import { FileDrag, type FileSite } from "./fileDrag";
import { baseName, joinPath, parentPath } from "./paths";
import { TransferList } from "./TransferList";
import { useFileDrop } from "./useFileDrop";
import s from "./SftpPanel.module.css";

const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });

function sortEntries(list: FileEntry[]): FileEntry[] {
  return [...list].sort((a, b) => Number(b.is_dir) - Number(a.is_dir) || collator.compare(a.name, b.name));
}

function sameEntry(a: FileEntry, b: FileEntry): boolean {
  return (
    a.path === b.path &&
    a.name === b.name &&
    a.is_dir === b.is_dir &&
    a.size === b.size &&
    a.modified === b.modified &&
    a.permissions === b.permissions
  );
}

/** Keeps unchanged `FileEntry` references (and the array itself when identical) so `FileRow` stays memoized. */
function reuseEntries(prev: FileEntry[], next: FileEntry[]): FileEntry[] {
  if (prev.length === 0) return next.length === 0 ? prev : next;
  const old = new Map(prev.map((e) => [e.path, e]));
  let same = prev.length === next.length;
  const merged = next.map((e, i) => {
    const before = old.get(e.path);
    if (before && sameEntry(before, e)) {
      if (prev[i] !== before) same = false;
      return before;
    }
    same = false;
    return e;
  });
  return same ? prev : merged;
}

const PANEL_DEFAULT_WIDTH = 360;
const PANEL_MIN = 240;

const clampWidth = (w: number) => Math.round(Math.max(PANEL_MIN, w));

const pad = (n: number) => String(n).padStart(2, "0");

const DAY = 86_400_000;

/** As `ls -l` decides between a time and a year: modified within the past six months. The server's
    clock can run ahead of this one, so a change up to a day ahead still counts. */
function recent(ms: number): boolean {
  const age = Date.now() - ms;
  return age > -DAY && age < (365.2425 / 2) * DAY;
}

/** For the narrow column: the day of a recent change, the year of an older one. */
function shortDate(ms: number | null): string {
  if (ms == null) return "—";
  const d = new Date(ms);
  return recent(ms) ? `${pad(d.getMonth() + 1)}/${pad(d.getDate())}` : String(d.getFullYear());
}

/** The day and time of a recent change, the full date of an older one. */
function longDate(ms: number | null): string {
  if (ms == null) return "—";
  const d = new Date(ms);
  const day = `${pad(d.getMonth() + 1)}/${pad(d.getDate())}`;
  return recent(ms) ? `${day} ${pad(d.getHours())}:${pad(d.getMinutes())}` : `${d.getFullYear()}/${day}`;
}

function tooltip(e: FileEntry): string {
  const lines = [
    e.name,
    [e.permissions, e.is_dir ? null : `${formatBytes(e.size)} (${e.size.toLocaleString()} B)`]
      .filter(Boolean)
      .join(" · "),
  ];
  if (e.modified != null) {
    const d = new Date(e.modified);
    lines.push(`${formatDate(e.modified)} ${pad(d.getHours())}:${pad(d.getMinutes())}`);
  }
  return lines.join("\n");
}

/**
 * As in Finder's and Explorer's list views, a press on a row's icon or name drags the file, and one beside them draws a
 * box. A press with a modifier key leaves the name to a click, and a message's text stays selectable.
 */
const dragFromRows: DragFor<FileSite> = (e, list, site) => {
  const target = e.target as Element;
  if (target.closest(`.${s.message}`)) return null;
  if (!target.closest(`.${s.name}, .${s.nameCell} > i`)) return boxDrag(e, list, site);
  const row = target.closest<HTMLElement>('[role="option"][data-id]');
  const modified = e.shiftKey || e.altKey || e.ctrlKey || e.metaKey;
  return row && !modified ? new FileDrag(site, row, e) : null;
};

function revealRow(list: Element, index: number) {
  list.querySelector(`[data-index="${index}"]`)?.scrollIntoView({ block: "nearest" });
}

interface Props {
  /** Its edited files outlive a reconnect. */
  tabId: string;
  sessionId: string;
  hostName: string;
  /** Only the visible tab's panel reacts to native file drops, and only while unlocked. */
  active: boolean;
}

export function SftpPanel({ tabId, sessionId, hostName, active }: Props) {
  const t = useT();
  const rootRef = useRef<HTMLDivElement>(null);
  const directory = useRef<ReturnType<typeof browseDirectory> | null>(null);
  const [cwd, setCwd] = useState<string | null>(null);
  const [entries, setEntries] = useState<FileEntry[]>([]);
  const [loading, setLoading] = useState(true);
  const [refreshing, setRefreshing] = useState(false);
  const [retrying, setRetrying] = useState(false);
  const [error, setError] = useState<AppError | null>(null);
  /** Paths in the order they were picked; the last one is the focused row. */
  const [selected, setSelected] = useState<string[]>([]);
  const anchor = useRef<string | null>(null);
  const [renaming, setRenaming] = useState<string | null>(null);
  const [creating, setCreating] = useState(false);
  const editing = renaming !== null || creating;
  const initial = useRef({ active, editing });
  useLayoutEffect(() => {
    initial.current = { active, editing };
  });
  const menu = useMenu();
  const [menuEntries, setMenuEntries] = useState<MenuEntry[]>([]);
  const listRef = useRef<HTMLDivElement>(null);
  /** A press on a row's name draws no box, and its release beside the row must not select none either. */
  const pressedRow = useRef(false);
  /** Set when another folder has been listed: the row to show once it renders, or null for the top. */
  const reveal = useRef<string | null | undefined>(undefined);
  /**
   * Where the selection goes once a listing shows `to`: a renamed row's new path takes the place of `from`,
   * and a new folder (`from` null) becomes the whole selection.
   */
  const follow = useRef<{ from: string | null; to: string } | null>(null);

  useEffect(() => {
    directory.current = browseDirectory(
      sessionId,
      {
        loading: setLoading,
        refreshing: setRefreshing,
        retrying: setRetrying,
        error: setError,
        listed(dir, list, previous) {
          setCwd(dir);
          const sorted = sortEntries(list);
          setEntries((prev) => reuseEntries(prev, sorted));
          if (previous === dir) {
            const listed = new Set(list.map((entry) => entry.path));
            const moved = follow.current;
            if (moved && listed.has(moved.to)) {
              setSelected((paths) =>
                moved.from === null ? [moved.to] : paths.map((p) => (p === moved.from ? moved.to : p)),
              );
              if (moved.from === null || anchor.current === moved.from) anchor.current = moved.to;
            }
            setSelected((paths) =>
              paths.every((path) => listed.has(path)) ? paths : paths.filter((p) => listed.has(p)),
            );
            if (anchor.current !== null && !listed.has(anchor.current)) anchor.current = null;
            setRenaming((path) => (path !== null && listed.has(path) ? path : null));
            return;
          }
          // As in a file manager, a folder opens at its top, and going up selects the folder you came from.
          const cameFrom = previous
            ? list.find((e) => previous === e.path || previous.startsWith(`${e.path}/`))
            : undefined;
          setSelected(cameFrom ? [cameFrom.path] : []);
          anchor.current = cameFrom?.path ?? null;
          setRenaming(null);
          setCreating(false);
          follow.current = null;
          reveal.current = cameFrom?.path ?? null;
        },
      },
      initial.current,
    );
    return () => {
      directory.current?.dispose();
      directory.current = null;
    };
  }, [sessionId]);

  const closeMenu = menu.close;
  useEffect(() => {
    directory.current?.setActive(active);
    // The menu would stay over the next tab and keep the keys for this one.
    if (!active) closeMenu();
  }, [active, closeMenu]);

  useEffect(() => {
    directory.current?.setEditing(editing);
  }, [editing]);

  useLayoutEffect(() => {
    const list = listRef.current;
    const path = reveal.current;
    if (path === undefined || !list) return;
    reveal.current = undefined;
    list.scrollTop = 0;
    const index = entries.findIndex((entry) => entry.path === path);
    if (index >= 0) revealRow(list, index);
  }, [entries]);

  const refresh = () => directory.current?.refresh();
  const unlocked = useApp((st) => st.phase === "unlocked");
  const platform = useApp((st) => st.info.platform);
  const { width, resize } = usePanelWidth("sftp_panel_width", PANEL_DEFAULT_WIDTH, clampWidth);
  const selectedSet = useMemo(() => new Set(selected), [selected]);
  const focus = selected.length > 0 ? selected[selected.length - 1] : null;

  // A renamed row moves to where its new name sorts, and a new folder appears where its name sorts.
  // Either shows there if it has the keyboard selection, as in a file manager.
  useLayoutEffect(() => {
    const list = listRef.current;
    const moved = follow.current;
    if (!moved || !list) return;
    const index = entries.findIndex((entry) => entry.path === moved.to);
    if (index < 0) return;
    follow.current = null;
    if (focus === moved.to) revealRow(list, index);
  }, [entries, focus]);

  const fail = (e: unknown) => toast(errorMessage(t, e), "error");
  const failOnAny = (results: PromiseSettledResult<unknown>[]) => {
    const failed = results.find((r): r is PromiseRejectedResult => r.status === "rejected");
    if (failed) fail(failed.reason);
  };

  const upload = async (paths: string[]) => {
    if (!cwd || paths.length === 0) return;
    failOnAny(await Promise.allSettled(paths.map((p) => api.sftp_upload(sessionId, p, cwd))));
  };

  const download = async (entry: FileEntry) => {
    if (entry.is_dir) return;
    const local = await pickSavePath(entry.name);
    if (!local) return;
    try {
      await api.sftp_download(sessionId, entry.path, local);
    } catch (e) {
      fail(e);
    }
  };

  const downloadInto = async (files: FileEntry[]) => {
    const dir = await pickDownloadFolder();
    if (!dir) return;
    failOnAny(await Promise.allSettled(files.map((f) => api.sftp_download_into(sessionId, f.path, dir))));
  };

  const open = (entry: FileEntry) => (entry.is_dir ? directory.current?.open(entry.path) : void download(entry));

  const validName = (name: string) => {
    const ok = name.trim() !== "" && !name.includes("/");
    if (!ok) toast(t("sftp.invalidName"), "error");
    return ok;
  };

  /** `select` when it was named with Enter: the keys then go on from the new folder. */
  const createFolder = async (name: string, select: boolean) => {
    setCreating(false);
    if (!cwd || !validName(name)) return;
    const path = joinPath(cwd, name.trim());
    try {
      await api.sftp_mkdir(sessionId, path);
      if (select) follow.current = { from: null, to: path };
    } catch (e) {
      fail(e);
    }
    directory.current?.changed(cwd);
  };

  const rename = async (entry: FileEntry, name: string) => {
    setRenaming(null);
    if (name === entry.name || !validName(name)) return;
    const path = joinPath(parentPath(entry.path), name.trim());
    try {
      await api.sftp_rename(sessionId, entry.path, path);
      follow.current = { from: entry.path, to: path };
    } catch (e) {
      fail(e);
    }
    directory.current?.changed(parentPath(entry.path));
  };

  const remove = async (list: FileEntry[]) => {
    if (list.length === 0) return;
    const one = list.length === 1 ? list[0] : null;
    const ok = await confirm({
      title: one ? t("sftp.delete.title", { name: one.name }) : t("sftp.delete.titleMany", { n: list.length }),
      body: one
        ? t(one.is_dir ? "sftp.delete.dir" : "sftp.delete.file")
        : t(list.some((e) => e.is_dir) ? "sftp.delete.items" : "sftp.delete.files"),
      confirmLabel: t("btn.delete"),
      danger: true,
    });
    if (!ok) return;
    failOnAny(await Promise.allSettled(list.map((e) => api.sftp_remove(sessionId, e.path, e.is_dir))));
    directory.current?.changed(parentPath(list[0].path));
  };

  /** A name `into` already has is left where it is: SFTP refuses to replace it, with no reason a user could read. */
  const move = async (paths: string[], into: string) => {
    const moving = entries.filter((e) => paths.includes(e.path));
    if (!cwd || moving.length === 0) return;
    const taken: string[] = [];
    const results = await Promise.allSettled(
      moving.map(async (e) => {
        const to = joinPath(into, e.name);
        if (await api.sftp_stat(sessionId, to)) taken.push(e.name);
        else await api.sftp_rename(sessionId, e.path, to);
      }),
    );
    if (taken.length > 0) toast(t("sftp.move.taken", { name: taken[0], folder: baseName(into) }), "error");
    failOnAny(results);
    directory.current?.changed(cwd);
  };

  const copyPath = async (path: string) => {
    try {
      await writeClipboard(path);
      toast(t("sftp.pathCopied"), "success");
    } catch {
      toast(t("clipboard.unavailable"), "error");
    }
  };

  const pickAndUpload = async () => upload(await pickUploadFiles());

  const { dragging, html5 } = useFileDrop(rootRef, active && unlocked && !!cwd, (paths) => void upload(paths));

  const pickWith = (path: string, keys: PickKeys) => {
    const from = anchor.current ?? focus ?? path;
    anchor.current = keys.range ? from : path;
    setSelected(
      nextSelection(
        entries.map((e) => e.path),
        selected,
        from,
        path,
        keys,
      ),
    );
  };

  const click = (e: MouseEvent, path: string) =>
    pickWith(path, { range: e.shiftKey, add: isMac(platform) ? e.metaKey : e.ctrlKey });

  const selectNone = () => {
    anchor.current = null;
    setSelected([]);
  };

  const box = useListPointer(
    {
      list: () => listRef.current,
      ids: () => entries.map((e) => e.path),
      selected: () => selected,
      anchor: () => anchor.current,
      mac: () => isMac(platform),
      select: (paths, from) => {
        anchor.current = from;
        setSelected(paths);
      },
      folder: () => cwd,
      panel: () => rootRef.current,
      move: (paths, into) => void move(paths, into),
    },
    dragFromRows,
  );

  const showMenu = (e: MouseEvent, entry: FileEntry | null) => {
    e.preventDefault();
    e.stopPropagation();
    const several = entry !== null && selected.length > 1 && selectedSet.has(entry.path);
    if (!entry) selectNone();
    else if (!several) pickWith(entry.path, ALONE);
    const common: MenuEntry[] = [
      { label: t("sftp.menu.newFolder"), icon: "folder-plus", disabled: !cwd, onSelect: () => setCreating(true) },
      { label: t("sftp.menu.upload"), icon: "upload-simple", disabled: !cwd, onSelect: () => void pickAndUpload() },
      { label: t("sftp.menu.refresh"), icon: "arrows-clockwise", onSelect: refresh },
    ];
    if (!entry) {
      setMenuEntries([
        ...common,
        { kind: "separator" },
        { label: t("sftp.menu.copyPath"), icon: "copy", disabled: !cwd, onSelect: () => cwd && void copyPath(cwd) },
      ]);
    } else if (several) {
      const picked = entries.filter((x) => selectedSet.has(x.path));
      setMenuEntries([
        ...(picked.some((x) => x.is_dir)
          ? []
          : [{ label: t("sftp.menu.download"), icon: "download-simple", onSelect: () => void downloadInto(picked) }]),
        { label: t("sftp.menu.delete"), icon: "trash", danger: true, onSelect: () => void remove(picked) },
        { kind: "separator" },
        ...common.slice(0, 1),
      ]);
    } else {
      setMenuEntries([
        entry.is_dir
          ? { label: t("sftp.menu.open"), icon: "folder-open", onSelect: () => open(entry) }
          : { label: t("sftp.menu.download"), icon: "download-simple", onSelect: () => void download(entry) },
        ...(entry.is_dir
          ? []
          : [
              {
                label: t("sftp.menu.edit"),
                icon: "note-pencil",
                onSelect: () => void editFile(tabId, sessionId, entry.path, entry.name),
              },
            ]),
        { label: t("sftp.menu.rename"), icon: "pencil-simple", onSelect: () => setRenaming(entry.path) },
        { label: t("sftp.menu.delete"), icon: "trash", danger: true, onSelect: () => void remove([entry]) },
        { kind: "separator" },
        { label: t("sftp.menu.copyPath"), icon: "copy", onSelect: () => void copyPath(entry.path) },
        { kind: "separator" },
        ...common.slice(0, 1),
      ]);
    }
    menu.openAt({ x: e.clientX, y: e.clientY });
  };

  // The rows reach these through a ref, so the memoized rows keep the same props and still act on the current state.
  const latest = useRef({ click, open, rename, showMenu });
  useLayoutEffect(() => {
    latest.current = { click, open, rename, showMenu };
  });
  const rowActions = useMemo<RowActions>(
    () => ({
      click: (e, path) => latest.current.click(e, path),
      open: (entry) => latest.current.open(entry),
      showMenu: (e, entry) => latest.current.showMenu(e, entry),
      rename: (entry, name) => void latest.current.rename(entry, name),
      cancelRename: () => setRenaming(null),
      focusList: () => listRef.current?.focus(),
    }),
    [],
  );

  const onKeyDown = (e: KeyboardEvent) => {
    if ((e.target as HTMLElement).tagName === "INPUT" || isImeEvent(e)) return;
    // A held Enter or Escape acts once. After it closed a name field, its repeats come here and would open
    // the row or clear the selection.
    if (e.repeat && (e.key === "Enter" || e.key === "Escape")) {
      e.preventDefault();
      e.stopPropagation();
      return;
    }
    const mac = isMac(platform);
    const picked = entries.filter((x) => selectedSet.has(x.path));
    const only = picked.length === 1 ? picked[0] : undefined;
    if ((mac ? e.metaKey : e.ctrlKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "a") {
      e.preventDefault();
      const paths = entries.map((x) => x.path);
      anchor.current = focus;
      setSelected(focus ? [...paths.filter((p) => p !== focus), focus] : paths);
      return;
    }
    switch (e.key) {
      case "ArrowDown":
      case "ArrowUp": {
        e.preventDefault();
        if (entries.length === 0) break;
        const index = entries.findIndex((x) => x.path === focus);
        const next = Math.max(0, Math.min(entries.length - 1, index + (e.key === "ArrowDown" ? 1 : -1)));
        pickWith(entries[next].path, { range: e.shiftKey, add: false });
        revealRow(e.currentTarget, next);
        break;
      }
      case "Escape":
        if (selected.length > 0) {
          e.preventDefault();
          selectNone();
        }
        break;
      case "Enter":
        if (only) open(only);
        else if (picked.length > 1 && !picked.some((x) => x.is_dir)) void downloadInto(picked);
        break;
      case "F2":
        if (only) setRenaming(only.path);
        break;
      case "Delete":
        void remove(picked);
        break;
      case "Backspace":
        if (mac && e.metaKey) void remove(picked);
        else if (cwd && cwd !== "/") directory.current?.open(parentPath(cwd));
        break;
    }
  };

  return (
    <div ref={rootRef} className={s.panel} style={{ width }} {...html5}>
      <PanelResizer
        panel={rootRef}
        label={t("panel.resize")}
        // The terminal keeps at least as much width as the panel.
        fit={(w, room) => clampWidth(Math.min(w, room / 2))}
        {...resize}
      />
      <div className={s.header}>
        <span className={s.title}>{t("sftp.title")}</span>
        <span className={s.host}>{hostName}</span>
        <div className={s.grow} />
        <IconButton
          icon="upload-simple"
          label={t("sftp.upload")}
          className={s.iconBtn}
          disabled={!cwd}
          onClick={() => void pickAndUpload()}
        />
        <IconButton
          icon="folder-plus"
          label={t("sftp.newFolder")}
          className={s.iconBtn}
          disabled={!cwd}
          onClick={() => setCreating(true)}
        />
        <IconButton
          icon="arrows-clockwise"
          label={t("sftp.refresh")}
          className={cx(s.iconBtn, refreshing && s.spin)}
          onClick={refresh}
        />
      </div>

      <div className={s.pathBar}>
        <IconButton
          small
          icon="caret-left"
          size={14}
          label={t("sftp.parent")}
          className={s.back}
          disabled={!cwd || cwd === "/"}
          onClick={() => cwd && directory.current?.open(parentPath(cwd))}
          data-drop={cwd && cwd !== "/" ? parentPath(cwd) : undefined}
        />
        {cwd && <Breadcrumbs path={cwd} onOpen={(path) => directory.current?.open(path)} />}
        <div className={s.grow} />
        {cwd && !error && <span className={s.count}>{t("sftp.items", { n: entries.length })}</span>}
      </div>

      <div className={s.columns}>
        <span>{t("sftp.col.name")}</span>
        <span className={s.colSize}>{t("sftp.col.size")}</span>
        <span className={s.colDate}>{t("sftp.col.modified")}</span>
        <span className={s.colPerm}>{t("sftp.col.permissions")}</span>
      </div>

      <div
        className={s.list}
        ref={listRef}
        tabIndex={0}
        role="listbox"
        aria-label={t("sftp.title")}
        aria-multiselectable
        aria-busy={loading}
        onKeyDown={onKeyDown}
        onPointerDown={box.down}
        onMouseDown={(e) => {
          pressedRow.current = !!(e.target as Element).closest('[role="option"]');
          // A press picks or boxes rows rather than selecting their text.
          if (!(e.target as Element).closest(`.${s.message}`)) focusListOnPress(e, listRef.current);
        }}
        onClick={(e) => e.target === e.currentTarget && !pressedRow.current && selectNone()}
        onContextMenu={(e) => showMenu(e, null)}
      >
        {creating && (
          <div className={s.row}>
            <span className={s.nameCell}>
              <Icon name="folder-simple" fill size={16} color="var(--accent)" />
              <NameInput
                initial={t("sftp.newFolderName")}
                selectAll
                onCommit={(v, byKey) => void createFolder(v, byKey)}
                onCancel={() => setCreating(false)}
                returnFocus={rowActions.focusList}
              />
            </span>
          </div>
        )}
        {entries.map((entry, index) => (
          <FileRow
            key={entry.path}
            entry={entry}
            index={index}
            selected={selectedSet.has(entry.path)}
            renaming={renaming === entry.path}
            actions={rowActions}
          />
        ))}
        {loading && !error && entries.length === 0 && (
          <div className={s.message}>
            <Spinner size={14} />
            {t("sftp.loading")}
          </div>
        )}
        {error && (
          <div className={s.message}>
            <ErrorText>{t("sftp.loadFailed")}</ErrorText>
            <HintText>{errorMessage(t, error)}</HintText>
            <LinkButton
              icon="arrows-clockwise"
              className={cx(retrying && s.spin)}
              onClick={() => directory.current?.retry()}
            >
              {t("btn.retry")}
            </LinkButton>
          </div>
        )}
        {!loading && !error && entries.length === 0 && !creating && <div className={s.message}>{t("sftp.empty")}</div>}
      </div>

      <EditList tabId={tabId} />
      <TransferList sessionId={sessionId} />

      {dragging && (
        <div className={s.drop}>
          <Icon name="upload-simple" size={24} />
          <span>{t("sftp.dropHere", { path: cwd ?? "~" })}</span>
        </div>
      )}
      <ContextMenu menu={menu} entries={menuEntries} />
    </div>
  );
}

interface RowActions {
  click(e: MouseEvent, path: string): void;
  open(entry: FileEntry): void;
  showMenu(e: MouseEvent, entry: FileEntry): void;
  rename(entry: FileEntry, name: string): void;
  cancelRename(): void;
  focusList(): void;
}

const FileRow = memo(function FileRow({
  entry,
  index,
  selected,
  renaming,
  actions,
}: {
  entry: FileEntry;
  index: number;
  selected: boolean;
  renaming: boolean;
  actions: RowActions;
}) {
  const icon = fileIcon(entry);
  return (
    <div
      role="option"
      data-id={entry.path}
      data-drop={entry.is_dir ? entry.path : undefined}
      data-index={index}
      aria-selected={selected}
      className={cx(s.row, selected && s.rowSelected)}
      title={renaming ? undefined : tooltip(entry)}
      onClick={(e) => actions.click(e, entry.path)}
      onDoubleClick={() => !renaming && actions.open(entry)}
      onContextMenu={(e) => actions.showMenu(e, entry)}
    >
      <span className={s.nameCell}>
        <Icon name={icon.name} fill={icon.fill} size={16} color={icon.color} />
        {renaming ? (
          <NameInput
            initial={entry.name}
            onCommit={(v) => actions.rename(entry, v)}
            onCancel={actions.cancelRename}
            returnFocus={actions.focusList}
          />
        ) : (
          <span className={s.name}>{entry.name}</span>
        )}
      </span>
      <span className={cx(s.meta, s.colSize)}>{entry.is_dir ? "—" : formatBytes(entry.size)}</span>
      <span className={cx(s.meta, s.colDate)}>
        <span className={s.dateShort}>{shortDate(entry.modified)}</span>
        <span className={s.dateLong}>{longDate(entry.modified)}</span>
      </span>
      <span className={cx(s.meta, s.colPerm)}>{entry.permissions}</span>
    </div>
  );
});

/** Each folder above the open one opens with a click. A long path keeps its end in view, and a folder
    focused by keyboard scrolls into view. */
function Breadcrumbs({ path, onOpen }: { path: string; onOpen(path: string): void }) {
  const ref = useRef<HTMLSpanElement>(null);
  const [clipped, setClipped] = useState({ start: false, end: false });
  const names = path.split("/").filter(Boolean);
  const absolute = path.startsWith("/");

  const showClipped = () => {
    const el = ref.current;
    if (!el) return;
    const start = el.scrollLeft > 0;
    const end = el.scrollLeft + el.clientWidth < el.scrollWidth - 1;
    setClipped((c) => (c.start === start && c.end === end ? c : { start, end }));
  };

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const toEnd = () => {
      el.scrollLeft = el.scrollWidth;
      showClipped();
    };
    toEnd();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(toEnd);
    observer.observe(el);
    return () => observer.disconnect();
  }, [path]);

  const crumb = (name: string, i: number) => {
    const to = (absolute ? "/" : "") + names.slice(0, i + 1).join("/");
    return i === names.length - 1 ? (
      <span key={i} className={s.crumbHere}>
        {name}
      </span>
    ) : (
      <button key={i} type="button" className={s.crumb} onClick={() => onOpen(to)} data-drop={to}>
        {name}
      </button>
    );
  };

  return (
    <span
      ref={ref}
      className={cx(s.crumbs, clipped.start && s.crumbsClipStart, clipped.end && s.crumbsClipEnd)}
      title={path}
      onScroll={showClipped}
    >
      <span className={s.crumbTrack}>
        {absolute &&
          (names.length === 0 ? (
            <span className={s.crumbHere}>/</span>
          ) : (
            <button type="button" className={s.crumb} onClick={() => onOpen("/")} data-drop="/">
              /
            </button>
          ))}
        {names.flatMap((name, i) => [...(i > 0 ? [<span key={`/${i}`}>/</span>] : []), crumb(name, i)])}
      </span>
    </span>
  );
}

function NameInput({
  initial,
  selectAll,
  onCommit,
  onCancel,
  returnFocus,
}: {
  initial: string;
  selectAll?: boolean;
  /** `byKey` when Enter commits it, rather than the focus leaving it. */
  onCommit(value: string, byKey: boolean): void;
  onCancel(): void;
  /** Takes the focus when Enter or Escape closes the field, which would otherwise drop it to the page. */
  returnFocus(): void;
}) {
  const t = useT();
  const ref = useRef<HTMLInputElement>(null);
  const finished = useRef(false);
  const [value, setValue] = useState(initial);

  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.focus();
    const dot = initial.lastIndexOf(".");
    el.setSelectionRange(0, selectAll || dot <= 0 ? initial.length : dot);
  }, [initial, selectAll]);

  const finish = (commit: boolean, byKey: boolean) => {
    if (finished.current) return;
    finished.current = true;
    if (commit) onCommit(value, byKey);
    else onCancel();
    // After `finished` is set, so the blur this causes doesn't commit what Escape cancelled.
    if (byKey) returnFocus();
  };

  return (
    <input
      ref={ref}
      className={s.nameInput}
      value={value}
      aria-label={t("sftp.nameLabel")}
      spellCheck={false}
      autoComplete="off"
      onChange={(e) => setValue(e.target.value)}
      onClick={(e) => e.stopPropagation()}
      onDoubleClick={(e) => e.stopPropagation()}
      onBlur={() => finish(true, false)}
      onKeyDown={(e) => {
        e.stopPropagation();
        if (e.key === "Enter") {
          if (isImeEvent(e)) return;
          e.preventDefault();
          finish(true, true);
        } else if (e.key === "Escape") {
          e.preventDefault();
          finish(false, true);
        }
      }}
    />
  );
}
