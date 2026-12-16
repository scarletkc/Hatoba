import {
  useCallback,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
  type MouseEvent,
  type ReactNode,
} from "react";
import {
  Chip,
  EmptyState,
  Icon,
  LinkButton,
  Menu,
  PageHeader,
  SearchField,
  toast,
  useMenu,
  type MenuEntry,
} from "@hatoba/ui";
import { useVaultData } from "@/app/data";
import { errorMessage } from "@/app/errors";
import { useApp } from "@/app/store";
import { formatDate, useT } from "@/i18n";
import { api } from "@/ipc/api";
import type { HostView, KnownHostKeyView, KnownHostView } from "@/ipc/types";
import { useBackendEvent } from "@/ipc/useBackendEvent";
import { hostPort } from "@/lib/address";
import { cx } from "@/lib/cx";
import { isMac } from "@/lib/platform";
import { copyText } from "./clipboard";
import { UsedHosts } from "./KeyDetail";
import { hostKeyTypeLabel } from "./keyUtils";
import s from "./KeysPage.module.css";

/** The host key check matches the address case-insensitively, so one row is one server. */
const rowId = (k: KnownHostView) => hostPort(k.host.toLowerCase(), k.port);
// Numeric, so 10.0.8.21 comes before 43.206.118.27 and that before 172.31.40.8.
const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });
const byAddress = (a: KnownHostView, b: KnownHostView) => collator.compare(a.host, b.host) || a.port - b.port;
const typeLabels = (k: KnownHostView) => k.keys.map((key) => hostKeyTypeLabel(key.key_type));

