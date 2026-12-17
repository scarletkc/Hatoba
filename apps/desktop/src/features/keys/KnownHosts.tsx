import { useCallback, useEffect, useMemo, useRef, useState, type RefObject } from "react";
import { Button, Chip, EmptyState, Icon, LinkButton, Menu, SearchField, toast, type MenuEntry } from "@hatoba/ui";
import { useVaultData } from "@/app/data";
import { errorMessage } from "@/app/errors";
import { formatDate, useT } from "@/i18n";
import { api } from "@/ipc/api";
import type { HostView, KnownHostKeyView, KnownHostView } from "@/ipc/types";
import { useBackendEvent } from "@/ipc/useBackendEvent";
import { hostPort } from "@/lib/address";
import { writeClipboard } from "@/lib/clipboard";
import { cx } from "@/lib/cx";
import { UsedHosts } from "./KeyDetail";
import type { PageView } from "./KeysPage";
import { hostKeyTypeLabel } from "./keyUtils";
import { KnownHostsImportDialog } from "./KnownHostsImport";
import s from "./KeysPage.module.css";
import { useListControls } from "./useListControls";

/** The host key check matches the address case-insensitively, so one row is one server. */
const rowId = (k: KnownHostView) => hostPort(k.host.toLowerCase(), k.port);
// Numeric, so 10.0.8.21 comes before 43.206.118.27 and that before 172.31.40.8.
const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });
const byAddress = (a: KnownHostView, b: KnownHostView) => collator.compare(a.host, b.host) || a.port - b.port;
const typeLabels = (k: KnownHostView) => k.keys.map((key) => hostKeyTypeLabel(key.key_type));

export function useKnownHostsView(active: boolean, pageRef: RefObject<HTMLElement | null>): PageView {
  const t = useT();
  const hosts = useVaultData((st) => st.hosts);
  const [known, setKnown] = useState<KnownHostView[] | null>(null);
  const [query, setQuery] = useState("");
  const [importing, setImporting] = useState(false);

  const load = useCallback(async () => {
    try {
      setKnown((await api.known_hosts_list()).sort(byAddress));
    } catch (e) {
      toast(errorMessage(t, e), "error");
    }
  }, [t]);
  useEffect(() => {
    if (active) void load();
  }, [active, load]);
  // A key trusted in a tab, or one that sync brings, while the list is open.
  useBackendEvent(
    "vault://changed",
    ({ scope }) => {
      if (scope === "all") void load();
    },
    { enabled: active },
  );

  const hostNames = useMemo(() => new Map(hosts.map((h) => [h.id, h.name])), [hosts]);
  const users = useCallback(
    (k: KnownHostView) => k.used_by.map((id) => hostNames.get(id)).filter((n): n is string => !!n),
    [hostNames],
  );

  const visible = useMemo(() => {
    const all = known ?? [];
    const q = query.trim().toLowerCase();
    if (!q) return all;
    return all.filter((k) =>
      [
        hostPort(k.host, k.port),
        ...k.keys.flatMap((key) => [key.key_type, key.fingerprint]),
        ...typeLabels(k),
        ...users(k),
      ].some((v) => v.toLowerCase().includes(q)),
    );
  }, [known, query, users]);
  const list = useListControls(visible, rowId);
  const selected = list.selected;

  // Nothing asks first, so a second press while one is removed would remove the next row too.
  const removing = useRef(false);
  // Removing remounts the detail, or the list after the last server, and the focus there drops to the page.
  const refocus = useRef(false);
  useEffect(() => {
    if (!refocus.current) return;
    refocus.current = false;
    const page = pageRef.current;
    if (!page || page.contains(document.activeElement)) return;
    (list.listRef.current ?? page.querySelector<HTMLElement>('[role="radio"][aria-checked="true"]'))?.focus();
  }, [known, pageRef, list.listRef]);
  const remove = async (k: KnownHostView) => {
    if (removing.current) return;
    removing.current = true;
    refocus.current = pageRef.current?.contains(document.activeElement) ?? false;
    try {
      await api.known_host_delete(k.host, k.port);
      list.selectAfter(k);
      await load();
      toast(t("keys.known.removed", { host: hostPort(k.host, k.port), n: k.keys.length }), "success");
    } catch (e) {
      toast(errorMessage(t, e), "error");
    } finally {
      removing.current = false;
    }
  };

  const copyPublic = async (keys: KnownHostKeyView[]) => {
    try {
      await writeClipboard(keys.map((key) => key.public_key).join("\n"));
      toast(t("btn.copied"), "success");
    } catch {
      toast(t("clipboard.unavailable"), "error");
    }
  };

  const menuEntries = (k: KnownHostView): MenuEntry[] => [
    {
      label: t("keys.known.copyPublic", { n: k.keys.length }),
      icon: "clipboard-text",
      onSelect: () => void copyPublic(k.keys),
    },
    { kind: "separator" },
    { label: t("keys.known.remove"), icon: "trash", danger: true, onSelect: () => void remove(k) },
  ];

  const importButton = (
    <Button icon="download-simple" onClick={() => setImporting(true)}>
      {t("keys.import")}
    </Button>
  );
  const importDialog = importing && (
    <KnownHostsImportDialog onClose={() => setImporting(false)} onDone={() => void load()} />
  );

  if (known === null || known.length === 0) {
    return {
      count: known ? t("hosts.count", { n: 0 }) : undefined,
      body: (
        <div className={s.emptyWrap}>
          {known && (
            <EmptyState
              icon="fingerprint"
              title={t("keys.known.empty.title")}
              body={t("keys.known.empty.body")}
              actions={importButton}
            />
          )}
        </div>
      ),
      overlays: importDialog,
    };
  }

  return {
    count: t("hosts.count", { n: known.length }),
    search: (
      <SearchField
        ref={list.searchRef}
        value={query}
        onChange={setQuery}
        placeholder={t("keys.known.search")}
        width={200}
        className={s.knownSearch}
      />
    ),
    actions: importButton,
    onKeyDown: list.handleKeys((k) => void remove(k)),
    body: (
      <div className={s.body}>
        <div className={cx(s.listCol, s.knownList)}>
          <div className={s.head}>
            <span className={s.headName}>{t("keys.known.col.host")}</span>
            <span>{t("keys.col.type")}</span>
            <span>{t("keys.known.trusted")}</span>
            <span>{t("keys.col.usedBy")}</span>
          </div>
          {/* The focus stays on the list; the active option tells a screen reader which server is selected. */}
          <div {...list.listProps} className={s.list} aria-label={t("keys.known.list")}>
            {visible.length === 0 && <div className={s.noMatch}>{t("keys.known.noMatch")}</div>}
            {visible.map((k) => {
              const names = users(k);
              const types = typeLabels(k);
              return (
                <div key={rowId(k)} {...list.rowProps(k)} className={cx(s.row, k === selected && s.rowOn)}>
                  <span className={s.cellName}>
                    <Icon name="fingerprint" className={s.keyIcon} />
                    <span className={s.nameText}>{hostPort(k.host, k.port)}</span>
                  </span>
                  <span className={s.cellTypes} title={types.join(", ")}>
                    <Chip mono className={s.typeBadge}>
                      {types[0]}
                    </Chip>
                    {types.length > 1 && <span className={s.usedMore}>+{types.length - 1}</span>}
                  </span>
                  <span className={s.cellCreated}>{formatDate(k.keys[0].trusted_at)}</span>
                  <span className={s.cellUsed}>
                    {names.length === 0 ? (
                      <span className={s.unused}>{t("keys.unused")}</span>
                    ) : (
                      <>
                        <span className={s.usedFirst}>{names[0]}</span>
                        {names.length > 1 && <span className={s.usedMore}>+{names.length - 1}</span>}
                      </>
                    )}
                  </span>
                </div>
              );
            })}
          </div>
        </div>
        {selected && (
          <KnownHostDetail
            key={rowId(selected)}
            known={selected}
            onCopyPublic={(key) => void copyPublic([key])}
            onRemove={() => void remove(selected)}
          />
        )}
      </div>
    ),
    overlays: (
      <>
        {list.menu.anchor && list.menuItem && (
          <Menu anchor={list.menu.anchor} onClose={list.menu.close} entries={menuEntries(list.menuItem)} />
        )}
        {importDialog}
      </>
    ),
  };
}

