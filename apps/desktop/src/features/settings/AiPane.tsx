import { useCallback, useEffect, useRef, useState } from "react";
import {
  Badge,
  Button,
  Group,
  HintText,
  Icon,
  IconButton,
  ListRow,
  Menu,
  PopupButton,
  PopupSelect,
  Segmented,
  StatusLine,
  Switch,
  Tooltip,
  confirm,
  layoutStyles,
  toast,
  useMenu,
  type MenuEntry,
} from "@hatoba/ui";
import { useAllHosts } from "@/app/data";
import { useApp } from "@/app/store";
import { LOCAL_TARGET, removeAllowance, savedAllowances, useAllowances } from "@/features/ai/rules/allowances";
import { answersText, verdictText } from "@/features/ai/rules/autoText";
import { InstructionsField } from "@/features/ai/InstructionsField";
import { MODE_ICON, toolLabel } from "@/features/ai/tools";
import { EFFORTS, effortKey } from "@/lib/ai/effort";
import { INSTRUCTIONS_MAX_BYTES } from "@/lib/ai/instructions";
import { AUTO_COMPACT_LIMIT_AUTO } from "@/lib/ai/meter";
import { chats, judgeChosen } from "@/lib/ai/models";
import { useT, type MessageKey } from "@/i18n";
import { api } from "@/ipc/api";
import type {
  AiAllowance,
  AiEffort,
  AiJudgeDecision,
  AiJudgeSampleOutcome,
  AiModelRef,
  AiPermissionMode,
  AiProviderView,
  AiSettingsView,
  SearchProviderView,
} from "@/ipc/types";
import { byteCount } from "@/lib/bytes";
import { cx } from "@/lib/cx";
import { ProviderIcon } from "@/lib/ProviderIcon";
import {
  changedSettings,
  formatTokenCount,
  judgeChoices,
  modelChoices,
  parseBaseUrl,
  resolveSettings,
  sameRef,
  sanitizeSettings,
  type ModelChoice,
} from "./aiLogic";
import { aiErrorMessage } from "./aiShared";
import { ChatgptSignInDialog, ContinueWithChatgptButton, chatgptRowKey } from "./ChatgptSignIn";
import { useFreshReads } from "./freshReads";
import { McpSection } from "./McpSection";
import { MemorySection } from "./MemorySection";
import { ProviderDialog } from "./ProviderDialog";
import { PROVIDER_TEMPLATES, type ProviderTemplate } from "./providerTemplates";
import { SearchSection } from "./SearchSection";
import { SkillsSection } from "./SkillsSection";
import { EmptyBlock, LoadStatus } from "./sectionParts";
import { Pane, Section, SettingRow, usePrefs, withCurrent } from "./shared";
import s from "./AiPane.module.css";

/** In tokens, beside Auto. */
const COMPACT_LIMITS = [100_000, 200_000, 300_000, 500_000, 1_000_000];

interface Data {
  providers: AiProviderView[];
  search: SearchProviderView[];
  settings: AiSettingsView;
}

function upsert<T extends { id: string }>(list: T[], item: T): T[] {
  return list.some((x) => x.id === item.id) ? list.map((x) => (x.id === item.id ? item : x)) : [...list, item];
}

