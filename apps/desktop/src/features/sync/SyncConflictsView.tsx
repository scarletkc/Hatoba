import { useEffect, useState } from "react";
import { Button, Icon, PageHeader, StatusLine, StatusTile, toast } from "@hatoba/ui";
import { useVaultData } from "@/app/data";
import { errorMessage } from "@/app/errors";
import { formatRelative, useT, type MessageKey } from "@/i18n";
import { api } from "@/ipc/api";
import type {
  AiEffort,
  AiProtocol,
  AuthKind,
  ConflictFieldName,
  ConflictValue,
  ConflictView,
  CursorChoice,
  ForwardKind,
  ProxyKind,
  RightClick,
  SearchKind,
  SerialFlowControl,
  SerialParity,
  ThemeChoice,
} from "@/ipc/types";
import { AUTO_COMPACT_LIMIT_AUTO } from "@/lib/ai/meter";
import { SERIAL_ICON, TELNET_ICON } from "@/lib/OsIcon";
import { cx } from "@/lib/cx";
import { schemeFor } from "@/session/schemes";
import { formatTokenCount } from "@/features/settings/aiLogic";
import { KIND_LABEL } from "@/features/settings/proxyLogic";
import { refreshSyncStatus, type T } from "./syncUtils";
import s from "./Sync.module.css";

const TYPE_ICON: Record<ConflictView["item_type"], string> = {
  host: "hard-drives",
  telnet_host: TELNET_ICON,
  serial_host: SERIAL_ICON,
  key: "key",
  group: "folder-simple",
  known_host: "fingerprint",
  forward: "arrows-left-right",
  snippet: "brackets-curly",
  proxy: "globe",
  settings: "gear",
  ai_provider: "sparkle",
  search_provider: "magnifying-glass",
  ai_conversation: "chat-circle-text",
  ai_message: "chat-text",
  skill: "book-open",
  ai_memory: "brain",
  skill_file: "file-text",
  mcp_server: "plugs",
};

/** A label that says too little by itself follows the name of its settings section. */
const FIELD_LABEL: Record<ConflictFieldName, MessageKey | [section: MessageKey, label: MessageKey]> = {
  state: "sync.field.state",
  name: "sync.field.name",
  address: "sync.field.address",
  port: "sync.field.port",
  username: "sync.field.username",
  password: "hosts.f.password",
  auth: "sync.field.auth",
  key: "sync.field.key",
  jump_host: "sync.field.jump_host",
  proxy: "sync.field.proxy",
  group: "sync.field.group",
  tags: "sync.field.tags",
  favorite: "sync.field.favorite",
  note: "sync.field.note",
  ai_notes: "sync.field.ai_notes",
  env: "sync.field.env",
  baud_rate: "sync.field.baud_rate",
  data_bits: "sync.field.data_bits",
  parity: "sync.field.parity",
  stop_bits: "sync.field.stop_bits",
  flow_control: "sync.field.flow_control",
  fingerprint: "sync.field.fingerprint",
  host: "hosts.fwd.f.host",
  forward_kind: "hosts.fwd.f.kind",
  local_address: "hosts.fwd.f.local",
  server_address: "hosts.fwd.f.server",
  destination: "hosts.fwd.f.dest",
  auto_start: "hosts.fwd.autoStart",
  command: "sync.field.command",
  proxy_kind: "settings.proxy.f.kind",
  base_url: "aiSettings.f.baseUrl",
  protocol: "aiSettings.f.protocol",
  api_key: "aiSettings.f.apiKey",
  auth_header: "aiSettings.f.authHeader",
  models: "aiSettings.models",
  chatgpt_account: "aiSettings.chatgpt.account",
  instance_url: "aiSettings.search.baseUrl",
  title: "sync.field.title",
  pinned: "sync.field.pinned",
  effort: "ai.effort",
  description: "sync.field.description",
  enabled: "sync.field.enabled",
  path: "sync.field.path",
  content: "sync.field.content",
  transport: "aiSettings.mcp.f.transport",
  arguments: "aiSettings.mcp.f.args",
  url: "aiSettings.mcp.f.url",
  headers: "aiSettings.mcp.f.headers",
  always_ask: "sync.field.always_ask",
  scope: "aiSettings.memory.f.scope",
  font_family: "sync.field.font_family",
  font_size: "settings.term.size",
  terminal_colors: "settings.termColors",
  dark_scheme: ["settings.termColors", "settings.termColors.forDark"],
  light_scheme: ["settings.termColors", "settings.termColors.forLight"],
  cursor_style: "settings.term.cursor",
  scrollback: "settings.term.scrollback",
  right_click: "settings.rightClick",
  confirm_multiline_paste: "settings.confirmPaste",
  suggest_commands: "settings.suggestCommands",
  default_model: "aiSettings.default.row",
  default_effort: "aiSettings.default.effort",
  quick_model: "aiSettings.quick",
  search_provider: "aiSettings.search.row",
  builtin_skill: "aiSettings.skills.builtin.title",
  custom_instructions: "aiSettings.instructions",
  send_terminal_screen: ["aiSettings.screen", "aiSettings.screen.row"],
  judge_model: "aiSettings.judge.row",
  memory: "aiSettings.memory.row",
  ai_text_size: ["settings.aiPanel", "settings.aiText"],
  auto_compact_limit: "aiSettings.context.limit",
  other: "sync.field.other",
};