function KnownHostDetail({
  known,
  onCopyPublic,
  onRemove,
}: {
  known: KnownHostView;
  onCopyPublic: (key: KnownHostKeyView) => void;
  onRemove: () => void;
}) {
  const t = useT();
  const allHosts = useVaultData((st) => st.hosts);
  const hosts = known.used_by.map((id) => allHosts.find((h) => h.id === id)).filter((h): h is HostView => !!h);
  const name = hostPort(known.host, known.port);

  return (
    <aside className={s.panel} aria-label={name}>
      <div className={s.panelScroll}>
        <div className={s.panelHead}>
          <div className={s.panelTile}>
            <Icon name="fingerprint" />
          </div>
          {/* No line of key types under the name: each key's section is titled with its type. */}
          <div className={s.panelHeadText}>
            <div className={s.panelName} title={name}>
              {name}
            </div>
          </div>
        </div>

        {known.keys.map((key) => (
          <div key={key.key_type} className={s.block}>
            <div className={s.blockHead}>
              <span className={s.blockTitle}>{hostKeyTypeLabel(key.key_type)}</span>
              <LinkButton icon="copy" aria-label={t("keys.detail.copyPublic")} onClick={() => onCopyPublic(key)}>
                {t("btn.copy")}
              </LinkButton>
            </div>
            <div className={s.facts}>
              <span className={s.factLabel}>{t("keys.detail.fingerprint")}</span>
              <span className={`${s.fingerprint} selectable`}>{key.fingerprint}</span>
              <span className={s.factLabel}>{t("keys.known.trusted")}</span>
              <span>{formatDate(key.trusted_at)}</span>
            </div>
            <div className={`${s.publicKey} selectable`}>{key.public_key}</div>
          </div>
        ))}

        <UsedHosts hosts={hosts} empty={t("keys.known.noHosts")} />
      </div>
      <div className={s.panelFoot}>
        <span className={s.footSpacer} />
        <LinkButton tone="danger" className={s.deleteLink} onClick={onRemove}>
          {t("keys.known.remove")}
        </LinkButton>
      </div>
    </aside>
  );
}
