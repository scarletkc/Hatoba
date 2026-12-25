import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { confirm, isImeEvent, toast } from "@hatoba/ui";
import { useVaultData } from "@/app/data";
import { errorMessage } from "@/app/errors";
import { useApp } from "@/app/store";
import { useT } from "@/i18n";
import { toAppError } from "@/ipc/api";
import type { ProxyMode, ProxyView, TelnetHostView } from "@/ipc/types";
import { HOST_NOTES_MAX_BYTES } from "@/lib/ai/instructions";
import { byteCount } from "@/lib/bytes";
import type { HostDraft } from "@/lib/hostDraft";
import { NAME_MAX_CHARS, addressInvalid, nameTooLong } from "@/lib/hostInput";
import { useHostsUi } from "./ui";

type Tr = ReturnType<typeof useT>;

/** The fields every host editor has. */
export interface CommonHostForm {
  name: string;
  groupId: string | null;
  tags: string[];
  note: string;
  aiNotes: string;
  favorite: boolean;
}

/** The fields the SSH and Telnet host editors share. */
export interface SharedHostForm extends CommonHostForm {
  address: string;
  port: string;
  username: string;
  /**
   * What the save gets: null, until the user changes it, keeps whatever password is saved by then, also one that sync
   * just brought. An empty one saves none. The saved password never gets in here.
   */
  password: string | null;
  proxyMode: ProxyMode;
  proxyId: string | null;
}

type CommonHostFields = Pick<TelnetHostView, "name" | "group_id" | "tags" | "note" | "ai_notes" | "favorite">;
type SavedHostFields = CommonHostFields &
  Pick<TelnetHostView, "address" | "port" | "username" | "proxy_mode" | "proxy_id">;

export function commonHostForm(
  host: CommonHostFields | undefined,
  groupId: string | null,
  draft: HostDraft | undefined,
  fallbackName = "",
): CommonHostForm {
  return {
    name: host?.name ?? draft?.name ?? fallbackName,
    groupId: host ? host.group_id : groupId,
    tags: host?.tags ?? draft?.tags ?? [],
    note: host?.note ?? draft?.note ?? "",
    aiNotes: host?.ai_notes ?? draft?.aiNotes ?? "",
    favorite: host?.favorite ?? draft?.favorite ?? false,
  };
}

/**
 * A saved host's fields, else a draft's carried over from the other protocol, else a new host's: `fallback` holds what
 * a new host starts with.
 */
export function sharedHostForm(
  host: SavedHostFields | undefined,
  groupId: string | null,
  draft: HostDraft | undefined,
  fallback: { address?: string; port: string; username?: string },
): SharedHostForm {
  return {
    ...commonHostForm(host, groupId, draft, fallback.address),
    address: host?.address ?? draft?.address ?? fallback.address ?? "",
    port: host ? String(host.port) : (draft?.port ?? fallback.port),
    username: host?.username ?? draft?.username ?? fallback.username ?? "",
    password: host ? null : (draft?.password ?? ""),
    proxyMode: host?.proxy_mode ?? draft?.proxyMode ?? "device_default",
    proxyId: host?.proxy_id ?? draft?.proxyId ?? null,
  };
}

export function commonDraft({ name, tags, note, aiNotes, favorite }: CommonHostForm, from?: HostDraft): HostDraft {
  return { ...from, name, tags, note, aiNotes, favorite };
}

/**
 * What another protocol's editor starts from. A port left at this protocol's default gets that one's. `from` is the
 * draft this form itself started from.
 */
export function hostDraft(
  form: SharedHostForm,
  defaultPort: string,
  password: string,
  from: HostDraft | undefined,
): HostDraft {
  return {
    ...commonDraft(form, from),
    address: form.address,
    port: form.port.trim() === defaultPort ? undefined : form.port,
    username: form.username,
    password,
    proxyMode: form.proxyMode,
    proxyId: form.proxyId,
  };
}

/** A saved key, jump host or proxy the host names that no longer exists, deleted here or on another device. */
export const isDeleted = (saved: { id: string }[], id: string | null) => id !== null && !saved.some((x) => x.id === id);

export const proxyDeleted = (proxies: ProxyView[], form: { proxyMode: ProxyMode; proxyId: string | null }) =>
  form.proxyMode === "proxy" && isDeleted(proxies, form.proxyId);

