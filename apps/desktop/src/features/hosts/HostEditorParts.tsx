import { useEffect, useRef, useState, type ComponentProps, type KeyboardEvent, type ReactNode } from "react";
import {
  Button,
  EmptyState,
  FormRow,
  Group,
  HintText,
  IconButton,
  LinkButton,
  PopupSelect,
  Section,
  TagInput,
  TextArea,
  TextField,
  toast,
  type SelectOption,
} from "@hatoba/ui";
import { useVaultData } from "@/app/data";
import { errorMessage } from "@/app/errors";
import { useApp } from "@/app/store";
import { InstructionsField } from "@/features/ai/InstructionsField";
import { proxySummary } from "@/features/settings/proxyLogic";
import { useT } from "@/i18n";
import type { HostView, ProxyMode } from "@/ipc/types";
import { HOST_NOTES_MAX_BYTES } from "@/lib/ai/instructions";
import { cx } from "@/lib/cx";
import { formatTarget } from "@/session/quickConnect";
import { GroupDialog } from "./GroupDialog";
import { ProtocolRow } from "./ProtocolRow";
import { isDeleted, proxyDeleted, type CommonHostForm, type HostEditor, type SharedHostForm } from "./useHostEditor";
import s from "./HostEditPage.module.css";

type Patch<Field extends string, Form = SharedHostForm> = (p: Partial<Form>, field?: Field) => void;

/** A saved SSH host in a host picker. */
export const hostOption = (h: HostView): SelectOption<string> => ({
  value: h.id,
  label: h.name,
  hint: formatTarget(h),
  monoHint: true,
});

export function HostNotFound({ onBack }: { onBack: () => void }) {
  const t = useT();
  return (
    <div className={s.page}>
      <EmptyState
        icon="hard-drives"
        title={t("hosts.notFound.title")}
        body={t("hosts.notFound.body")}
        actions={<Button onClick={onBack}>{t("btn.back")}</Button>}
      />
    </div>
  );
}

/** The editor's page: the bar with the breadcrumb and actions above the scrolling form. */
export function HostEditorFrame({
  editor,
  onKeyDown,
  onSave,
  children,
}: {
  editor: Pick<HostEditor<CommonHostForm, never>, "form" | "patch" | "saving" | "goBack">;
  onKeyDown: (e: KeyboardEvent) => void;
  onSave: () => void;
  children: ReactNode;
}) {
  const t = useT();
  const groups = useVaultData((st) => st.groups);
  const { form, patch, saving, goBack } = editor;
  const groupName = groups.find((g) => g.id === form.groupId)?.name ?? t("hosts.title");
  return (
    <div className={s.page} onKeyDown={onKeyDown}>
      <div className={s.bar}>
        <IconButton icon="caret-left" label={t("btn.back")} className={s.back} onClick={goBack} />
        <span className={s.crumbGroup}>{groupName}</span>
        <span className={s.crumbSep}>/</span>
        <span className={s.crumbName}>{form.name.trim() || t("hosts.newHost")}</span>
        <div className={s.spacer} />
        <IconButton
          icon="star"
          fill={form.favorite}
          className={cx(s.favButton, form.favorite && s.favOn)}
          aria-pressed={form.favorite}
          label={form.favorite ? t("hosts.menu.unfavorite") : t("hosts.menu.favorite")}
          onClick={() => patch({ favorite: !form.favorite })}
        />
        <Button onClick={goBack}>{t("btn.cancel")}</Button>
        <Button variant="primary" busy={saving} onClick={onSave}>
          {t("btn.save")}
        </Button>
      </div>

      <div className={s.scroll}>
        <div className={s.column}>{children}</div>
      </div>
    </div>
  );
}

/** The first section, which starts with the protocol while the host is new. */
export function BasicSection({
  hostId,
  children,
  ...protocol
}: { hostId: string | null; children: ReactNode } & ComponentProps<typeof ProtocolRow>) {
  const t = useT();
  return (
    <Section title={t("hosts.edit.sec.basic")}>
      <Group>
        {!hostId && <ProtocolRow {...protocol} />}
        {children}
      </Group>
    </Section>
  );
}

/** `placeholder` is the name the host gets if this stays empty. */
export function NameRow({
  id,
  form,
  error,
  placeholder,
  patch,
}: {
  id: string;
  form: CommonHostForm;
  error: string | undefined;
  placeholder: string;
  patch: Patch<"name", CommonHostForm>;
}) {
  const t = useT();
  return (
    <FormRow label={t("hosts.f.name")} htmlFor={id} error={error}>
      <TextField
        id={id}
        autoFocus
        value={form.name}
        invalid={!!error}
        placeholder={placeholder || t("hosts.f.namePlaceholder")}
        onChange={(e) => patch({ name: e.target.value }, "name")}
      />
    </FormRow>
  );
}