const MONO_FIELDS = new Set<ConflictFieldName>([
  "name",
  "address",
  "port",
  "username",
  "key",
  "fingerprint",
  "local_address",
  "server_address",
  "destination",
  "base_url",
  "instance_url",
  "path",
  "env",
  "command",
  "arguments",
  "url",
  "headers",
]);

const SEARCH_NAMES = {
  brave: "aiSettings.search.brave",
  tavily: "aiSettings.search.tavily",
  searxng: "aiSettings.search.searxng",
} satisfies Record<SearchKind, MessageKey>;

const EFFORT_NAMES = {
  default: "ai.effort.default",
  low: "ai.effort.low",
  medium: "ai.effort.medium",
  high: "ai.effort.high",
  xhigh: "ai.effort.xhigh",
  max: "ai.effort.max",
} satisfies Record<AiEffort | "default", MessageKey>;

const CHOICE_NAMES: Partial<Record<ConflictFieldName, Record<string, MessageKey>>> = {
  state: { modified: "sync.state.modified", deleted: "sync.state.deleted" },
  auth: {
    password: "hosts.auth.password",
    key: "hosts.auth.key",
    agent: "hosts.auth.agent",
    ask: "hosts.auth.ask",
  } satisfies Record<AuthKind, MessageKey>,
  proxy: { device_default: "hosts.f.proxyDefault", direct: "hosts.f.proxyDirect" },
  parity: {
    none: "hosts.f.parity.none",
    odd: "hosts.f.parity.odd",
    even: "hosts.f.parity.even",
  } satisfies Record<SerialParity, MessageKey>,
  flow_control: {
    none: "hosts.f.flowControl.none",
    hardware: "hosts.f.flowControl.hardware",
    software: "hosts.f.flowControl.software",
  } satisfies Record<SerialFlowControl, MessageKey>,
  forward_kind: {
    local: "hosts.fwd.kind.local",
    remote: "hosts.fwd.kind.remote",
    dynamic: "hosts.fwd.kind.dynamic",
  } satisfies Record<ForwardKind, MessageKey>,
  protocol: {
    chat_completions: "aiSettings.protocol.chat_completions",
    responses: "aiSettings.protocol.responses",
    anthropic: "aiSettings.protocol.anthropic",
    system_one: "aiSettings.protocol.system_one",
  } satisfies Record<AiProtocol, MessageKey>,
  effort: EFFORT_NAMES,
  default_effort: EFFORT_NAMES,
  quick_model: { conversation: "aiSettings.quick.same" },
  transport: { stdio: "aiSettings.mcp.transport.stdio", http: "aiSettings.mcp.transport.http" },
  scope: { global: "aiSettings.memory.scope.global" },
  terminal_colors: {
    dark: "settings.termColors.dark",
    light: "settings.termColors.light",
    system: "settings.termColors.follow",
  } satisfies Record<ThemeChoice, MessageKey>,
  cursor_style: {
    block: "settings.term.cursor.block",
    bar: "settings.term.cursor.bar",
    underline: "settings.term.cursor.underline",
  } satisfies Record<CursorChoice, MessageKey>,
  right_click: {
    copy_paste: "settings.rightClick.copyPaste",
    menu: "settings.rightClick.menu",
    device_default: "sync.value.systemDefault",
  } satisfies Record<RightClick | "device_default", MessageKey>,
  search_provider: { ...SEARCH_NAMES, native: "aiSettings.search.native", none: "aiSettings.search.none" },
};

