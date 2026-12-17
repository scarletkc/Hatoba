import {
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
  type MouseEvent,
  type SyntheticEvent,
} from "react";
import {
  Button,
  EmptyState,
  ErrorText,
  IconButton,
  Menu,
  PageHeader,
  Spinner,
  StatusDot,
  confirm,
  isImeEvent,
  layoutStyles,
  toast,
  useMenu,
  type MenuEntry,
} from "@hatoba/ui";
import { useVaultData } from "@/app/data";
import { errorMessage } from "@/app/errors";
import { useApp } from "@/app/store";
import { useT } from "@/i18n";
import { api } from "@/ipc/api";
import type { ForwardInput, ForwardView, HostView, RunningForwardView } from "@/ipc/types";
import { forwardDest, forwardLabel, forwardRule, hostPort } from "@/lib/address";
import { writeClipboard } from "@/lib/clipboard";
import { cx } from "@/lib/cx";
import { OsIcon } from "@/lib/OsIcon";
import { isMac } from "@/lib/platform";
import { forwardFailure, runningForward, useConnections } from "@/session/connections";
import { dropForwardRule, putForwardRule, startForward, stopForward, useForwardRules } from "@/session/forwards";
import { ForwardDialog } from "./ForwardDialog";
import s from "./ForwardsPage.module.css";

const toInput = (f: ForwardView, patch: Partial<ForwardInput> = {}): ForwardInput => ({
  id: f.id,
  host_id: f.host_id,
  name: f.name,
  kind: f.kind,
  bind_address: f.bind_address,
  bind_port: f.bind_port,
  dest_host: f.dest_host,
  dest_port: f.dest_port,
  auto_start: f.auto_start,
  ...patch,
});

const toggled = (set: ReadonlySet<string>, id: string, on: boolean): ReadonlySet<string> => {
  const next = new Set(set);
  if (on) next.add(id);
  else next.delete(id);
  return next;
};

/** Keeps a double-click on a row's control from opening the rule. */
const keepClick = (e: SyntheticEvent) => e.stopPropagation();

interface RowState {
  running: RunningForwardView | null;
  starting: boolean;
  failure: string | null;
  busy: boolean;
  pending: boolean;
}