export function validateHostFields(
  t: Tr,
  form: { name: string; address: string; port: string; aiNotes: string },
): { name?: string; address?: string; port?: string; aiNotes?: string } {
  const n = Number(form.port);
  return {
    name: nameProblem(t, form.name),
    address: form.address.trim() ? addressProblem(t, form.address) : t("hosts.err.addressRequired"),
    port: !/^\d+$/.test(form.port.trim()) || n < 1 || n > 65535 ? refusal(t, "port") : undefined,
    aiNotes: aiNotesProblem(t, form.aiNotes),
  };
}

export const nameProblem = (t: Tr, name: string) => (nameTooLong(name) ? refusal(t, "name") : undefined);

export const addressProblem = (t: Tr, address: string) => (addressInvalid(address) ? refusal(t, "address") : undefined);

/** The field says so itself; this only keeps the form from saving. */
export const aiNotesProblem = (t: Tr, aiNotes: string) =>
  byteCount(aiNotes) > HOST_NOTES_MAX_BYTES ? refusal(t, "ai_notes") : undefined;

/**
 * Why Rust refuses `field` of a host or a port forward. The forms check what they can before they save, and what they
 * can't comes back from the save: a key that sync deleted a moment ago, or a Telnet password that is too long.
 */
function refusal(t: Tr, field: string | null): string | undefined {
  switch (field) {
    case "name":
      return t("hosts.err.nameTooLong", { n: NAME_MAX_CHARS });
    case "address":
    case "bind_address":
    case "dest_host":
      return t("hosts.err.addressInvalid");
    case "port":
      return t("hosts.err.portInvalid");
    case "dest_port":
      return t("hosts.fwd.err.destPort");
    case "username":
    case "password":
      return t("hosts.err.credentialInvalid");
    case "key_id":
      return t("hosts.err.keyDeleted");
    case "jump_host_id":
      return t("hosts.err.jumpDeleted");
    case "proxy_id":
      return t("hosts.err.proxyDeleted");
    case "serial_port":
      return t("hosts.err.serialPortInvalid");
    case "baud_rate":
      return t("hosts.err.baudRateInvalid");
    case "ai_notes":
      return t("ai.instructions.tooLong", { max: HOST_NOTES_MAX_BYTES.toLocaleString(t.locale) });
    case "host":
      return t("hosts.err.tooLarge");
  }
}

export interface HostEditor<Form, Field extends string> {
  form: Form;
  errors: Partial<Record<Field, string>>;
  setErrors: (errors: Partial<Record<Field, string>>) => void;
  /** Changing a field clears its problem. */
  patch: (p: Partial<Form>, field?: Field) => void;
  saving: boolean;
  /**
   * Saves the host, then selects it in the list and leaves the editor. A failed save keeps the editor open.
   * Whoever left the editor meanwhile stays where they are, and reads of a failure in a toast.
   */
  persist: (saveHost: () => Promise<{ id: string }>, onError: (err: unknown) => void) => Promise<void>;
  goBack: () => void;
}

/**
 * Tells whether the user is still on the page shown now. A terminal tab in front of it doesn't count as leaving:
 * closing the tab would otherwise bring back the editor of a host that is saved already.
 */
function watchPage(): () => boolean {
  const { page } = useApp.getState();
  return () => useApp.getState().page === page;
}

export function saveProblem(t: Tr, err: unknown): string {
  const ae = toAppError(err);
  return (ae.code === "invalid_input" && refusal(t, ae.field)) || errorMessage(t, err);
}

/** The state the host editors share. `back` is the group the hosts page goes back to. */
export function useHostEditor<Form, Field extends string>(
  back: string | null,
  initial: () => Form,
): HostEditor<Form, Field> {
  const t = useT();
  const navigate = useApp((st) => st.navigate);
  const [form, setForm] = useState<Form>(initial);
  const [errors, setErrors] = useState<Partial<Record<Field, string>>>({});
  const [saving, setSaving] = useState(false);
  const live = useRef(true);
  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
    };
  }, []);
  const goBack = () => navigate({ kind: "hosts", group: back });
  const patch = (p: Partial<Form>, field?: Field) => {
    setForm((f) => ({ ...f, ...p }));
    if (field) setErrors((e) => (e[field] ? { ...e, [field]: undefined } : e));
  };
  const persist = async (saveHost: () => Promise<{ id: string }>, onError: (err: unknown) => void) => {
    const stillHere = watchPage();
    let saved: { id: string } | null = null;
    setSaving(true);
    try {
      saved = await saveHost();
      await useVaultData.getState().reload();
      if (!stillHere()) return;
      useHostsUi.getState().select([saved.id]);
      goBack();
    } catch (err) {
      const reason = saveProblem(t, err);
      if (live.current) onError(err);
      else toast(saved ? reason : t("hosts.err.notSaved", { reason }), "error", 6000);
      setSaving(false);
    }
  };
  return { form, errors, setErrors, patch, saving, persist, goBack };
}