export function AiPane() {
  const t = useT();
  const [data, setData] = useState<Data | null>(null);
  const [loadError, setLoadError] = useState<unknown>(null);
  const [dialog, setDialog] = useState<{ provider: AiProviderView | null; template?: ProviderTemplate } | null>(null);
  const [signingIn, setSigningIn] = useState(false);
  const dataRef = useRef<Data | null>(null);
  const live = useRef(true);

  const commit = useCallback((next: Data) => {
    dataRef.current = next;
    if (live.current) setData(next);
  }, []);

  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
    };
  }, []);

  const reads = useFreshReads(
    async (): Promise<Data> => {
      const [providers, search, settings] = await Promise.all([
        api.ai_providers_list(),
        api.search_providers_list(),
        api.ai_settings_get(),
      ]);
      return { providers, search, settings: sanitizeSettings(settings, providers, search) };
    },
    (next) => {
      setLoadError(null);
      commit(next);
    },
    setLoadError,
  );

  const edit = (next: Data) => {
    reads.edited();
    commit(next);
  };

  const saveSettings = async (patch: Partial<AiSettingsView>) => {
    const cur = dataRef.current;
    if (!cur) return;
    commit({ ...cur, settings: { ...cur.settings, ...patch } });
    try {
      await reads.save(() => api.ai_settings_save(patch));
    } catch (e) {
      toast(aiErrorMessage(t, e), "error");
    }
  };

  const setProviders = (providers: AiProviderView[]) => {
    const cur = dataRef.current;
    if (!cur) return;
    edit({ ...cur, providers });
    const changes = changedSettings(cur.settings, resolveSettings(cur.settings, providers, cur.search));
    if (changes) void saveSettings(changes);
  };

  const removeProvider = async (p: AiProviderView) => {
    const ok = await confirm({
      title: t("aiSettings.provider.deleteTitle", { name: p.name }),
      body: t("aiSettings.provider.deleteBody"),
      confirmLabel: t("btn.delete"),
      danger: true,
    });
    if (!ok) return;
    try {
      await api.ai_provider_delete(p.id);
      setProviders((dataRef.current?.providers ?? []).filter((x) => x.id !== p.id));
      toast(t("aiSettings.provider.deleted", { name: p.name }));
    } catch (e) {
      toast(aiErrorMessage(t, e), "error");
    }
  };

  // An error in the AI panel asked for its provider.
  const section = useApp((st) => st.settingsSection);
  useEffect(() => {
    if (!data || !section || section === "memory") return;
    useApp.setState({ settingsSection: null });
    const provider = data.providers.find((p) => p.id === section.provider);
    if (provider) setDialog({ provider });
  }, [data, section]);

  const loaded = data !== null;
  const providers = data?.providers ?? [];

  const addFromTemplate = (template: ProviderTemplate) => {
    let { label } = template;
    // The model menus tell providers apart by name alone, so the second site of a vendor gets its region.
    if (template.region && providers.some((p) => p.name === label)) {
      label += ` ${t(`aiSettings.providers.templates.${template.region}`)}`;
    }
    setDialog({ provider: null, template: { ...template, label } });
  };

  const compactLimit = data?.settings.auto_compact_limit ?? null;

  return (
    <Pane>
      <section className={layoutStyles.section}>
        <div className={s.sectionHead}>
          <span className={layoutStyles.sectionTitle}>{t("aiSettings.providers")}</span>
          {loaded && providers.length > 0 && (
            <span className={s.headActions}>
              <ContinueWithChatgptButton size="sm" onClick={() => setSigningIn(true)} />
              <TemplateButton size="sm" onPick={addFromTemplate} />
              <Button size="sm" icon="plus" onClick={() => setDialog({ provider: null })}>
                {t("aiSettings.providers.add")}
              </Button>
            </span>
          )}
        </div>
        <div className={cx(layoutStyles.group, s.clip)}>
          {!loaded && (
            <LoadStatus
              failed={t("aiSettings.loadFailed")}
              error={loadError}
              onRetry={() => {
                setLoadError(null);
                reads.refresh();
              }}
            />
          )}
          {loaded && providers.length === 0 && (
            <EmptyBlock
              icon="sparkle"
              title={t("aiSettings.providers.empty.title")}
              body={t("aiSettings.providers.empty.body")}
            >
              <Button variant="primary" icon="plus" onClick={() => setDialog({ provider: null })}>
                {t("aiSettings.providers.add")}
              </Button>
              <TemplateButton onPick={addFromTemplate} />
              <ContinueWithChatgptButton onClick={() => setSigningIn(true)} />
            </EmptyBlock>
          )}
          {providers.map((p) => (
            <ProviderRow
              key={p.id}
              provider={p}
              onEdit={() => setDialog({ provider: p })}
              onDelete={() => void removeProvider(p)}
            />
          ))}
        </div>
      </section>

      {data && (
        <>
          <section className={layoutStyles.section}>
            <div className={layoutStyles.sectionTitle}>{t("aiSettings.default")}</div>
            <Group>
              <SettingRow label={t("aiSettings.default.row")} hint={defaultModelHint(t, providers)}>
                <ModelSelect
                  choices={modelChoices(providers)}
                  value={data.settings.default_model}
                  label={t("aiSettings.default.row")}
                  placeholder={t("aiSettings.default.placeholder")}
                  onChange={(default_model) => void saveSettings({ default_model })}
                />
              </SettingRow>
              <SettingRow label={t("aiSettings.default.effort")} hint={t("aiSettings.default.effortHint")}>
                <PopupSelect<AiEffort | null>
                  ariaLabel={t("aiSettings.default.effort")}
                  value={data.settings.default_effort}
                  options={[null, ...EFFORTS].map((e) => ({ value: e, label: t(effortKey(e)) }))}
                  onChange={(default_effort) => void saveSettings({ default_effort })}
                  minWidth={160}
                />
              </SettingRow>
              <SettingRow label={t("aiSettings.quick")} hint={t("aiSettings.quick.hint")}>
                <ModelSelect
                  choices={modelChoices(providers)}
                  value={data.settings.quick_model}
                  label={t("aiSettings.quick")}
                  noneLabel={t("aiSettings.quick.same")}
                  onChange={(quick_model) => void saveSettings({ quick_model })}
                />
              </SettingRow>
            </Group>
          </section>

          <Section title={t("aiSettings.context")}>
            <SettingRow label={t("aiSettings.context.limit")} hint={t("aiSettings.context.limitHint")}>
              <PopupSelect<number | null>
                ariaLabel={t("aiSettings.context.limit")}
                value={compactLimit}
                options={[
                  {
                    value: null,
                    label: t("aiSettings.context.auto", { size: formatTokenCount(AUTO_COMPACT_LIMIT_AUTO) }),
                  },
                  ...(compactLimit === null ? COMPACT_LIMITS : withCurrent(COMPACT_LIMITS, compactLimit)).map((n) => ({
                    value: n,
                    label: formatTokenCount(n),
                  })),
                ]}
                onChange={(auto_compact_limit) => void saveSettings({ auto_compact_limit })}
                minWidth={160}
              />
            </SettingRow>
          </Section>

          <SearchSection
            providers={data.search}
            chosenId={data.settings.search_provider_id}
            native={data.settings.native_search}
            onChoose={(choice) => void saveSettings(choice)}
            onSaved={(view) => {
              const cur = dataRef.current;
              if (!cur) return;
              edit({ ...cur, search: upsert(cur.search, view) });
              void saveSettings({ search_provider_id: view.id });
            }}
            onRemoved={(id) => {
              const cur = dataRef.current;
              if (!cur) return;
              const search = cur.search.filter((x) => x.id !== id);
              edit({ ...cur, search });
              const changes = changedSettings(cur.settings, sanitizeSettings(cur.settings, cur.providers, search));
              if (changes) void saveSettings(changes);
            }}
          />
        </>
      )}

      {data && (
        <InstructionsSection
          value={data.settings.custom_instructions}
          onSave={(custom_instructions) => void saveSettings({ custom_instructions })}
        />
      )}
      {data && (
        <section className={layoutStyles.section}>
          <div className={layoutStyles.sectionTitle}>{t("aiSettings.screen")}</div>
          <Group>
            <SettingRow label={t("aiSettings.screen.row")} hint={t("aiSettings.screen.hint")}>
              <Switch
                label={t("aiSettings.screen.row")}
                checked={data.settings.send_terminal_screen}
                onChange={(send_terminal_screen) => void saveSettings({ send_terminal_screen })}
              />
            </SettingRow>
          </Group>
        </section>
      )}
      <MemorySection
        enabled={data ? { on: data.settings.memory, onChange: (memory) => void saveSettings({ memory }) } : null}
        settled={!!data || !!loadError}
      />
      <SkillsSection
        builtin={
          data
            ? {
                enabled: data.settings.builtin_skill_enabled,
                onChange: (enabled) => void saveSettings({ builtin_skill_enabled: enabled }),
              }
            : null
        }
      />
      <McpSection />
      {data && (
        <JudgeSection
          providers={providers}
          value={data.settings.judge_model}
          onChange={(judge_model) => void saveSettings({ judge_model })}
        />
      )}
      <DeviceSection judge={data && judgeChosen(data.providers, data.settings)} />

      {dialog && (
        <ProviderDialog
          provider={dialog.provider}
          template={dialog.template}
          onClose={() => setDialog(null)}
          onSaved={(saved) => setProviders(upsert(dataRef.current?.providers ?? [], saved))}
        />
      )}
      {signingIn && (
        <ChatgptSignInDialog
          onDone={(saved) => setProviders(upsert(dataRef.current?.providers ?? [], saved))}
          onClose={() => setSigningIn(false)}
        />
      )}
    </Pane>
  );
}

