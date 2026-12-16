import { Fragment, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import {
  Button,
  Chip,
  EmptyState,
  Icon,
  Menu,
  PageHeader,
  SearchField,
  Segmented,
  WordBreaks,
  confirm,
  overlayStyles,
  toast,
  type MenuEntry,
} from "@hatoba/ui";
import { useVaultData } from "@/app/data";
import { errorMessage } from "@/app/errors";
import { formatDate, useT } from "@/i18n";
import { api } from "@/ipc/api";
import type { KeyView } from "@/ipc/types";
import { writeClipboard } from "@/lib/clipboard";
import { cx } from "@/lib/cx";
import { DeployKeyDialog, GenerateKeyDialog, ImportKeyDialog, RenameKeyDialog } from "./KeyDialogs";
import { KeyDetail } from "./KeyDetail";
import { keyTypeLabel, shortFingerprint } from "./keyUtils";
import { useKnownHostsView } from "./KnownHosts";
import s from "./KeysPage.module.css";
import { useListControls } from "./useListControls";

type View = "keys" | "known_hosts";

let lastView: View = "keys";

/** What a view puts in the Keys page, which keeps one header so the switch between views stays mounted. */
export interface PageView {
  count?: ReactNode;
  search?: ReactNode;
  actions?: ReactNode;
  body: ReactNode;
  /** Menus and dialogs. */
  overlays?: ReactNode;
  onKeyDown?: (e: KeyboardEvent) => void;
}

export function KeysPage() {
  const t = useT();
  const [view, setView] = useState<View>(lastView);
  const pageRef = useRef<HTMLDivElement>(null);
  const keys = useKeysView();
  const knownHosts = useKnownHostsView(view === "known_hosts", pageRef);
  const shown = view === "keys" ? keys : knownHosts;
  return (
    <div ref={pageRef} className={s.page} onKeyDown={shown.onKeyDown}>
      <PageHeader
        title={t("sidebar.keys")}
        views={
          <Segmented<View>
            ariaLabel={t("keys.view")}
            value={view}
            options={[
              { value: "keys", label: t("keys.view.keys") },
              { value: "known_hosts", label: t("keys.view.knownHosts") },
            ]}
            onChange={(next) => {
              lastView = next;
              setView(next);
            }}
          />
        }
        count={shown.count}
        search={shown.search}
      >
        {shown.actions}
      </PageHeader>
      <Fragment key={view}>{shown.body}</Fragment>
      {shown.overlays}
    </div>
  );
}

type Dialog =
  { kind: "import" } | { kind: "generate" } | { kind: "rename"; key: KeyView } | { kind: "deploy"; key: KeyView };

function useKeysView(): PageView {
  const t = useT();
  const keys = useVaultData((st) => st.keys);
  const hosts = useVaultData((st) => st.hosts);
  const [query, setQuery] = useState("");
  const [dialog, setDialog] = useState<Dialog | null>(null);

  const visible = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return keys;
    return keys.filter((k) =>
      [k.name, k.fingerprint, keyTypeLabel(k), k.comment].some((v) => v.toLowerCase().includes(q)),
    );
  }, [keys, query]);
  const list = useListControls(visible, (k) => k.id);
  const selected = list.selected;
  const hostName = (id: string) => hosts.find((h) => h.id === id)?.name ?? "";

  const reload = () => useVaultData.getState().reload();

  const afterAdd = async (key: KeyView, doneKey: "keys.import.done" | "keys.generate.done") => {
    setDialog(null);
    setQuery("");
    await reload();
    list.select(key);
    toast(t(doneKey, { name: key.name }), "success");
  };

  const remove = async (key: KeyView) => {
    const users = key.used_by.map(hostName).filter(Boolean);
    const ok = await confirm({
      title: t("keys.delete.title", { name: key.name }),
      confirmLabel: t("keys.delete.confirm"),
      danger: true,
      body: (
        <div className={s.confirmBody}>
          <p className={overlayStyles.dialogText}>
            <WordBreaks>{t("keys.delete.body")}</WordBreaks>
          </p>
          {users.length > 0 && (
            <>
              <p className={overlayStyles.dialogText}>
                <WordBreaks>{t("keys.delete.used", { n: users.length })}</WordBreaks>
              </p>
              <ul className={s.confirmHosts}>
                {users.map((n, i) => (
                  <li key={i}>{n}</li>
                ))}
              </ul>
            </>
          )}
        </div>
      ),
    });
    if (!ok) return;
    try {
      await api.key_delete(key.id);
      list.selectAfter(key);
      await reload();
      toast(t("keys.delete.done", { name: key.name }), "success");
    } catch (e) {
      toast(errorMessage(t, e), "error");
    }
  };

  const copyPublic = async (key: KeyView) => {
    try {
      await writeClipboard(key.public_key);
      toast(t("btn.copied"), "success");
    } catch {
      toast(t("clipboard.unavailable"), "error");
    }
  };

  const menuEntries = (key: KeyView): MenuEntry[] => [
    { label: t("btn.rename"), icon: "pencil-simple", onSelect: () => setDialog({ kind: "rename", key }) },
    { label: t("keys.action.deploy"), icon: "upload-simple", onSelect: () => setDialog({ kind: "deploy", key }) },
    { label: t("keys.detail.copyPublic"), icon: "clipboard-text", onSelect: () => void copyPublic(key) },
    { kind: "separator" },
    { label: t("keys.action.delete"), icon: "trash", danger: true, onSelect: () => void remove(key) },
  ];

  const dialogs = (
    <>
      {dialog?.kind === "import" && (
        <ImportKeyDialog onClose={() => setDialog(null)} onDone={(k) => void afterAdd(k, "keys.import.done")} />
      )}
      {dialog?.kind === "generate" && (
        <GenerateKeyDialog onClose={() => setDialog(null)} onDone={(k) => void afterAdd(k, "keys.generate.done")} />
      )}
      {dialog?.kind === "rename" && (
        <RenameKeyDialog
          keyView={dialog.key}
          onClose={() => setDialog(null)}
          onDone={() => {
            setDialog(null);
            void reload();
          }}
        />
      )}
      {dialog?.kind === "deploy" && (
        <DeployKeyDialog keyView={dialog.key} hosts={hosts} onClose={() => setDialog(null)} />
      )}
    </>
  );

  const importButton = (
    <Button icon="download-simple" onClick={() => setDialog({ kind: "import" })}>
      {t("keys.import")}
    </Button>
  );
  const generateButton = (
    <Button variant="primary" icon="plus" onClick={() => setDialog({ kind: "generate" })}>
      {t("keys.generate")}
    </Button>
  );

  if (keys.length === 0) {
    return {
      count: t("keys.count", { n: 0 }),
      body: (
        <div className={s.emptyWrap}>
          <EmptyState
            icon="key"
            title={t("keys.empty.title")}
            body={t("keys.empty.body")}
            actions={
              <>
                {generateButton}
                {importButton}
              </>
            }
          />
        </div>
      ),
      overlays: dialogs,
    };
  }

  return {
    count: t("keys.count", { n: keys.length }),
    search: (
      <SearchField ref={list.searchRef} value={query} onChange={setQuery} placeholder={t("keys.search")} width={200} />
    ),
    actions: (
      <>
        {importButton}
        {generateButton}
      </>
    ),
    onKeyDown: list.handleKeys((k) => void remove(k)),
    body: (
      <div className={s.body}>
        <div className={s.listCol}>
          <div className={s.head}>
            <span className={s.headName}>{t("keys.col.name")}</span>
            <span>{t("keys.col.type")}</span>
            <span>{t("keys.col.fingerprint")}</span>
            <span>{t("keys.col.created")}</span>
            <span>{t("keys.col.usedBy")}</span>
          </div>
          {/* The focus stays on the list; the active option tells a screen reader which key is selected. */}
          <div {...list.listProps} className={s.list} aria-label={t("keys.list")}>
            {visible.length === 0 && <div className={s.noMatch}>{t("keys.noMatch")}</div>}
            {visible.map((k) => {
              const users = k.used_by.map(hostName).filter(Boolean);
              return (
                <div key={k.id} {...list.rowProps(k)} className={cx(s.row, k === selected && s.rowOn)}>
                  <span className={s.cellName}>
                    <Icon name="key" className={s.keyIcon} />
                    <span className={s.nameText}>{k.name}</span>
                  </span>
                  <Chip mono className={s.typeBadge}>
                    {keyTypeLabel(k)}
                  </Chip>
                  <span className={s.cellFingerprint} title={k.fingerprint}>
                    {shortFingerprint(k.fingerprint)}
                  </span>
                  <span className={s.cellCreated}>{formatDate(k.created_at)}</span>
                  <span className={s.cellUsed}>
                    {users.length === 0 ? (
                      <span className={s.unused}>{t("keys.unused")}</span>
                    ) : (
                      <>
                        <span className={s.usedFirst}>{users[0]}</span>
                        {users.length > 1 && <span className={s.usedMore}>+{users.length - 1}</span>}
                      </>
                    )}
                  </span>
                </div>
              );
            })}
          </div>
        </div>
        {selected && (
          <KeyDetail
            key={selected.id}
            keyView={selected}
            onCopyPublic={() => void copyPublic(selected)}
            onRename={() => setDialog({ kind: "rename", key: selected })}
            onDeploy={() => setDialog({ kind: "deploy", key: selected })}
            onDelete={() => void remove(selected)}
          />
        )}
      </div>
    ),
    overlays: (
      <>
        {list.menu.anchor && list.menuItem && (
          <Menu anchor={list.menu.anchor} onClose={list.menu.close} entries={menuEntries(list.menuItem)} />
        )}
        {dialogs}
      </>
    ),
  };
}