export function handleHostSaveError<Field extends string>(
  t: Tr,
  err: unknown,
  fields: Record<string, Field>,
  showErrors: (errors: Partial<Record<Field, string>>) => void,
) {
  const ae = toAppError(err);
  const field = ae.code === "invalid_input" && ae.field ? fields[ae.field] : undefined;
  if (field) showErrors({ [field]: saveProblem(t, err) } as Partial<Record<Field, string>>);
  else toast(saveProblem(t, err), "error");
}

/** Saves the form, or gives the focus to its first field with a problem, whoever found it. */
export async function saveHostForm<Form, Field extends string>(
  t: Tr,
  { saving, setErrors, persist }: HostEditor<Form, Field>,
  {
    idPrefix,
    fields,
    backendFields,
    validate,
    save,
  }: {
    idPrefix: string;
    /** In the order the page shows them. */
    fields: readonly Field[];
    backendFields: Record<string, Field>;
    validate: () => Partial<Record<Field, string>>;
    save: () => Promise<{ id: string }>;
  },
) {
  if (saving) return;
  const showErrors = (e: Partial<Record<Field, string>>) => {
    setErrors(e);
    const first = fields.find((k) => e[k]);
    if (first) document.getElementById(`${idPrefix}-${first}`)?.focus();
  };
  const problems = validate();
  if (Object.values(problems).some(Boolean)) return showErrors(problems);
  await persist(save, (err) => handleHostSaveError(t, err, backendFields, showErrors));
}

/** Ctrl+S saves and Esc leaves an unchanged form; returns the page's handler for Enter, which saves from a field. */
export function useHostEditorShortcuts(form: unknown, save: () => Promise<void>, goBack: () => void) {
  const initialJson = useRef(JSON.stringify(form));
  const dirty = JSON.stringify(form) !== initialJson.current;
  const latest = useRef({ save, goBack, dirty });
  latest.current = { save, goBack, dirty };
  useEffect(() => {
    const onKey = (e: globalThis.KeyboardEvent) => {
      if (e.defaultPrevented || document.querySelector('[role="dialog"],[role="alertdialog"],[role="menu"]')) return;
      if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "s") {
        e.preventDefault();
        void latest.current.save();
      } else if (e.key === "Escape" && !latest.current.dirty) {
        latest.current.goBack();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  // Only from a single-line field: the tag input handles its own Enter. React also sends the keys of a
  // dialog opened from the page here, whose field saves the dialog instead.
  return (e: KeyboardEvent) => {
    const target = e.target as HTMLElement;
    if (
      e.key === "Enter" &&
      !isImeEvent(e) &&
      !e.defaultPrevented &&
      target.tagName === "INPUT" &&
      e.currentTarget.contains(target) &&
      target.getAttribute("type") !== "checkbox"
    ) {
      e.preventDefault();
      void save();
    }
  };
}

export function useDeleteHost(
  host: { id: string; name: string } | undefined,
  deleteHost: (id: string) => Promise<void>,
  goBack: () => void,
) {
  const t = useT();
  return async () => {
    if (!host) return;
    const ok = await confirm({
      title: t("hosts.deleteTitle", { name: host.name }),
      body: t("hosts.deleteBody"),
      confirmLabel: t("btn.delete"),
      danger: true,
    });
    if (!ok) return;
    const stillHere = watchPage();
    try {
      await deleteHost(host.id);
      await useVaultData.getState().reload();
      toast(t("hosts.deleted", { name: host.name }));
      if (stillHere()) goBack();
    } catch (err) {
      toast(errorMessage(t, err), "error");
    }
  };
}