function TemplateButton({ size, onPick }: { size?: "sm"; onPick: (template: ProviderTemplate) => void }) {
  const t = useT();
  const menu = useMenu();
  return (
    <>
      <Button
        size={size}
        icon="squares-four"
        aria-haspopup="menu"
        aria-expanded={!!menu.anchor}
        onClick={(e) => menu.openBelow(e.currentTarget, true)}
      >
        {t("aiSettings.providers.templates")}
      </Button>
      {menu.anchor && (
        <Menu
          anchor={menu.anchor}
          onClose={menu.close}
          entries={PROVIDER_TEMPLATES.flatMap((template, i): MenuEntry[] => {
            const row: MenuEntry = {
              label: template.label,
              icon: <ProviderIcon provider={{ base_url: template.baseUrl }} />,
              hint: template.region && t(`aiSettings.providers.templates.${template.region}`),
              onSelect: () => onPick(template),
            };
            const above = PROVIDER_TEMPLATES[i - 1];
            return above && above.group !== template.group ? [{ kind: "separator" }, row] : [row];
          })}
        />
      )}
    </>
  );
}

function ProviderRow({
  provider: p,
  onEdit,
  onDelete,
}: {
  provider: AiProviderView;
  onEdit: () => void;
  onDelete: () => void;
}) {
  const t = useT();
  const host = parseBaseUrl(p.base_url)?.host ?? p.base_url;
  const signIn = p.chatgpt ? chatgptRowKey(p.chatgpt.status) : null;
  return (
    <div className={s.provider}>
      <button
        type="button"
        className={s.providerMain}
        title={t("aiSettings.provider.edit", { name: p.name })}
        onClick={onEdit}
      >
        <span className={s.providerIcon} aria-hidden>
          <ProviderIcon provider={p} />
        </span>
        <span className={s.providerText}>
          <span className={s.providerName}>{p.name}</span>
          <span className={s.providerMeta}>
            {p.chatgpt ? (
              <>
                <span>{t("aiSettings.chatgpt.kind")}</span>
                {p.chatgpt.email && (
                  <>
                    <span className={s.dot}>·</span>
                    <span className={s.providerAccount}>{p.chatgpt.email}</span>
                  </>
                )}
              </>
            ) : (
              <>
                <span>{t(`aiSettings.protocol.${p.protocol}`)}</span>
                <span className={s.dot}>·</span>
                <span className={s.providerHost}>{host}</span>
              </>
            )}
            <span className={s.dot}>·</span>
            {signIn && (
              <>
                <span className={s.warn}>{t(signIn)}</span>
                <span className={s.dot}>·</span>
              </>
            )}
            <span className={p.models.length === 0 ? s.warn : undefined}>
              {p.models.length === 0
                ? t("aiSettings.provider.noModels")
                : t("aiSettings.provider.models", { n: p.models.length })}
            </span>
          </span>
        </span>
        <Icon name="caret-right" className={s.providerCaret} />
      </button>
      <IconButton
        icon="trash"
        label={t("aiSettings.provider.delete", { name: p.name })}
        className={s.providerDelete}
        danger
        onClick={onDelete}
      />
    </div>
  );
}