/** The name, address and port rows. Field ids start with `idPrefix`, which focusing a problem relies on. */
export function NameAndAddressRows({
  idPrefix,
  form,
  errors,
  patch,
}: {
  idPrefix: string;
  form: SharedHostForm;
  errors: { name?: string; address?: string; port?: string };
  patch: Patch<"name" | "address" | "port">;
}) {
  const t = useT();
  return (
    <>
      <NameRow
        id={`${idPrefix}-name`}
        form={form}
        error={errors.name}
        placeholder={form.address.trim()}
        patch={patch}
      />
      <FormRow
        label={t("hosts.f.address")}
        htmlFor={`${idPrefix}-address`}
        error={[errors.address, errors.port].filter(Boolean).join(" ") || null}
      >
        <div className={s.addrRow}>
          <TextField
            id={`${idPrefix}-address`}
            mono
            value={form.address}
            invalid={!!errors.address}
            placeholder={t("hosts.f.addressPlaceholder")}
            onChange={(e) => patch({ address: e.target.value }, "address")}
          />
          <label className={s.portLabel} htmlFor={`${idPrefix}-port`}>
            {t("hosts.f.port")}
          </label>
          <TextField
            id={`${idPrefix}-port`}
            mono
            inputMode="numeric"
            value={form.port}
            invalid={!!errors.port}
            onChange={(e) => patch({ port: e.target.value }, "port")}
          />
        </div>
      </FormRow>
    </>
  );
}

/** Stands for a saved password, whatever its length. */
const SAVED_DOTS = "•".repeat(10);

/**
 * The password row. A saved password shows as dots until the user asks to see it or types another one, and emptying the
 * field goes back to it. With `onForget`, it can be removed too. The row holds a saved password only while it shows it:
 * hiding it, changing or removing it, leaving the page and locking all drop it.
 */
export function PasswordRow({
  id,
  form,
  error,
  hasSaved,
  forgotten = false,
  placeholder,
  loadSaved,
  onForget,
  onKeepSaved,
  patch,
}: {
  id: string;
  form: SharedHostForm;
  error: string | undefined;
  hasSaved: boolean;
  forgotten?: boolean;
  placeholder: string;
  loadSaved: () => Promise<string>;
  onForget?: () => void;
  onKeepSaved: () => void;
  patch: Patch<"password">;
}) {
  const t = useT();
  const [revealed, setRevealed] = useState(false);
  const [saved, setSaved] = useState<string | null>(null);
  /** Bumped by whatever makes a password still being loaded unwanted. */
  const generation = useRef(0);
  const keeping = hasSaved && !forgotten && !form.password;

  const drop = () => {
    generation.current++;
    setSaved(null);
  };
  useEffect(() => () => void generation.current++, []);

  const reveal = async (show: boolean) => {
    drop();
    if (!show || !keeping) return setRevealed(show);
    const mine = generation.current;
    try {
      const password = await loadSaved();
      if (mine !== generation.current) return;
      setSaved(password);
      setRevealed(true);
    } catch (e) {
      if (mine === generation.current) toast(errorMessage(t, e), "error");
    }
  };

  /** Goes on with the saved password hidden, or without it. */
  const leave = (then: () => void) => () => {
    drop();
    setRevealed(false);
    then();
  };

  return (
    <FormRow label={t("hosts.f.password")} htmlFor={id} error={error}>
      <div className={s.passwordRow}>
        <TextField
          id={id}
          secret
          // Tells l from I, and 0 from O.
          mono={revealed}
          revealed={revealed}
          onRevealedChange={(show) => void reveal(show)}
          autoComplete="new-password"
          value={keeping ? (saved ?? "") : form.password}
          invalid={!!error}
          placeholder={keeping ? SAVED_DOTS : placeholder}
          aria-description={keeping ? t("hosts.f.passwordSaved") : undefined}
          data-saved={keeping || undefined}
          fieldClassName={cx(keeping && s.savedPassword)}
          onChange={(e) => {
            drop();
            patch({ password: e.target.value }, "password");
          }}
        />
        {hasSaved && !keeping && <LinkButton onClick={leave(onKeepSaved)}>{t("hosts.f.keepSaved")}</LinkButton>}
        {keeping && onForget && <LinkButton onClick={leave(onForget)}>{t("hosts.f.forgetPassword")}</LinkButton>}
      </div>
    </FormRow>
  );
}