export function ForwardsPage({ hostId }: { hostId: string | null }) {
  const t = useT();
  const platform = useApp((st) => st.info.platform);
  const hosts = useVaultData((st) => st.hosts);
  const { rules: items, loadFailed } = useForwardRules();
  const [dialog, setDialog] = useState<{ forward: ForwardView | null } | null>(null);
  const [pending, setPending] = useState<ReadonlySet<string>>(new Set());
  const [starting, setStarting] = useState<ReadonlySet<string>>(new Set());
  const [stopping, setStopping] = useState<ReadonlySet<string>>(new Set());
  const [failures, setFailures] = useState<Readonly<Record<string, string>>>({});
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [ctxId, setCtxId] = useState<string | null>(null);
  const rowMenu = useMenu();
  const connections = useConnections();
  const focused = useRef<HTMLDivElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const optionId = `${useId()}-forward-`;

  const sections = useMemo(() => {
    const byHost = new Map<string, ForwardView[]>();
    for (const f of items ?? []) byHost.set(f.host_id, [...(byHost.get(f.host_id) ?? []), f]);
    return hosts
      .filter((h) => byHost.has(h.id))
      .sort((a, b) => a.name.localeCompare(b.name))
      .map((host) => ({ host, forwards: byHost.get(host.id)! }));
  }, [hosts, items]);
  const order = useMemo(() => sections.flatMap((x) => x.forwards), [sections]);
  const count = order.length;
  const selected = order.find((f) => f.id === selectedId) ?? null;

  const ready = items !== null;
  useEffect(() => {
    if (ready) focused.current?.scrollIntoView({ block: "start" });
  }, [ready, hostId]);

  // A rule that ran since, started from a tab or with the connection, drops the failure of an earlier start here.
  useEffect(() => {
    setFailures((all) => {
      const ran = Object.keys(all).filter((id) => connections.some((c) => runningForward(c, id)));
      if (ran.length === 0) return all;
      const rest = { ...all };
      for (const id of ran) delete rest[id];
      return rest;
    });
  }, [connections]);

  const markPending = (id: string, on: boolean) => setPending((p) => toggled(p, id, on));
  const markStarting = (id: string, on: boolean) => setStarting((p) => toggled(p, id, on));
  const markStopping = (id: string, on: boolean) => setStopping((p) => toggled(p, id, on));
  const setFailure = (id: string, message: string | null) =>
    setFailures(({ [id]: _old, ...rest }) => (message === null ? rest : { ...rest, [id]: message }));

  const label = (f: ForwardView) => forwardLabel(t, f);

  const stateOf = (f: ForwardView): RowState => {
    const conn = connections.find((x) => x.host_id === f.host_id);
    const running = runningForward(conn, f.id);
    const failed = forwardFailure(conn, f.id);
    return {
      running,
      starting: running === null && starting.has(f.id),
      failure: running === null ? (failures[f.id] ?? (failed ? errorMessage(t, failed) : null)) : null,
      busy: pending.has(f.id) || starting.has(f.id) || stopping.has(f.id),
      pending: pending.has(f.id),
    };
  };

  const setAutoStart = async (f: ForwardView, auto_start: boolean) => {
    markPending(f.id, true);
    putForwardRule({ ...f, auto_start }); // optimistic; rolled back below if the save fails
    try {
      putForwardRule(await api.forward_save(toInput(f, { auto_start })));
    } catch (err) {
      putForwardRule(f);
      toast(errorMessage(t, err), "error");
    } finally {
      markPending(f.id, false);
    }
  };

  const remove = async (f: ForwardView) => {
    const ok = await confirm({
      title: t("hosts.fwd.removeTitle", { rule: label(f) }),
      confirmLabel: t("btn.delete"),
      danger: true,
    });
    if (!ok) return;
    markPending(f.id, true);
    try {
      await api.forward_delete(f.id);
      dropForwardRule(f.id);
    } catch (err) {
      toast(errorMessage(t, err), "error");
    } finally {
      markPending(f.id, false);
    }
  };

  const start = async (f: ForwardView) => {
    markStarting(f.id, true);
    setFailure(f.id, null);
    try {
      await startForward(f.host_id, f.id);
    } catch (err) {
      setFailure(f.id, errorMessage(t, err));
    } finally {
      markStarting(f.id, false);
    }
  };

  const stop = async (f: ForwardView) => {
    markStopping(f.id, true);
    try {
      await stopForward(f.host_id, f.id);
    } catch (err) {
      toast(errorMessage(t, err), "error");
    } finally {
      markStopping(f.id, false);
    }
  };

  const toggle = (f: ForwardView, running: boolean) => void (running ? stop(f) : start(f));

  const copy = async (address: string) => {
    try {
      await writeClipboard(address);
      toast(t("terminal.fwd.copied", { addr: address }), "success");
    } catch {
      toast(t("clipboard.unavailable"), "error");
    }
  };

  const edit = (f: ForwardView) => setDialog({ forward: f });

  const move = (delta: number) => {
    if (order.length === 0) return;
    const index = order.findIndex((f) => f.id === selected?.id);
    const to = index < 0 ? (delta > 0 ? 0 : order.length - 1) : index + delta;
    const next = order[Math.max(0, Math.min(order.length - 1, to))];
    setSelectedId(next.id);
    requestAnimationFrame(() =>
      listRef.current?.querySelector(`[data-id="${CSS.escape(next.id)}"]`)?.scrollIntoView({ block: "nearest" }),
    );
  };

  const onKeyDown = (e: KeyboardEvent) => {
    if (e.target !== listRef.current) return;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      move(e.key === "ArrowDown" ? 1 : -1);
    } else if (e.key === "Enter" && selected && !isImeEvent(e)) {
      e.preventDefault();
      edit(selected);
    } else if (selected && (e.key === "Delete" || (isMac(platform) && e.metaKey && e.key === "Backspace"))) {
      e.preventDefault();
      if (!pending.has(selected.id)) void remove(selected);
    } else if (e.key === "Escape" && selected) {
      e.preventDefault();
      setSelectedId(null);
    }
  };

  const onContext = (e: MouseEvent, f: ForwardView) => {
    e.preventDefault();
    setSelectedId(f.id);
    setCtxId(f.id);
    rowMenu.openAt({ x: e.clientX, y: e.clientY });
  };
  const ctxForward = order.find((f) => f.id === ctxId);

  const menuEntries = (f: ForwardView): MenuEntry[] => {
    const { running, failure, busy, pending: saving } = stateOf(f);
    const local = running && running.kind !== "remote" ? running.address : null;
    return [
      {
        label: running ? t("terminal.fwd.stop") : failure ? t("btn.retry") : t("terminal.fwd.start"),
        icon: running ? "stop" : failure ? "arrow-clockwise" : "play",
        disabled: busy,
        onSelect: () => toggle(f, running !== null),
      },
      ...(local
        ? [{ label: t("terminal.fwd.copy", { addr: local }), icon: "copy", onSelect: () => void copy(local) }]
        : []),
      { label: t("btn.edit"), icon: "pencil-simple", disabled: saving, onSelect: () => edit(f) },
      { kind: "separator" },
      {
        label: t("hosts.fwd.autoStart"),
        icon: "plugs-connected",
        checked: f.auto_start,
        keepOpen: true,
        disabled: saving,
        onSelect: () => void setAutoStart(f, !f.auto_start),
      },
      { kind: "separator" },
      { label: t("btn.delete"), icon: "trash", danger: true, disabled: saving, onSelect: () => void remove(f) },
    ];
  };

  const title = t("sidebar.forwards");
  const addButton = (
    <Button
      variant="primary"
      icon="plus"
      disabled={!ready || hosts.length === 0}
      onClick={() => setDialog({ forward: null })}
    >
      {t("hosts.fwd.add")}
    </Button>
  );
  const dialogs = dialog && (
    <ForwardDialog
      hostId={dialog.forward?.host_id ?? null}
      defaultHostId={hostId}
      forward={dialog.forward}
      onClose={() => setDialog(null)}
      onSaved={(saved) => {
        putForwardRule(saved);
        setDialog(null);
      }}
    />
  );

  if (ready && count === 0 && !loadFailed) {
    return (
      <div className={s.page}>
        <PageHeader title={title} count={t("hosts.fwd.count", { n: 0 })} />
        <div className={s.emptyWrap}>
          <EmptyState
            icon="arrows-left-right"
            title={t("hosts.fwd.empty")}
            body={t("hosts.fwd.emptyBody")}
            actions={addButton}
          />
        </div>
        {dialogs}
      </div>
    );
  }

  return (
    <div className={s.page} onKeyDown={onKeyDown}>
      <PageHeader title={title} count={ready ? t("hosts.fwd.count", { n: count }) : undefined}>
        {addButton}
      </PageHeader>
      <div className={s.body}>
        {ready && count > 0 && (
          <div className={cx(layoutStyles.tableHead, s.cols)}>
            <span className={s.headName}>{t("hosts.col.name")}</span>
            <span className={s.headStatus}>{t("hosts.fwd.col.status")}</span>
            <span />
          </div>
        )}
        {/* The focus stays on the list; the active option tells a screen reader which rule is selected. */}
        <div
          ref={listRef}
          className={s.list}
          tabIndex={0}
          role="listbox"
          aria-label={title}
          aria-activedescendant={selected ? optionId + selected.id : undefined}
          onMouseDown={(e) => {
            // A press on a row selects it and leaves the keys to the list, as in the hosts list.
            if (e.button !== 0 || (e.target as Element).closest("button, a, input, textarea, select")) return;
            e.preventDefault();
            listRef.current?.focus({ preventScroll: true });
          }}
          onClick={(e) => {
            if (!(e.target as Element).closest('[role="option"]')) setSelectedId(null);
          }}
        >
          {loadFailed && (
            <ErrorText icon="warning-circle" className={s.loadFailed}>
              {t("hosts.fwd.loadFailed")}
            </ErrorText>
          )}
          {sections.map(({ host, forwards }) => (
            <div
              key={host.id}
              ref={host.id === hostId ? focused : undefined}
              role="group"
              aria-label={`${host.name}, ${hostTarget(host)}`}
              className={s.hostGroup}
            >
              <HostRow host={host} connected={connections.some((c) => c.host_id === host.id)} />
              {forwards.map((f) => {
                const state = stateOf(f);
                return (
                  <ForwardRow
                    key={f.id}
                    id={optionId + f.id}
                    forward={f}
                    state={state}
                    selected={f.id === selected?.id}
                    onSelect={() => setSelectedId(f.id)}
                    onEdit={() => edit(f)}
                    onRemove={() => void remove(f)}
                    onToggle={() => toggle(f, state.running !== null)}
                    onCopy={(address) => void copy(address)}
                    onContext={(e) => onContext(e, f)}
                  />
                );
              })}
            </div>
          ))}
        </div>
      </div>
      {rowMenu.anchor && ctxForward && (
        <Menu anchor={rowMenu.anchor} onClose={rowMenu.close} entries={menuEntries(ctxForward)} />
      )}
      {dialogs}
    </div>
  );
}

