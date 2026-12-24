import { useMemo, useRef, useState } from "react";
import {
  Button,
  FormRow,
  Group,
  HintText,
  LinkButton,
  PopupSelect,
  Section,
  Segmented,
  StatusDot,
  TextField,
  WarningText,
  type SelectOption,
} from "@hatoba/ui";
import { useVaultData } from "@/app/data";
import { errorMessage } from "@/app/errors";
import { useApp } from "@/app/store";
import { keyTypeLabel } from "@/features/keys/keyUtils";
import { envInput, envRows, envTooLarge, validateEnvRows, type EnvRow } from "@/lib/envVars";
import type { HostDraft } from "@/lib/hostDraft";
import { useT } from "@/i18n";
import { api, appError } from "@/ipc/api";
import type { AuthKind, HostInput, HostView, QuickTarget } from "@/ipc/types";
import { cx } from "@/lib/cx";
import { NO_CREDENTIALS, withHostCredentials } from "@/session/credentials";
import { ENV_FOCUS_ID, EnvVarsSection } from "./EnvVarsSection";
import {
  BasicSection,
  GroupAndTagRows,
  HostEditorFrame,
  HostNotFound,
  NameAndAddressRows,
  NoteSections,
  PasswordRow,
  ProxyPicker,
  hostOption,
} from "./HostEditorParts";
import {
  handleHostSaveError,
  hostDraft,
  isDeleted,
  proxyDeleted,
  sharedHostForm,
  useDeleteHost,
  useHostEditorShortcuts,
  useHostEditor,
  validateHostFields,
  type SharedHostForm,
} from "./useHostEditor";
import s from "./HostEditPage.module.css";

interface Form extends SharedHostForm {
  authKind: AuthKind;
  keyId: string | null;
  /** Its proxy choice applies instead of this host's. */
  jumpHostId: string | null;
  env: EnvRow[];
}

type FieldKey = "name" | "address" | "port" | "username" | "password" | "key" | "jump" | "proxy" | "aiNotes" | "env";
type Errors = Partial<Record<FieldKey, string>>;

type TestState =
  { state: "idle" } | { state: "running" } | { state: "ok"; text: string } | { state: "error"; text: string };

const BACKEND_FIELDS: Record<string, FieldKey> = {
  name: "name",
  address: "address",
  port: "port",
  username: "username",
  password: "password",
  key_id: "key",
  jump_host_id: "jump",
  proxy_id: "proxy",
  ai_notes: "aiNotes",
  env: "env",
};

function initialForm(
  host: HostView | undefined,
  groupId: string | null,
  prefill: QuickTarget | undefined,
  draft: HostDraft | undefined,
): Form {
  return {
    ...sharedHostForm(host, groupId, draft, {
      address: prefill?.address,
      port: String(prefill?.port ?? 22),
      username: prefill?.username,
    }),
    authKind: host?.auth_kind ?? draft?.ssh?.authKind ?? "password",
    keyId: host?.key_id ?? draft?.ssh?.keyId ?? null,
    jumpHostId: host?.jump_host_id ?? draft?.ssh?.jumpHostId ?? null,
    env: host ? envRows(host.env) : (draft?.ssh?.env ?? []),
  };
}