export function GroupAndTagRows({ form, patch }: { form: CommonHostForm; patch: Patch<never, CommonHostForm> }) {
  const t = useT();
  const groups = useVaultData((st) => st.groups);
  const tagList = useVaultData((st) => st.tags);
  const [creatingGroup, setCreatingGroup] = useState(false);
  const groupOptions: SelectOption<string | null>[] = [
    { value: null, label: t("hosts.f.none") },
    ...groups.map((g) => ({ value: g.id, label: g.name })),
  ];
  return (
    <>
      <FormRow label={t("hosts.f.group")}>
        <div className={s.keyRow}>
          <div className={s.fill}>
            <PopupSelect
              ariaLabel={t("hosts.f.group")}
              icon="folder-simple"
              // A group deleted while the editor is open is no group, as Rust saves it.
              value={isDeleted(groups, form.groupId) ? null : form.groupId}
              options={groupOptions}
              minWidth={240}
              onChange={(groupId) => patch({ groupId })}
            />
          </div>
          <LinkButton onClick={() => setCreatingGroup(true)}>{t("sidebar.newGroup")}</LinkButton>
        </div>
      </FormRow>
      {creatingGroup && (
        <GroupDialog
          group={null}
          count={groups.length}
          onSaved={(group) => patch({ groupId: group.id })}
          onClose={() => setCreatingGroup(false)}
        />
      )}
      <FormRow label={t("hosts.f.tags")}>
        <TagInput
          value={form.tags}
          placeholder={t("hosts.f.addTag")}
          suggestions={tagList.map((x) => x.name)}
          onChange={(tags) => patch({ tags })}
        />
      </FormRow>
    </>
  );
}

/** The proxy picker and the way to the saved proxies. */
export function ProxyPicker({
  form,
  disabled,
  patch,
}: {
  form: SharedHostForm;
  disabled?: boolean;
  patch: Patch<"proxy">;
}) {
  const t = useT();
  const proxies = useVaultData((st) => st.proxies);
  const defaultProxyId = useApp((st) => st.prefs.default_proxy_id);
  // One value per choice, so the picker can hold "a saved proxy" as well.
  const value = form.proxyMode === "proxy" ? `proxy:${form.proxyId ?? ""}` : form.proxyMode;
  const defaultProxy = proxies.find((p) => p.id === defaultProxyId);
  // A default deleted on another device stays set here, and connecting fails rather than going direct.
  const defaultHint = defaultProxy?.name ?? t(defaultProxyId ? "hosts.f.proxyDeleted" : "hosts.f.proxyDirect");
  const options: SelectOption<string>[] = [
    { value: "device_default", label: t("hosts.f.proxyDefault"), hint: defaultHint },
    { value: "direct", label: t("hosts.f.proxyDirect") },
    ...proxies.map((p) => ({ value: `proxy:${p.id}`, label: p.name, hint: proxySummary(p), monoHint: true })),
    ...(proxyDeleted(proxies, form) ? [{ value, label: t("hosts.f.proxyDeleted") }] : []),
  ];
  const choose = (v: string) =>
    v.startsWith("proxy:")
      ? patch({ proxyMode: "proxy", proxyId: v.slice("proxy:".length) }, "proxy")
      : patch({ proxyMode: v as ProxyMode, proxyId: null }, "proxy");
  return (
    <div className={s.keyRow}>
      <div className={s.fill}>
        <PopupSelect<string>
          ariaLabel={t("hosts.f.proxy")}
          icon="globe"
          value={value}
          options={options}
          // The device default names the proxy it stands for; a saved proxy's name is enough.
          showHint={form.proxyMode === "device_default"}
          disabled={disabled}
          minWidth={340}
          onChange={choose}
        />
      </div>
      <LinkButton onClick={() => useApp.getState().openSettings(true, "proxies")}>
        {t("hosts.f.manageProxies")}
      </LinkButton>
    </div>
  );
}

/** The end of a saved host's editor. */
export function DeleteHostFooter({ onDelete }: { onDelete: () => void }) {
  const t = useT();
  return (
    <div className={s.footer}>
      <div className={s.spacer} />
      <LinkButton tone="danger" onClick={onDelete}>
        {t("hosts.delete")}
      </LinkButton>
    </div>
  );
}

/** The note and AI notes sections. The AI notes field's id starts with `idPrefix`, which focusing a problem relies on. */
export function NoteSections({
  idPrefix,
  form,
  error,
  patch,
}: {
  idPrefix: string;
  form: CommonHostForm;
  error: string | undefined;
  patch: Patch<"aiNotes", CommonHostForm>;
}) {
  const t = useT();
  return (
    <>
      <Section title={t("hosts.edit.sec.note")}>
        <TextArea
          aria-label={t("hosts.f.note")}
          value={form.note}
          rows={3}
          onChange={(e) => patch({ note: e.target.value })}
        />
      </Section>

      <Section title={t("hosts.edit.sec.ai")}>
        <div className={s.aiNotes}>
          <HintText>{t("hosts.f.aiNotesHint")}</HintText>
          <InstructionsField
            id={`${idPrefix}-aiNotes`}
            label={t("hosts.f.aiNotes")}
            value={form.aiNotes}
            max={HOST_NOTES_MAX_BYTES}
            rows={4}
            placeholder={t("hosts.f.aiNotesPlaceholder")}
            error={error}
            onChange={(aiNotes) => patch({ aiNotes }, "aiNotes")}
          />
        </div>
      </Section>
    </>
  );
}