function fieldLabel(t: T, field: ConflictFieldName): string {
  const label = FIELD_LABEL[field];
  return typeof label === "string" ? t(label) : label.map((key) => t(key)).join(" · ");
}

function choiceName(t: T, field: ConflictFieldName, value: string): string {
  switch (field) {
    case "proxy_kind":
      return KIND_LABEL[value as ProxyKind];
    case "dark_scheme":
      return schemeFor("dark", value).name;
    case "light_scheme":
      return schemeFor("light", value).name;
    case "auto_compact_limit":
      return value === "auto"
        ? t("aiSettings.context.auto", { size: formatTokenCount(AUTO_COMPACT_LIMIT_AUTO) })
        : formatTokenCount(Number(value));
  }
  const name = CHOICE_NAMES[field]?.[value];
  return name ? t(name) : value;
}

function itemName(t: T, c: ConflictView): string {
  if (c.item_type === "settings") return t("sync.type.settings");
  if (c.item_type === "search_provider") return choiceName(t, "search_provider", c.item_name);
  return c.item_name;
}

function describe(t: T, c: ConflictView): string {
  const type = t(`sync.type.${c.item_type}` as MessageKey);
  if (c.remote_deleted && !c.local_deleted) return t("sync.cf.desc.remoteDeleted", { type });
  if (c.local_deleted && !c.remote_deleted) return t("sync.cf.desc.localDeleted", { type });
  if (c.resolution === "kept_both") return t("sync.cf.desc.keptBoth", { type });
  return t("sync.cf.desc.both", { type });
}

interface Shown {
  text: string;
  dim: boolean;
}

function shown(t: T, field: ConflictFieldName, value: ConflictValue | null, deleted: boolean): Shown {
  if (!value) return { text: deleted ? "—" : t("sync.cf.none"), dim: true };
  switch (value.kind) {
    case "deleted":
      return { text: t("sync.state.deleted"), dim: true };
    case "flag":
      return { text: t(value.value ? "sync.value.true" : "sync.value.false"), dim: false };
    case "choice":
      return { text: choiceName(t, field, value.value), dim: false };
    case "text":
      return { text: value.value, dim: false };
  }
}

function FieldRow({ c, field }: { c: ConflictView; field: ConflictView["fields"][number] }) {
  const t = useT();
  const cell = (v: Shown) => cx(s.diffValue, MONO_FIELDS.has(field.field) && s.mono, v.dim && s.dim, "selectable");
  const local = shown(t, field.field, field.local, c.local_deleted);
  const remote = shown(t, field.field, field.remote, c.remote_deleted);
  return (
    <div className={s.diffRow}>
      <span className={s.diffLabel}>
        <span className={s.diffDot} />
        {fieldLabel(t, field.field)}
      </span>
      {/* A row comes only for a difference, so two sides that read the same differ in what they don't show. */}
      {local.text === remote.text ? (
        <span className={cx(s.diffValue, s.diffUnseen, s.dim)}>{t("sync.cf.unseen")}</span>
      ) : (
        <>
          <span className={cell(local)}>{local.text}</span>
          <span className={cell(remote)}>{remote.text}</span>
        </>
      )}
    </div>
  );
}

