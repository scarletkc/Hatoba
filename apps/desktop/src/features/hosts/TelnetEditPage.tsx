import { useMemo } from "react";
import { FormRow, Group, HintText, LinkButton, Section, TextField, WarningText } from "@hatoba/ui";
import { useVaultData } from "@/app/data";
import { useApp } from "@/app/store";
import type { HostDraft } from "@/lib/hostDraft";
import { useT } from "@/i18n";
import { api } from "@/ipc/api";
import type { TelnetHostInput, TelnetHostView } from "@/ipc/types";
import {
  GroupAndTagRows,
  HostEditorFrame,
  HostNotFound,
  NameAndAddressRows,
  NoteSections,
  PasswordRow,
  ProxyPicker,
} from "./HostEditorParts";
import { ProtocolRow } from "./ProtocolRow";
import {
  handleHostSaveError,
  hostDraft,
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
  forget: boolean;
}

type FieldKey = "name" | "address" | "port" | "username" | "password" | "proxy" | "aiNotes";
type Errors = Partial<Record<FieldKey, string>>;

const BACKEND_FIELDS: Record<string, FieldKey> = {
  name: "name",
  address: "address",
  port: "port",
  username: "username",
  password: "password",
  proxy_id: "proxy",
  ai_notes: "aiNotes",
};

function initialForm(host: TelnetHostView | undefined, groupId: string | null, draft: HostDraft | undefined): Form {
  return { ...sharedHostForm(host, groupId, draft, { port: "23" }), forget: false };
}

export function TelnetEditPage({
  hostId,
  groupId,
  back,
  draft,
}: {
  hostId: string | null;
  groupId: string | null;
  back: string | null;
  draft?: HostDraft;
}) {
  const t = useT();
  const navigate = useApp((st) => st.navigate);
  const telnetHosts = useVaultData((st) => st.telnetHosts);
  const proxies = useVaultData((st) => st.proxies);

  const host = useMemo(() => telnetHosts.find((h) => h.id === hostId), [telnetHosts, hostId]);
  const editor = useHostEditor<Form, FieldKey>(back, () => initialForm(host, groupId, draft));
  const { form, errors, setErrors, patch, saving, persist, goBack } = editor;
  const showSaved = !!host?.has_password && !form.replacing && !form.forget;

  const validate = (): Errors => {
    const e: Errors = validateHostFields(t, form);
    if (proxyDeleted(proxies, form)) e.proxy = t("hosts.err.proxyDeleted");
    return e;
  };

  const toInput = (): TelnetHostInput => ({
    id: hostId,
    name: form.name.trim(),
    address: form.address.trim(),
    port: Number(form.port),
    username: form.username.trim(),
    // null keeps the saved password; an empty one removes it.
    password: form.password ? form.password : form.forget ? "" : null,
    group_id: form.groupId,
    tags: form.tags,
    favorite: form.favorite,
    proxy_mode: form.proxyMode,
    proxy_id: form.proxyMode === "proxy" ? form.proxyId : null,
    note: form.note,
    ai_notes: form.aiNotes,
  });

  const showErrors = (e: Errors) => {
    setErrors(e);
    const first = (["name", "address", "port", "username", "password", "aiNotes"] as const).find((k) => e[k]);
    if (first) document.getElementById(`telnet-${first}`)?.focus();
  };

  const save = async () => {
    if (saving) return;
    const e = validate();
    if (Object.values(e).some(Boolean)) return showErrors(e);
    await persist(
      () => api.telnet_host_save(toInput()),
      (err) => handleHostSaveError(t, err, BACKEND_FIELDS, showErrors),
    );
  };

  const remove = useDeleteHost(host, (id) => api.telnet_host_delete(id), goBack);

  const onKeyDown = useHostEditorShortcuts(form, save, goBack);

  if (hostId && !host) return <HostNotFound onBack={goBack} />;

  const toSsh = () =>
    navigate({
      kind: "host-edit",
      hostId: null,
      groupId: form.groupId,
      back,
      draft: hostDraft(form, "23", form.password),
    });

  return (
    <HostEditorFrame editor={editor} onKeyDown={onKeyDown} onSave={() => void save()}>
      <Section title={t("hosts.edit.sec.basic")}>
        <Group>
          {!hostId && <ProtocolRow value="telnet" onChange={(p) => p === "ssh" && toSsh()} />}
          <NameAndAddressRows idPrefix="telnet" form={form} errors={errors} patch={patch} />
        </Group>
      </Section>

      <Section title={t("hosts.edit.sec.login")}>
        <Group>
          <FormRow label={t("hosts.f.user")} htmlFor="telnet-username" error={errors.username}>
            <TextField
              id="telnet-username"
              mono
              value={form.username}
              invalid={!!errors.username}
              onChange={(e) => patch({ username: e.target.value }, "username")}
            />
          </FormRow>
          <PasswordRow
            id="telnet-password"
            form={form}
            error={errors.password}
            showSaved={showSaved}
            keepSaved={form.replacing || form.forget}
            placeholder={t("hosts.f.telnetPasswordPlaceholder")}
            savedActions={
              <LinkButton onClick={() => patch({ forget: true })}>{t("hosts.f.forgetPassword")}</LinkButton>
            }
            onKeepSaved={() => patch({ replacing: false, forget: false, password: "" })}
            patch={patch}
          />
          <FormRow label="">
            <div className={s.jump}>
              <HintText>{t("hosts.f.telnetLoginHint")}</HintText>
              <WarningText>{t("hosts.f.telnetPlaintext")}</WarningText>
            </div>
          </FormRow>
        </Group>
      </Section>

      <Section title={t("hosts.edit.sec.org")}>
        <Group>
          <GroupAndTagRows form={form} patch={patch} />
          <FormRow label={t("hosts.f.proxy")} top error={errors.proxy}>
            <ProxyPicker form={form} patch={patch} />
          </FormRow>
        </Group>
      </Section>

      <NoteSections idPrefix="telnet" form={form} error={errors.aiNotes} patch={patch} />

      {host && (
        <div className={s.footer}>
          <div className={s.spacer} />
          <LinkButton tone="danger" onClick={() => void remove()}>
            {t("hosts.delete")}
          </LinkButton>
        </div>
      )}
    </HostEditorFrame>
  );
}