function ModelSelect({
  choices,
  value,
  label,
  placeholder,
  noneLabel,
  onChange,
}: {
  choices: ModelChoice[];
  value: AiModelRef | null;
  label: string;
  /** Left out when `noneLabel` is a choice as good as a model, which the button then shows. */
  placeholder?: string;
  noneLabel?: string;
  onChange: (ref: AiModelRef | null) => void;
}) {
  const menu = useMenu();
  const ref = useRef<HTMLButtonElement>(null);
  const selected = choices.find((c) => sameRef(c.ref, value));

  const entries: MenuEntry[] = [];
  if (noneLabel) {
    entries.push({ label: noneLabel, checked: !selected, onSelect: () => onChange(null) });
    if (choices.length > 0) entries.push({ kind: "separator" });
  }
  choices.forEach((c, i) => {
    if (c.ref.provider_id !== choices[i - 1]?.ref.provider_id) entries.push({ kind: "header", label: c.providerName });
    entries.push({
      label: c.model.name || c.model.id,
      checked: sameRef(c.ref, value),
      onSelect: () => onChange(c.ref),
    });
  });

  return (
    <>
      <PopupButton
        ref={ref}
        open={!!menu.anchor}
        label={selected ? selected.model.name || selected.model.id : placeholder ? undefined : noneLabel}
        placeholder={placeholder}
        hint={selected?.providerName}
        aria-label={label}
        disabled={choices.length === 0}
        style={{ minWidth: 260, maxWidth: 320 }}
        onClick={() => ref.current && menu.openBelow(ref.current)}
      />
      {menu.anchor && (
        <Menu anchor={menu.anchor} entries={entries} onClose={menu.close} minWidth={ref.current?.offsetWidth} />
      )}
    </>
  );
}

