import { useMemo } from "react";
import { FormRow, Group, HintText, Section, TextField, WarningText } from "@hatoba/ui";
import { useVaultData } from "@/app/data";
import type { HostDraft } from "@/lib/hostDraft";
import { useT } from "@/i18n";
import { api } from "@/ipc/api";
import type { TelnetHostInput, TelnetHostView } from "@/ipc/types";
import {
  BasicSection,
  DeleteHostFooter,
  GroupAndTagRows,
  HostEditorFrame,
  HostNotFound,
  NameAndAddressRows,
  NoteSections,
  PasswordRow,
  ProxyPicker,
} from "./HostEditorParts";
import {
  saveHostForm,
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

function initialForm(host: TelnetHostView | undefined, groupId: string | null, draft: HostDraft | undefined) {
  return sharedHostForm(host, groupId, draft, { port: "23" });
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
  const telnetHosts = useVaultData((st) => st.telnetHosts);
  const proxies = useVaultData((st) => st.proxies);

  const host = useMemo(() => telnetHosts.find((h) => h.id === hostId), [telnetHosts, hostId]);
  const editor = useHostEditor<SharedHostForm, FieldKey>(back, () => initialForm(host, groupId, draft));
  const { form, errors, patch, goBack } = editor;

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
    password: form.password,
    group_id: form.groupId,
    tags: form.tags,
    favorite: form.favorite,
    proxy_mode: form.proxyMode,
    proxy_id: form.proxyMode === "proxy" ? form.proxyId : null,
    note: form.note,
    ai_notes: form.aiNotes,
  });

  const save = () =>
    saveHostForm(t, editor, {
      idPrefix: "telnet",
      fields: ["name", "address", "port", "username", "password", "aiNotes"],
      backendFields: BACKEND_FIELDS,
      validate,
      save: () => api.telnet_host_save(toInput()),
    });

  const remove = useDeleteHost(host, (id) => api.telnet_host_delete(id), goBack);

  const onKeyDown = useHostEditorShortcuts(form, save, goBack);

  if (hostId && !host) return <HostNotFound onBack={goBack} />;

  return (
    <HostEditorFrame editor={editor} onKeyDown={onKeyDown} onSave={() => void save()}>
      <BasicSection
        value="telnet"
        hostId={hostId}
        groupId={form.groupId}
        back={back}
        draft={() => hostDraft(form, "23", form.password ?? "", draft)}
      >
        <NameAndAddressRows idPrefix="telnet" form={form} errors={errors} patch={patch} />
      </BasicSection>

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
            hasSaved={!!host?.has_password}
            savedAt={host?.updated_at}
            placeholder={t("hosts.f.telnetPasswordPlaceholder")}
            loadSaved={() => api.host_show_password(host!.id)}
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

      {host && <DeleteHostFooter onDelete={() => void remove()} />}
    </HostEditorFrame>
  );
}