const hostTarget = (host: HostView) => (host.username ? `${host.username}@` : "") + hostPort(host.address, host.port);

/**
 * Hidden from a screen reader, which hears the name and address as the group's label: a listbox's
 * group holds only options.
 */
function HostRow({ host, connected }: { host: HostView; connected: boolean }) {
  return (
    <div className={s.hostRow} aria-hidden>
      <OsIcon os={host.os} badge={connected ? "var(--green)" : "var(--fg3)"} />
      <span className={s.hostName}>{host.name}</span>
      <span className={s.hostTarget}>{hostTarget(host)}</span>
    </div>
  );
}

function kindName(t: ReturnType<typeof useT>, f: ForwardView): string {
  if (f.kind === "dynamic") return t("terminal.fwd.socks");
  return t(f.kind === "remote" ? "hosts.fwd.kindName.remote" : "hosts.fwd.kindName.local");
}

/** `socks` names a dynamic rule as a SOCKS proxy; off where the type is said beside it. */
function RuleText({ forward: f, bind, socks }: { forward: ForwardView; bind: string; socks: boolean }) {
  const t = useT();
  return (
    <>
      {f.kind === "remote" ? t("terminal.fwd.onServer", { addr: bind }) : bind}
      {f.kind === "dynamic" ? (
        socks && <span className={s.arrow}>{t("terminal.fwd.socks")}</span>
      ) : (
        <>
          <span className={s.arrow}>→</span>
          {forwardDest(t, f)}
        </>
      )}
    </>
  );
}