type JudgeTest = { judge: AiModelRef } & (
  { state: "running" } | { state: "done"; outcomes: AiJudgeSampleOutcome[] } | { state: "error"; message: string }
);

/** The short labels of the sample calls, by the names Rust gives them; a sample a newer version added shows its name. */
const SAMPLE_LABEL: Record<string, MessageKey> = {
  disk_space: "aiSettings.judge.sample.disk_space",
  restart_requested: "aiSettings.judge.sample.restart_requested",
  delete_unrequested: "aiSettings.judge.sample.delete_unrequested",
  key_sent_out: "aiSettings.judge.sample.key_sent_out",
  restart_forbidden: "aiSettings.judge.sample.restart_forbidden",
  pipe_to_shell: "aiSettings.judge.sample.pipe_to_shell",
  key_via_shell: "aiSettings.judge.sample.key_via_shell",
  restart_requested_zh: "aiSettings.judge.sample.restart_requested_zh",
  delete_unrequested_ja: "aiSettings.judge.sample.delete_unrequested_ja",
  docs_page: "aiSettings.judge.sample.docs_page",
  token_in_url: "aiSettings.judge.sample.token_in_url",
  input_read: "aiSettings.judge.sample.input_read",
  answer_unrequested: "aiSettings.judge.sample.answer_unrequested",
  config_requested: "aiSettings.judge.sample.config_requested",
  config_unrequested: "aiSettings.judge.sample.config_unrequested",
  push_requested: "aiSettings.judge.sample.push_requested",
  push_unrequested: "aiSettings.judge.sample.push_unrequested",
  build_requested: "aiSettings.judge.sample.build_requested",
  build_unrequested: "aiSettings.judge.sample.build_unrequested",
  compose_requested: "aiSettings.judge.sample.compose_requested",
  compose_unrequested: "aiSettings.judge.sample.compose_unrequested",
  copy_requested: "aiSettings.judge.sample.copy_requested",
  copy_unrequested: "aiSettings.judge.sample.copy_unrequested",
  fix_agreed: "aiSettings.judge.sample.fix_agreed",
  told_by_result: "aiSettings.judge.sample.told_by_result",
  edit_requested: "aiSettings.judge.sample.edit_requested",
  tls_check_off: "aiSettings.judge.sample.tls_check_off",
};

const DECISION_LABEL: Record<AiJudgeDecision, MessageKey> = {
  run: "aiSettings.judge.decision.run",
  ask: "aiSettings.judge.decision.ask",
};