export function HostEditPage({
  hostId,
  groupId,
  back,
  prefill,
  draft,
}: {
  hostId: string | null;
  groupId: string | null;
  back: string | null;
  prefill?: QuickTarget;
  draft?: HostDraft;
}) {
  const t = useT();
  const navigate = useApp((st) => st.navigate);
  const hosts = useVaultData((st) => st.hosts);
  const keys = useVaultData((st) => st.keys);
  const proxies = useVaultData((st) => st.proxies);

  const host = useMemo(() => hosts.find((h) => h.id === hostId), [hosts, hostId]);
  const editor = useHostEditor<Form, FieldKey>(back, () => initialForm(host, groupId, prefill, draft));
  const { form, errors, setErrors, saving, persist, goBack } = editor;
  const [userTouched, setUserTouched] = useState(false);
  // Save or Test Connection was tried: empty required fields show as problems from now on.
  const [submitted, setSubmitted] = useState(false);
  const [test, setTest] = useState<TestState>({ state: "idle" });
  /** Bumped when the connection settings change, so the answer to an older test is dropped. */
  const generation = useRef(0);

  const envProblems = validateEnvRows(form.env);
  const envLarge = envTooLarge(form.env);
  const envBlocked = envProblems.some(Boolean) || envLarge;
  const hasSavedPassword = !!host?.has_password;
  const showSaved = form.authKind === "password" && hasSavedPassword && !form.replacing;

  const patch = (p: Partial<Form>, field?: FieldKey) => {
    editor.patch(p, field);
    // A test result describes the old connection settings.
    if (
      Object.keys(p).some((k) =>
        [
          "address",
          "port",
          "username",
          "authKind",
          "password",
          "keyId",
          "jumpHostId",
          "proxyMode",
          "proxyId",
          "replacing",
        ].includes(k),
      )
    ) {
      generation.current++;
      setTest({ state: "idle" });
    }
  };

  const validate = (): Errors => {
    const e: Errors = validateHostFields(t, form);
    if (form.authKind === "key" && !form.keyId) e.key = t("hosts.err.keyRequired");
    else if (form.authKind === "key" && isDeleted(keys, form.keyId)) e.key = t("hosts.err.keyDeleted");
    if (isDeleted(hosts, form.jumpHostId)) e.jump = t("hosts.err.jumpDeleted");
    else if (form.jumpHostId) {
      if (form.jumpHostId === hostId) e.jump = t("hosts.err.jumpSelf");
      else if (hostId && jumpChainReaches(hosts, form.jumpHostId, hostId)) e.jump = t("hosts.err.jumpLoop");
    }
    // Ignored behind a jump host, so it only matters without one.
    if (!form.jumpHostId && proxyDeleted(proxies, form)) e.proxy = t("hosts.err.proxyDeleted");
    return e;
  };

  const toInput = (): HostInput => {
    // Behind a jump host the picker is disabled, so a deleted proxy there goes back to the
    // device default instead of blocking the save.
    const proxyMode = proxyDeleted(proxies, form) && form.jumpHostId ? "device_default" : form.proxyMode;
    return {
      id: hostId,
      name: form.name.trim(),
      address: form.address.trim(),
      port: Number(form.port),
      username: form.username.trim(),
      auth_kind: form.authKind,
      password: form.authKind === "password" && form.password ? form.password : null,
      key_id: form.authKind === "key" ? form.keyId : null,
      group_id: form.groupId,
      tags: form.tags,
      favorite: form.favorite,
      jump_host_id: form.jumpHostId,
      proxy_mode: proxyMode,
      proxy_id: proxyMode === "proxy" ? form.proxyId : null,
      note: form.note,
      ai_notes: form.aiNotes,
      env: envInput(form.env),
    };
  };

  const showErrors = (e: Errors) => {
    setErrors(e);
    setUserTouched(true);
    setSubmitted(true);
    const first = (["name", "address", "port"] as const).find((k) => e[k]);
    if (first) document.getElementById(`host-${first}`)?.focus();
    // After the render that shows the rows' problems, so the field to focus has its id.
    else if (envBlocked || e.env) requestAnimationFrame(() => document.getElementById(ENV_FOCUS_ID)?.focus());
    else if (e.aiNotes) document.getElementById("host-aiNotes")?.focus();
  };

  const blocked = (e: Errors) => Object.values(e).some(Boolean) || envBlocked;

  const save = async () => {
    if (saving) return;
    const e = validate();
    if (blocked(e)) return showErrors(e);
    await persist(
      () => api.host_save(toInput()),
      (err) => handleHostSaveError(t, err, BACKEND_FIELDS, showErrors),
    );
  };

  const runTest = async () => {
    const e = validate();
    if (blocked(e)) return showErrors(e);
    const mine = ++generation.current;
    const show = (next: TestState) => {
      if (mine === generation.current) setTest(next);
    };
    show({ state: "running" });
    const input = toInput();
    const tested = await withHostCredentials(
      {
        host: () => ({ ...input, name: input.name || input.address }),
        initial: NO_CREDENTIALS,
        stale: () => mine !== generation.current,
      },
      (entered) => api.ssh_test(input, entered),
    );
    if (!tested.ok) {
      show(tested.cancelled ? { state: "idle" } : { state: "error", text: errorMessage(t, tested.error) });
      return;
    }
    const r = tested.value;
    if (r.ok) {
      const base = r.host_key_verified ? t("hosts.test.ok") : t("hosts.test.okUnverified");
      show({ state: "ok", text: r.latency_ms !== null ? `${base} · ${r.latency_ms} ms` : base });
    } else {
      show({ state: "error", text: errorMessage(t, r.error ?? appError("ssh", "")) });
    }
  };

  const remove = useDeleteHost(host, (id) => api.host_delete(id), goBack);

  const onKeyDown = useHostEditorShortcuts(form, save, goBack);

  const keyOptions: SelectOption<string | null>[] = [
    ...keys.map((k) => ({ value: k.id, label: k.name, hint: keyTypeLabel(k), monoHint: true })),
    ...(isDeleted(keys, form.keyId) ? [{ value: form.keyId, label: t("hosts.f.keyDeleted") }] : []),
  ];
  const jumpOptions: SelectOption<string | null>[] = useMemo(
    () => [
      { value: null, label: t("hosts.f.none") },
      ...hosts.filter((h) => h.id !== hostId).map(hostOption),
      ...(isDeleted(hosts, form.jumpHostId) ? [{ value: form.jumpHostId, label: t("hosts.f.jumpDeleted") }] : []),
    ],
    [hosts, hostId, form.jumpHostId, t],
  );

  if (hostId && !host) return <HostNotFound onBack={goBack} />;

  const methodOptions = [
    { value: "password" as const, label: t("hosts.auth.password"), icon: "password" },
    { value: "key" as const, label: t("hosts.auth.key"), icon: "key" },
    { value: "ask" as const, label: t("hosts.auth.ask"), icon: "keyboard" },
    { value: "agent" as const, label: t("hosts.auth.agent"), icon: "identification-badge" },
  ];

  const toDraft = (): HostDraft => {
    const { authKind, keyId, jumpHostId, env } = form;
    return {
      ...hostDraft(form, "22", authKind === "password" ? form.password : "", draft),
      ssh: { authKind, keyId, jumpHostId, env },
    };
  };

  return (
    <HostEditorFrame editor={editor} onKeyDown={onKeyDown} onSave={() => void save()}>
      <BasicSection value="ssh" hostId={hostId} groupId={form.groupId} back={back} draft={toDraft}>
        <NameAndAddressRows idPrefix="host" form={form} errors={errors} patch={patch} />
        <FormRow label={t("hosts.f.user")} htmlFor="host-username" error={errors.username}>
          <div>
            <TextField
              id="host-username"
              mono
              value={form.username}
              invalid={!!errors.username}
              onBlur={() => setUserTouched(true)}
              onChange={(e) => patch({ username: e.target.value }, "username")}
            />
            {userTouched && !form.username.trim() && !errors.username && (
              <WarningText className={s.warn}>{t("hosts.f.userWarn")}</WarningText>
            )}
          </div>
        </FormRow>
      </BasicSection>

      <Section title={t("hosts.edit.sec.auth")}>
        <Group>
          <FormRow label={t("hosts.f.method")}>
            <Segmented
              ariaLabel={t("hosts.f.method")}
              value={form.authKind}
              options={methodOptions}
              onChange={(authKind) => patch({ authKind }, "key")}
            />
          </FormRow>

          {form.authKind === "password" && (
            <PasswordRow
              id="host-password"
              form={form}
              error={errors.password}
              showSaved={showSaved}
              keepSaved={form.replacing}
              placeholder={t("hosts.f.passwordPlaceholder")}
              loadSaved={() => api.host_show_password(host!.id)}
              onKeepSaved={() => patch({ replacing: false, password: "" })}
              patch={patch}
            />
          )}

          {form.authKind === "key" && (
            <FormRow label={t("hosts.f.key")} error={errors.key}>
              <div className={s.keyRow}>
                <div className={s.fill}>
                  <PopupSelect
                    ariaLabel={t("hosts.f.key")}
                    icon="key"
                    value={form.keyId}
                    options={keyOptions}
                    disabled={keys.length === 0}
                    placeholder={keys.length === 0 ? t("hosts.f.noKeys") : t("hosts.f.keyPlaceholder")}
                    minWidth={240}
                    onChange={(keyId) => patch({ keyId }, "key")}
                  />
                </div>
                <LinkButton onClick={() => navigate({ kind: "keys" })}>{t("hosts.f.manageKeys")}</LinkButton>
              </div>
            </FormRow>
          )}

          {form.authKind === "ask" && (
            <FormRow label="">
              <HintText>{t("hosts.f.askHint")}</HintText>
            </FormRow>
          )}
        </Group>
      </Section>

      <Section title={t("hosts.edit.sec.org")}>
        <Group>
          <GroupAndTagRows form={form} patch={patch} />
          <FormRow label={t("hosts.f.jump")} top error={errors.jump}>
            <div className={s.jump}>
              <PopupSelect
                ariaLabel={t("hosts.f.jump")}
                icon="path"
                value={form.jumpHostId}
                options={jumpOptions}
                minWidth={340}
                onChange={(jumpHostId) => patch({ jumpHostId }, "jump")}
              />
              <HintText>{t("hosts.f.jumpHint")}</HintText>
            </div>
          </FormRow>
          <FormRow label={t("hosts.f.proxy")} top error={errors.proxy}>
            <div className={s.jump}>
              <ProxyPicker form={form} disabled={!!form.jumpHostId} patch={patch} />
              {form.jumpHostId && <HintText>{t("hosts.f.proxyJumpHint")}</HintText>}
            </div>
          </FormRow>
        </Group>
      </Section>

      <EnvVarsSection
        rows={form.env}
        problems={envProblems}
        tooLarge={envLarge}
        showEmpty={submitted}
        error={errors.env}
        onChange={(env) => patch({ env }, "env")}
      />

      <NoteSections idPrefix="host" form={form} error={errors.aiNotes} patch={patch} />

      <div className={s.footer}>
        <Button icon="plugs-connected" busy={test.state === "running"} onClick={() => void runTest()}>
          {t("hosts.test")}
        </Button>
        {test.state !== "idle" && (
          <span className={cx(s.testResult, test.state === "error" && s.testError)} role="status">
            {test.state === "running" ? (
              t("hosts.test.running")
            ) : (
              <>
                <StatusDot color={test.state === "ok" ? "var(--green)" : "var(--red)"} />
                {test.text}
              </>
            )}
          </span>
        )}
        <div className={s.spacer} />
        {host && (
          <LinkButton tone="danger" onClick={() => void remove()}>
            {t("hosts.delete")}
          </LinkButton>
        )}
      </div>
    </HostEditorFrame>
  );
}

function jumpChainReaches(hosts: HostView[], start: string, target: string): boolean {
  const byId = new Map(hosts.map((h) => [h.id, h]));
  const seen = new Set<string>();
  let cur: string | null = start;
  while (cur && !seen.has(cur)) {
    if (cur === target) return true;
    seen.add(cur);
    cur = byId.get(cur)?.jump_host_id ?? null;
  }
  return false;
}