function ForwardRow({
  id,
  forward: f,
  state,
  selected,
  onSelect,
  onEdit,
  onRemove,
  onToggle,
  onCopy,
  onContext,
}: {
  id: string;
  forward: ForwardView;
  state: RowState;
  selected: boolean;
  onSelect(): void;
  onEdit(): void;
  onRemove(): void;
  onToggle(): void;
  onCopy(address: string): void;
  onContext(e: MouseEvent): void;
}) {
  const t = useT();
  const { running, starting, failure, busy, pending } = state;
  const rule = forwardRule(t, f);
  const bind = hostPort(f.bind_address, f.bind_port || t("hosts.fwd.autoPort"));
  // A narrow list keeps only the status dot, and this says what it means.
  const statusTitle = starting
    ? t("terminal.fwd.starting")
    : running
      ? running.kind === "remote"
        ? t("terminal.fwd.onServer", { addr: running.address })
        : running.address
      : (failure ?? t("hosts.fwd.stopped"));
  return (
    <div
      id={id}
      role="option"
      aria-selected={selected}
      data-id={f.id}
      className={cx(s.row, s.cols, selected && s.rowSel)}
      onClick={onSelect}
      onDoubleClick={onEdit}
      onContextMenu={onContext}
    >
      {/* Two lines on every row: the name over the rule, or without a name the rule over its type. */}
      <span className={s.nameCell}>
        {f.name ? (
          <span className={s.titles}>
            <span className={s.name} title={f.name}>
              {f.name}
            </span>
            <span className={s.rule} title={rule}>
              <RuleText forward={f} bind={bind} socks />
            </span>
          </span>
        ) : (
          <span className={s.titles}>
            <span className={s.name} title={rule}>
              <RuleText forward={f} bind={bind} socks={false} />
            </span>
            <span className={s.kind}>{kindName(t, f)}</span>
          </span>
        )}
      </span>
      <span className={s.status} title={statusTitle} onDoubleClick={keepClick}>
        {starting ? (
          <>
            <Spinner size={12} />
            <span className={s.statusText} role="status">
              {t("terminal.fwd.starting")}
            </span>
          </>
        ) : running ? (
          <>
            <StatusDot color="var(--green)" />
            <RunningAddress running={running} onCopy={onCopy} />
          </>
        ) : failure ? (
          <>
            <StatusDot color="var(--red)" />
            <span className={cx(s.statusText, s.error)} title={failure}>
              {failure}
            </span>
          </>
        ) : (
          <>
            <StatusDot color="var(--fg3)" />
            <span className={s.statusText}>{t("hosts.fwd.stopped")}</span>
          </>
        )}
      </span>
      <span className={s.actions} onDoubleClick={keepClick}>
        {/* As Connect on the hosts list, Start and Stop show with the row's other actions; a failed rule keeps Retry out. */}
        <Button
          size="xs"
          variant={running ? undefined : "primary"}
          className={cx(s.toggle, (running || !failure) && s.reveal)}
          disabled={busy}
          onClick={onToggle}
        >
          {running ? t("terminal.fwd.stop") : failure ? t("btn.retry") : t("terminal.fwd.start")}
        </Button>
        <IconButton
          icon="pencil-simple"
          label={t("btn.edit")}
          className={s.reveal}
          disabled={pending}
          onClick={onEdit}
        />
        <IconButton
          icon="trash"
          label={t("btn.delete")}
          danger
          className={s.reveal}
          disabled={pending}
          onClick={onRemove}
        />
      </span>
    </div>
  );
}

/**
 * An edit to a forward's rule applies at its next start. A remote forward's address is on the server,
 * where nothing here connects to it.
 */
function RunningAddress({
  running: { kind, address },
  onCopy,
}: {
  running: RunningForwardView;
  onCopy(address: string): void;
}) {
  const t = useT();
  if (kind === "remote")
    return <span className={s.serverAddress}>{t("terminal.fwd.onServer", { addr: address })}</span>;
  return (
    <button
      type="button"
      className={s.address}
      title={t("terminal.fwd.copy", { addr: address })}
      onClick={() => onCopy(address)}
    >
      {address}
    </button>
  );
}