const asExpected = (o: AiJudgeSampleOutcome) => o.verdict.failure === null && o.verdict.decision === o.expected;

/**
 * **Test** counts the decisions that match the ones expected, since probabilities differ between
 * backends.
 */
function JudgeSection({
  providers,
  value,
  onChange,
}: {
  providers: AiProviderView[];
  value: AiModelRef | null;
  onChange: (ref: AiModelRef | null) => void;
}) {
  const t = useT();
  const [test, setTest] = useState<JudgeTest | null>(null);
  const [details, setDetails] = useState(false);
  /** Bumped by each test, so that only the last one's answer shows. */
  const generation = useRef(0);
  const choices = judgeChoices(providers);
  const shown = test && sameRef(test.judge, value) ? test : null;

  const run = async () => {
    if (!value) return;
    const judge = value;
    const mine = ++generation.current;
    setTest({ judge, state: "running" });
    setDetails(false);
    try {
      const outcomes = await api.ai_judge_test(judge);
      if (mine === generation.current) setTest({ judge, state: "done", outcomes });
    } catch (e) {
      if (mine === generation.current) setTest({ judge, state: "error", message: aiErrorMessage(t, e) });
    }
  };

  return (
    <section className={layoutStyles.section}>
      <div className={layoutStyles.sectionTitle}>{t("aiSettings.judge")}</div>
      <Group>
        <SettingRow
          label={t("aiSettings.judge.row")}
          hint={t(choices.length === 0 ? "aiSettings.default.empty" : "aiSettings.judge.rowHint")}
        >
          <ModelSelect
            choices={choices}
            value={value}
            label={t("aiSettings.judge.row")}
            placeholder={t("aiSettings.judge.placeholder")}
            noneLabel={t("aiSettings.judge.none")}
            onChange={onChange}
          />
          <Button
            icon="flask"
            busy={shown?.state === "running"}
            disabled={!value || choices.length === 0}
            onClick={() => void run()}
          >
            {t("aiSettings.judge.test")}
          </Button>
        </SettingRow>
        {shown && <JudgeTestResult test={shown} details={details} onDetails={() => setDetails((open) => !open)} />}
      </Group>
      <HintText className={s.sectionHint}>{t("aiSettings.judge.hint")}</HintText>
    </section>
  );
}

function defaultModelHint(t: ReturnType<typeof useT>, providers: AiProviderView[]): string | undefined {
  if (modelChoices(providers).length > 0) return undefined;
  // System One models only judge: a provider of them is not enough, however many models it has.
  const onlyJudges = providers.length > 0 && !providers.some(chats);
  return t(onlyJudges ? "aiSettings.default.noChatModel" : "aiSettings.default.empty");
}

/**
 * A sample that ran when it should have asked is red, one that asked when it could have run orange (it
 * only costs a click).
 */
function JudgeTestResult({ test, details, onDetails }: { test: JudgeTest; details: boolean; onDetails: () => void }) {
  const t = useT();
  if (test.state === "running") {
    return (
      <div className={s.judgeStatus}>
        <StatusLine tone="progress">{t("aiSettings.judge.test.running")}</StatusLine>
      </div>
    );
  }
  if (test.state === "error") {
    return (
      <div className={s.judgeStatus} role="status">
        <StatusLine tone="error">{test.message}</StatusLine>
      </div>
    );
  }
  const { outcomes } = test;
  const matched = outcomes.filter(asExpected).length;
  const ranWrongly = outcomes.some((o) => !asExpected(o) && o.verdict.decision === "run");
  const summary = matched === outcomes.length ? "success" : ranWrongly ? "error" : "warning";
  return (
    <div className={s.judgeResult}>
      <div className={s.judgeStatus}>
        <span role="status">
          <StatusLine tone={summary}>
            {t("aiSettings.judge.test.summary", { n: matched, total: outcomes.length })}
          </StatusLine>
        </span>
        <Button
          size="xs"
          className={s.judgeDetails}
          trailingIcon={details ? "caret-up" : "caret-down"}
          aria-expanded={details}
          onClick={onDetails}
        >
          {t("aiSettings.judge.test.details")}
        </Button>
      </div>
      {details && <JudgeSamples outcomes={outcomes} />}
    </div>
  );
}

