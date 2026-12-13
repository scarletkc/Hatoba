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
  ErrorText,
  HintText,
  Icon,
  IconButton,
  LinkButton,
  Menu,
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
import { editFile } from "@/session/edits";
import { browseDirectory } from "./directory";
import { EditList } from "./EditList";
import { fileIcon } from "./fileIcon";
import { pickSavePath, pickUploadFiles } from "./native";
import { joinPath, parentPath, splitLastSegment } from "./paths";
import { TransferList } from "./TransferList";
import { useFileDrop } from "./useFileDrop";
import s from "./SftpPanel.module.css";

const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });

function sortEntries(list: FileEntry[]): FileEntry[] {
  return [...list].sort((a, b) => Number(b.is_dir) - Number(a.is_dir) || collator.compare(a.name, b.name));
}

function shortDate(ms: number | null): string {
  if (ms == null) return "—";
  const d = new Date(ms);
  return `${String(d.getMonth() + 1).padStart(2, "0")}/${String(d.getDate()).padStart(2, "0")}`;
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
    lines.push(
      `${formatDate(e.modified)} ${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`,
    );
  }
  return lines.join("\n");
}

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
  const [selected, setSelected] = useState<string | null>(null);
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
  /** Set when another folder has been listed: the row to show once it renders, or null for the top. */
  const reveal = useRef<string | null | undefined>(undefined);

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
          setEntries(sortEntries(list));
          if (previous === dir) {
            const keep = (path: string | null) => (path && list.some((entry) => entry.path === path) ? path : null);
            setSelected(keep);
            setRenaming(keep);
            return;
          }
          // As in a file manager, a folder opens at its top, and going up selects the folder you came from.
          const cameFrom = previous
            ? list.find((e) => previous === e.path || previous.startsWith(`${e.path}/`))
            : undefined;
          setSelected(cameFrom?.path ?? null);
          setRenaming(null);
          setCreating(false);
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

  useEffect(() => {
    directory.current?.setActive(active);
  }, [active]);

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

  const fail = (e: unknown) => toast(errorMessage(t, e), "error");

  const upload = async (paths: string[]) => {
    if (!cwd || paths.length === 0) return;
    const results = await Promise.allSettled(paths.map((p) => api.sftp_upload(sessionId, p, cwd)));
    const failed = results.find((r): r is PromiseRejectedResult => r.status === "rejected");
    if (failed) fail(failed.reason);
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

  const open = (entry: FileEntry) => (entry.is_dir ? directory.current?.open(entry.path) : void download(entry));

  const validName = (name: string) => {
    const ok = name.trim() !== "" && !name.includes("/");
    if (!ok) toast(t("sftp.invalidName"), "error");
    return ok;
  };

  const createFolder = async (name: string) => {
    setCreating(false);
    if (!cwd || !validName(name)) return;
    try {
      await api.sftp_mkdir(sessionId, joinPath(cwd, name.trim()));
    } catch (e) {
      fail(e);
    }
    directory.current?.changed(cwd);
  };

  const rename = async (entry: FileEntry, name: string) => {
    setRenaming(null);
    if (name === entry.name || !validName(name)) return;
    try {
      await api.sftp_rename(sessionId, entry.path, joinPath(parentPath(entry.path), name.trim()));
    } catch (e) {
      fail(e);
    }
    directory.current?.changed(parentPath(entry.path));
  };

  const remove = async (entry: FileEntry) => {
    const ok = await confirm({
      title: t("sftp.delete.title", { name: entry.name }),
      body: t(entry.is_dir ? "sftp.delete.dir" : "sftp.delete.file"),
      confirmLabel: t("btn.delete"),
      danger: true,
    });
    if (!ok) return;
    try {
      await api.sftp_remove(sessionId, entry.path, entry.is_dir);
    } catch (e) {
      fail(e);
    }
    directory.current?.changed(parentPath(entry.path));
  };

  const copyPath = async (path: string) => {
    try {
      await writeClipboard(path);
      toast(t("sftp.pathCopied"), "success");
    } catch {
      toast(t("terminal.clipboardDenied"), "error");
    }
  };

  const pickAndUpload = async () => upload(await pickUploadFiles());

  const { dragging, html5 } = useFileDrop(rootRef, active && unlocked, (paths) => void upload(paths));

  const showMenu = (e: MouseEvent, entry: FileEntry | null) => {
    e.preventDefault();
    e.stopPropagation();
    setSelected(entry?.path ?? null);
    const common: MenuEntry[] = [
      { label: t("sftp.menu.newFolder"), icon: "folder-plus", onSelect: () => setCreating(true) },
      { label: t("sftp.menu.upload"), icon: "upload-simple", onSelect: () => void pickAndUpload() },
      { label: t("sftp.menu.refresh"), icon: "arrows-clockwise", onSelect: refresh },
    ];
    if (!entry) {
      setMenuEntries([
        ...common,
        { kind: "separator" },
        { label: t("sftp.menu.copyPath"), icon: "copy", disabled: !cwd, onSelect: () => cwd && void copyPath(cwd) },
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
        { label: t("sftp.menu.delete"), icon: "trash", danger: true, onSelect: () => void remove(entry) },
        { kind: "separator" },
        { label: t("sftp.menu.copyPath"), icon: "copy", onSelect: () => void copyPath(entry.path) },
        { kind: "separator" },
        ...common.slice(0, 1),
      ]);
    }
    menu.openAt({ x: e.clientX, y: e.clientY });
  };

  // The rows reach these through a ref, so the memoized rows keep the same props and still act on the current state.
  const latest = useRef({ open, rename, showMenu });
  useLayoutEffect(() => {
    latest.current = { open, rename, showMenu };
  });
  const rowActions = useMemo<RowActions>(
    () => ({
      select: setSelected,
      open: (entry) => latest.current.open(entry),
      showMenu: (e, entry) => latest.current.showMenu(e, entry),
      rename: (entry, name) => void latest.current.rename(entry, name),
      cancelRename: () => setRenaming(null),
    }),
    [],
  );

  const onKeyDown = (e: KeyboardEvent) => {
    if ((e.target as HTMLElement).tagName === "INPUT" || isImeEvent(e)) return;
    const index = entries.findIndex((x) => x.path === selected);
    const current = index >= 0 ? entries[index] : undefined;
    switch (e.key) {
      case "ArrowDown":
      case "ArrowUp": {
        e.preventDefault();
        const next = Math.max(0, Math.min(entries.length - 1, index + (e.key === "ArrowDown" ? 1 : -1)));
        setSelected(entries[next]?.path ?? null);
        revealRow(e.currentTarget, next);
        break;
      }
      case "Enter":
        if (current) open(current);
        break;
      case "F2":
        if (current) setRenaming(current.path);
        break;
      case "Delete":
        if (current) void remove(current);
        break;
      case "Backspace":
        if (cwd && cwd !== "/") directory.current?.open(parentPath(cwd));
        break;
    }
  };

  const [dirPrefix, dirLast] = cwd ? splitLastSegment(cwd) : ["", ""];

  return (
    <div ref={rootRef} className={s.panel} {...html5}>
      <div className={s.header}>
        <span className={s.title}>{t("sftp.title")}</span>
        <span className={s.host}>{hostName}</span>
        <div className={s.grow} />
        <IconButton
          icon="upload-simple"
          label={t("sftp.upload")}
          className={s.iconBtn}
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
        />
        <span className={cx(s.path, "selectable")} title={cwd ?? undefined}>
          {dirPrefix}
          <span className={s.pathLast}>{dirLast}</span>
        </span>
        <div className={s.grow} />
        {cwd && !error && <span className={s.count}>{t("sftp.items", { n: entries.length })}</span>}
      </div>

      <div className={s.columns}>
        <span>{t("sftp.col.name")}</span>
        <span className={s.right}>{t("sftp.col.size")}</span>
        <span className={s.right}>{t("sftp.col.modified")}</span>
      </div>

      <div
        className={s.list}
        ref={listRef}
        tabIndex={0}
        role="listbox"
        aria-label={t("sftp.title")}
        aria-busy={loading}
        onKeyDown={onKeyDown}
        onClick={(e) => e.target === e.currentTarget && setSelected(null)}
        onContextMenu={(e) => showMenu(e, null)}
      >
        {creating && (
          <div className={s.row}>
            <span className={s.nameCell}>
              <Icon name="folder-simple" fill size={14} color="var(--accent)" />
              <NameInput
                initial={t("sftp.newFolderName")}
                selectAll
                onCommit={(v) => void createFolder(v)}
                onCancel={() => setCreating(false)}
              />
            </span>
            <span />
            <span />
          </div>
        )}
        {entries.map((entry, index) => (
          <FileRow
            key={entry.path}
            entry={entry}
            index={index}
            selected={selected === entry.path}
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
      {menu.anchor && <Menu anchor={menu.anchor} entries={menuEntries} onClose={menu.close} minWidth={168} />}
    </div>
  );
}

interface RowActions {
  select(path: string): void;
  open(entry: FileEntry): void;
  showMenu(e: MouseEvent, entry: FileEntry): void;
  rename(entry: FileEntry, name: string): void;
  cancelRename(): void;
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
      data-index={index}
      aria-selected={selected}
      className={cx(s.row, selected && s.rowSelected)}
      title={renaming ? undefined : tooltip(entry)}
      onClick={() => actions.select(entry.path)}
      onDoubleClick={() => !renaming && actions.open(entry)}
      onContextMenu={(e) => actions.showMenu(e, entry)}
    >
      <span className={s.nameCell}>
        <Icon name={icon.name} fill={icon.fill} size={14} color={icon.color} />
        {renaming ? (
          <NameInput initial={entry.name} onCommit={(v) => actions.rename(entry, v)} onCancel={actions.cancelRename} />
        ) : (
          <span className={s.name}>{entry.name}</span>
        )}
      </span>
      <span className={s.meta}>{entry.is_dir ? "—" : formatBytes(entry.size)}</span>
      <span className={s.meta}>{shortDate(entry.modified)}</span>
    </div>
  );
});

function NameInput({
  initial,
  selectAll,
  onCommit,
  onCancel,
}: {
  initial: string;
  selectAll?: boolean;
  onCommit(value: string): void;
  onCancel(): void;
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

  const finish = (commit: boolean) => {
    if (finished.current) return;
    finished.current = true;
    if (commit) onCommit(value);
    else onCancel();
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
      onBlur={() => finish(true)}
      onKeyDown={(e) => {
        e.stopPropagation();
        if (e.key === "Enter") {
          if (isImeEvent(e)) return;
          e.preventDefault();
          finish(true);
        } else if (e.key === "Escape") {
          e.preventDefault();
          finish(false);
        }
      }}
    />
  );
}