export function KnownHostsView({ switcher }: { switcher: ReactNode }) {
  const t = useT();
  const platform = useApp((st) => st.info.platform);
  const hosts = useVaultData((st) => st.hosts);
  const [known, setKnown] = useState<KnownHostView[] | null>(null);
  const [query, setQuery] = useState("");
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [ctxId, setCtxId] = useState<string | null>(null);
  const rowMenu = useMenu();
  const searchRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const pageRef = useRef<HTMLDivElement>(null);
  const optionId = `${useId()}-known-`;

  const load = useCallback(async () => {
    try {
      setKnown((await api.known_hosts_list()).sort(byAddress));
    } catch (e) {
      toast(errorMessage(t, e), "error");
    }
  }, [t]);
  useEffect(() => void load(), [load]);
  // A key trusted in a tab, or one that sync brings, while the list is open.
  useBackendEvent("vault://changed", ({ scope }) => {
    if (scope === "all") void load();
  });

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
  const selected = visible.find((k) => rowId(k) === selectedId) ?? visible[0] ?? null;

  // Nothing asks first, so a second press while one is removed would remove the next row too.
  const removing = useRef(false);
  // Removing remounts the detail, or the whole view after the last server, and the focus there drops to the page.
  const refocus = useRef(false);
  useEffect(() => {
    if (!refocus.current) return;
    refocus.current = false;
    const page = pageRef.current;
    if (!page || page.contains(document.activeElement)) return;
    (listRef.current ?? page.querySelector<HTMLElement>('[role="radio"][aria-checked="true"]'))?.focus();
  }, [known]);
  const remove = async (k: KnownHostView) => {
    if (removing.current) return;
    removing.current = true;
    refocus.current = pageRef.current?.contains(document.activeElement) ?? false;
    const index = visible.findIndex((x) => rowId(x) === rowId(k));
    const next = visible[index + 1] ?? visible[index - 1];
    try {
      await api.known_host_delete(k.host, k.port);
      setSelectedId(next ? rowId(next) : null);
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
      await copyText(keys.map((key) => key.public_key).join("\n"));
      toast(t("btn.copied"), "success");
    } catch {
      toast(t("err.internal"), "error");
    }
  };

  const move = (delta: number) => {
    const index = visible.findIndex((k) => k === selected);
    const next = visible[Math.max(0, Math.min(visible.length - 1, index + delta))];
    if (!next) return;
    setSelectedId(rowId(next));
    requestAnimationFrame(() =>
      listRef.current
        ?.querySelector(`[data-known-id="${CSS.escape(rowId(next))}"]`)
        ?.scrollIntoView({ block: "nearest" }),
    );
  };

  const onKeyDown = (e: KeyboardEvent) => {
    const inSearch = e.target === searchRef.current;
    const onList = e.target === listRef.current;
    if (!inSearch && !onList) return;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      move(e.key === "ArrowDown" ? 1 : -1);
    } else if (onList && selected && (e.key === "Delete" || (isMac(platform) && e.metaKey && e.key === "Backspace"))) {
      e.preventDefault();
      // A held key would remove row after row.
      if (!e.repeat) void remove(selected);
    } else if (onList && e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey && e.key !== " ") {
      searchRef.current?.focus();
    }
  };

  const onContext = (e: MouseEvent, k: KnownHostView) => {
    e.preventDefault();
    setSelectedId(rowId(k));
    setCtxId(rowId(k));
    rowMenu.openAt({ x: e.clientX, y: e.clientY });
  };
  const ctxKnown = known?.find((k) => rowId(k) === ctxId);

  const menuEntries = (k: KnownHostView): MenuEntry[] => [
    {
      label: t("keys.known.copyPublic", { n: k.keys.length }),
      icon: "clipboard-text",
      onSelect: () => void copyPublic(k.keys),
    },
    { kind: "separator" },
    { label: t("keys.known.remove"), icon: "trash", danger: true, onSelect: () => void remove(k) },
  ];

  if (known === null || known.length === 0) {
    return (
      <div ref={pageRef} className={s.page}>
        <PageHeader title={t("sidebar.keys")} views={switcher} count={known ? t("hosts.count", { n: 0 }) : undefined} />
        <div className={s.emptyWrap}>
          {known && (
            <EmptyState icon="fingerprint" title={t("keys.known.empty.title")} body={t("keys.known.empty.body")} />
          )}
        </div>
      </div>
    );
  }

  return (
    <div ref={pageRef} className={s.page} onKeyDown={onKeyDown}>
      <PageHeader
        title={t("sidebar.keys")}
        views={switcher}
        count={t("hosts.count", { n: known.length })}
        search={
          <SearchField
            ref={searchRef}
            value={query}
            onChange={setQuery}
            placeholder={t("keys.known.search")}
            width={200}
            className={s.knownSearch}
          />
        }
      />
      <div className={s.body}>
        <div className={cx(s.listCol, s.knownList)}>
          <div className={s.head}>
            <span className={s.headName}>{t("keys.known.col.host")}</span>
            <span>{t("keys.col.type")}</span>
            <span>{t("keys.known.trusted")}</span>
            <span>{t("keys.col.usedBy")}</span>
          </div>
          {/* The focus stays on the list; the active option tells a screen reader which key is selected. */}
          <div
            ref={listRef}
            className={s.list}
            tabIndex={0}
            role="listbox"
            aria-label={t("keys.known.list")}
            aria-activedescendant={selected ? optionId + rowId(selected) : undefined}
          >
            {visible.length === 0 && <div className={s.noMatch}>{t("keys.known.noMatch")}</div>}
            {visible.map((k) => {
              const id = rowId(k);
              const names = users(k);
              const types = typeLabels(k);
              const on = k === selected;
              return (
                <div
                  key={id}
                  id={optionId + id}
                  role="option"
                  aria-selected={on}
                  data-known-id={id}
                  className={cx(s.row, on && s.rowOn)}
                  onClick={() => setSelectedId(id)}
                  onContextMenu={(e) => onContext(e, k)}
                >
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
                    {names.length > 0 && (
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
      {rowMenu.anchor && ctxKnown && (
        <Menu anchor={rowMenu.anchor} onClose={rowMenu.close} entries={menuEntries(ctxKnown)} />
      )}
    </div>
  );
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
          <div className={s.panelHeadText}>
            <div className={s.panelName} title={name}>
              {name}
            </div>
            <div className={s.panelMeta}>{typeLabels(known).join(" · ")}</div>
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