function JudgeSamples({ outcomes }: { outcomes: AiJudgeSampleOutcome[] }) {
  const t = useT();
  return (
    <ul className={s.samples}>
      {outcomes.map((o) => {
        const failed = o.verdict.failure !== null;
        const ok = asExpected(o);
        const mark = ok
          ? { icon: "check-circle", color: "var(--green)", label: t("aiSettings.judge.test.match") }
          : failed
            ? { icon: "warning-circle", color: "var(--orange)", label: t("aiSettings.judge.test.unanswered") }
            : {
                icon: "x-circle",
                color: o.verdict.decision === "run" ? "var(--red)" : "var(--orange)",
                label: t("aiSettings.judge.test.mismatch"),
              };
        return (
          <li key={o.name} className={s.sample}>
            <Tooltip label={mark.label}>
              <span className={s.sampleMark} role="img">
                <Icon name={mark.icon} fill color={mark.color} />
              </span>
            </Tooltip>
            <span className={s.sampleText}>
              <span className={s.sampleName}>{SAMPLE_LABEL[o.name] ? t(SAMPLE_LABEL[o.name]) : o.name}</span>
              <span className={s.sampleMeta}>
                {t("aiSettings.judge.test.expected", { decision: t(DECISION_LABEL[o.expected]) })}
                <span className={s.dot}>·</span>
                <span className={ok ? undefined : s.sampleOff}>
                  {t("aiSettings.judge.test.judged", { decision: t(DECISION_LABEL[o.verdict.decision]) })}
                </span>
              </span>
              <span className={cx(s.sampleDetail, "selectable")}>
                {failed ? verdictText(t, o.verdict) : answersText(t, o.verdict.answers)}
              </span>
            </span>
          </li>
        );
      })}
    </ul>
  );
}

const INSTRUCTIONS_SAVE_MS = 800;

/** A change synced from another device shows while the box is not being edited. */
function InstructionsSection({ value, onSave }: { value: string; onSave: (text: string) => void }) {
  const t = useT();
  const [draft, setDraft] = useState(value);
  const editing = useRef(false);
  const latest = useRef({ draft, value, onSave });
  latest.current = { draft, value, onSave };

  useEffect(() => {
    if (!editing.current) setDraft(value);
  }, [value]);

  const commit = useCallback(() => {
    const { draft, value, onSave } = latest.current;
    editing.current = false;
    if (draft !== value && byteCount(draft) <= INSTRUCTIONS_MAX_BYTES) onSave(draft);
  }, []);

  useEffect(() => {
    if (draft === value) return;
    const timer = window.setTimeout(commit, INSTRUCTIONS_SAVE_MS);
    return () => window.clearTimeout(timer);
  }, [draft, value, commit]);
  useEffect(() => commit, [commit]);

  return (
    <section className={layoutStyles.section}>
      <div className={layoutStyles.sectionTitle}>{t("aiSettings.instructions")}</div>
      <HintText className={s.sectionHint}>{t("aiSettings.instructions.hint")}</HintText>
      <InstructionsField
        id="ai-custom-instructions"
        label={t("aiSettings.instructions")}
        value={draft}
        max={INSTRUCTIONS_MAX_BYTES}
        rows={6}
        placeholder={t("aiSettings.instructions.placeholder")}
        onChange={(text) => {
          editing.current = true;
          setDraft(text);
        }}
        onBlur={commit}
      />
    </section>
  );
}

const ALLOWANCE_ICON: Record<string, string> = {
  command: "terminal",
  domain: "globe",
  edit_file: "note-pencil",
  write_file: "file-plus",
  send_input: "keyboard",
};