function ConflictCard({
  c,
  busy,
  onResolve,
}: {
  c: ConflictView;
  busy: "keep" | "restore" | null;
  onResolve: (action: "keep" | "restore") => void;
}) {
  const t = useT();
  const when = (ms: number | null) => (ms ? ` · ${formatRelative(t.locale, ms)}` : "");
  const name = itemName(t, c);

  return (
    <section className={s.conflict} aria-label={name}>
      <div className={s.conflictHead}>
        <Icon name={TYPE_ICON[c.item_type] ?? "circle"} className={s.conflictIcon} />
        <span className={s.conflictName}>{name}</span>
        <span className={s.conflictDesc}>{describe(t, c)}</span>
      </div>
      <div className={s.diff}>
        <span />
        <span className={s.diffHead}>
          {t("sync.cf.local")}
          {when(c.local_updated_at)}
        </span>
        <span className={s.diffHead}>
          {t("sync.cf.cloud")}
          {when(c.remote_updated_at)}
        </span>
        {c.fields.map((field) => (
          <FieldRow key={field.field} c={c} field={field} />
        ))}
      </div>
      <div className={s.conflictFoot}>
        <StatusLine tone="success" className={s.result}>
          {t(`sync.cf.result.${c.resolution}` as MessageKey)}
        </StatusLine>
        <Button size="sm" busy={busy === "keep"} disabled={busy !== null} onClick={() => onResolve("keep")}>
          {t("sync.cf.keep")}
        </Button>
        <Button size="sm" busy={busy === "restore"} disabled={busy !== null} onClick={() => onResolve("restore")}>
          {t("sync.cf.restore")}
        </Button>
      </div>
    </section>
  );
}

/** Sync was not interrupted, so each card offers to keep the result or restore the version that lost. */
export function SyncConflictsView({ onClose }: { onClose: () => void }) {
  const t = useT();
  const [list, setList] = useState<ConflictView[] | null>(null);
  const [busy, setBusy] = useState<{ id: number; action: "keep" | "restore" } | null>(null);

  useEffect(() => {
    let live = true;
    api
      .sync_conflicts()
      .then((l) => live && setList(l))
      .catch((e) => {
        toast(errorMessage(t, e), "error");
        if (live) setList([]);
      });
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const resolve = async (c: ConflictView, action: "keep" | "restore") => {
    setBusy({ id: c.id, action });
    try {
      await api.sync_conflict_resolve(c.id, action);
      const rest = (list ?? []).filter((x) => x.id !== c.id);
      setList(rest);
      await refreshSyncStatus();
      if (action === "restore") await useVaultData.getState().reload();
      if (rest.length === 0) onClose();
    } catch (e) {
      toast(errorMessage(t, e), "error");
    } finally {
      setBusy(null);
    }
  };

  return (
    <div className={s.page}>
      <PageHeader title={t("sidebar.sync")}>
        <Button onClick={onClose}>{t("btn.later")}</Button>
      </PageHeader>
      <div className={s.scroll}>
        <div className={cx(s.column, s.columnTight)}>
          <div className={s.header}>
            <StatusTile icon="warning-circle" color="var(--orange)" />
            <div className={s.headerText}>
              <div className={s.title}>{t("sync.cf.title", { n: list?.length ?? 0 })}</div>
              <div className={s.sub}>{t("sync.cf.sub")}</div>
            </div>
          </div>

          {list?.length === 0 && <div className={s.empty}>{t("sync.cf.empty")}</div>}
          {list?.map((c) => (
            <ConflictCard
              key={c.id}
              c={c}
              busy={busy?.id === c.id ? busy.action : null}
              onResolve={(action) => void resolve(c, action)}
            />
          ))}
        </div>
      </div>
    </div>
  );
}