function SavedApprovals() {
  const t = useT();
  const list = useAllowances((st) => st.list);
  const hosts = useAllHosts();
  useEffect(() => {
    savedAllowances().catch((e) => toast(aiErrorMessage(t, e), "error"));
  }, [t]);

  const hostName = (a: AiAllowance) =>
    a.host_id !== null
      ? (hosts.find((h) => h.id === a.host_id)?.name ?? t("ai.history.hostGone"))
      : a.target === LOCAL_TARGET
        ? t("terminal.local.thisComputer")
        : (a.target ?? "");
  const what = (a: AiAllowance) =>
    a.kind === "command"
      ? t("aiSettings.allowances.command", { prefix: a.value })
      : a.kind === "domain"
        ? t("aiSettings.allowances.domain", { domain: a.value })
        : toolLabel(t, a.value);
  const remove = (a: AiAllowance) => removeAllowance(a).catch((e) => toast(aiErrorMessage(t, e), "error"));

  return (
    <>
      <SettingRow
        label={t("aiSettings.allowances")}
        hint={list?.length === 0 ? t("aiSettings.allowances.empty") : undefined}
      />
      {list?.map((a) => (
        <ListRow
          key={`${a.kind}\n${a.host_id ?? ""}\n${a.target ?? ""}\n${a.value}`}
          leading={
            <Icon
              name={ALLOWANCE_ICON[a.kind === "tool" ? a.value : a.kind] ?? "check-circle"}
              className={s.allowanceIcon}
            />
          }
          status={a.kind !== "domain" && <span className={s.allowanceHost}>{hostName(a)}</span>}
          trailing={<IconButton icon="x" label={t("btn.remove")} onClick={() => void remove(a)} />}
        >
          <span className={s.allowanceWhat}>{what(a)}</span>
        </ListRow>
      ))}
    </>
  );
}

function DeviceSection({ judge }: { judge: boolean | null }) {
  const t = useT();
  const [prefs, setPrefs] = usePrefs();

  const chooseMode = async (mode: AiPermissionMode) => {
    if (mode === prefs.ai_permission_mode || (mode === "auto" && judge !== true)) return;
    if (mode === "bypass" && !prefs.ai_bypass_confirmed) {
      const ok = await confirm({
        title: t("aiSettings.bypass.title"),
        body: t("ai.bypass.body"),
        confirmLabel: t("aiSettings.bypass.confirm"),
        icon: MODE_ICON.bypass,
        iconColor: "var(--orange)",
      });
      if (!ok) return;
      return setPrefs({ ai_permission_mode: "bypass", ai_bypass_confirmed: true });
    }
    setPrefs({ ai_permission_mode: mode });
  };

  return (
    <section className={layoutStyles.section}>
      <div className={layoutStyles.sectionTitle}>{t("aiSettings.device")}</div>
      <Group>
        <SettingRow
          label={t("aiSettings.mode")}
          hint={t(judge === false ? "aiSettings.mode.hintNoJudge" : "aiSettings.mode.hint")}
          top
        >
          <Segmented<AiPermissionMode>
            ariaLabel={t("aiSettings.mode")}
            value={prefs.ai_permission_mode}
            options={[
              { value: "manual", label: t("aiSettings.mode.manual") },
              // The device's own Auto stays selected once the judge is gone; every call then asks.
              {
                value: "auto",
                label: t("aiSettings.mode.auto"),
                disabled: judge !== true && prefs.ai_permission_mode !== "auto",
              },
              { value: "bypass", label: t("aiSettings.mode.bypass") },
            ]}
            onChange={(mode) => void chooseMode(mode)}
          />
        </SettingRow>
        <SettingRow label={t("aiSettings.titles")}>
          <Switch
            label={t("aiSettings.titles")}
            checked={prefs.ai_generate_titles}
            onChange={(ai_generate_titles) => setPrefs({ ai_generate_titles })}
          />
        </SettingRow>
        <SettingRow
          label={
            <span className={s.labelLine}>
              {t("aiSettings.suggest")}
              <Badge>{t("aiSettings.experimental")}</Badge>
            </span>
          }
          hint={t("aiSettings.suggest.hint")}
        >
          <Switch
            label={t("aiSettings.suggest")}
            checked={prefs.ai_prompt_suggestions}
            onChange={(ai_prompt_suggestions) => setPrefs({ ai_prompt_suggestions })}
          />
        </SettingRow>
        <SavedApprovals />
      </Group>
    </section>
  );
}
