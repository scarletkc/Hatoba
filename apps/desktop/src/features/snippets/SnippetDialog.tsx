import { useEffect, useId, useRef, useState } from "react";
import { ErrorText, FormRow, FormSheet, Group, TagInput, TextArea, TextField } from "@hatoba/ui";
import { useVaultData } from "@/app/data";
import { errorMessage } from "@/app/errors";
import { useT, type MessageKey } from "@/i18n";
import { api } from "@/ipc/api";
import type { SnippetView } from "@/ipc/types";
import s from "./SnippetDialog.module.css";

const NAME_MAX_CHARS = 128;
const COMMAND_MAX_BYTES = 16 * 1024;
const LABEL_COLUMN = "96px minmax(0,1fr)";

type Errors = { name?: MessageKey; command?: MessageKey; general?: string };

/** The name a command saved from a terminal starts with, selected so that typing replaces it. */
function nameFor(command: string): string {
  return Array.from(command.trim().split("\n")[0]).slice(0, NAME_MAX_CHARS).join("");
}

function problems(name: string, command: string): Errors {
  const e: Errors = {};
  if (!name.trim()) e.name = "snippets.err.name";
  else if (Array.from(name.trim()).length > NAME_MAX_CHARS) e.name = "snippets.err.nameLong";
  if (!command.trim()) e.command = "snippets.err.command";
  else if (new TextEncoder().encode(command).length > COMMAND_MAX_BYTES) e.command = "snippets.err.commandLong";
  return e;
}

export function SnippetDialog({
  snippet,
  command: initialCommand = "",
  onClose,
  onSaved,
}: {
  /** `null` adds a snippet, starting with `command`. */
  snippet: SnippetView | null;
  command?: string;
  onClose: () => void;
  onSaved: (saved: SnippetView) => void;
}) {
  const t = useT();
  const ids = { name: useId(), command: useId() };
  const nameRef = useRef<HTMLInputElement>(null);
  const snippets = useVaultData((st) => st.snippets);
  const [name, setName] = useState(snippet?.name ?? nameFor(initialCommand));
  const [command, setCommand] = useState(snippet?.command ?? initialCommand);
  const [tags, setTags] = useState<string[]>(snippet?.tags ?? []);
  const [errors, setErrors] = useState<Errors>({});
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    nameRef.current?.focus();
    if (!snippet) nameRef.current?.select();
  }, [snippet]);

  const submit = async () => {
    if (busy) return;
    const e = problems(name, command);
    setErrors(e);
    if (e.name || e.command) {
      document.getElementById(e.name ? ids.name : ids.command)?.focus();
      return;
    }
    setBusy(true);
    try {
      const saved = await api.snippet_save({ id: snippet?.id ?? null, name: name.trim(), command, tags });
      await useVaultData.getState().reload();
      onSaved(saved);
    } catch (err) {
      setErrors({ general: errorMessage(t, err) });
      setBusy(false);
    }
  };

  return (
    <FormSheet
      width={520}
      title={snippet ? t("snippets.dialog.editTitle") : t("snippets.dialog.addTitle")}
      submitLabel={snippet ? t("btn.save") : t("snippets.dialog.add")}
      busy={busy}
      className={s.form}
      onSubmit={() => void submit()}
      onClose={onClose}
    >
      <Group>
        <FormRow
          label={t("snippets.f.name")}
          htmlFor={ids.name}
          columns={LABEL_COLUMN}
          error={errors.name && t(errors.name)}
        >
          <TextField
            id={ids.name}
            ref={nameRef}
            value={name}
            invalid={!!errors.name}
            placeholder={t("snippets.f.namePlaceholder")}
            onChange={(e) => {
              setName(e.target.value);
              setErrors((all) => ({ ...all, name: undefined }));
            }}
          />
        </FormRow>
        <FormRow label={t("snippets.f.command")} htmlFor={ids.command} columns={LABEL_COLUMN} top>
          <div className={s.stack}>
            <TextArea
              id={ids.command}
              className={s.command}
              value={command}
              aria-invalid={!!errors.command}
              onChange={(e) => {
                setCommand(e.target.value);
                setErrors((all) => ({ ...all, command: undefined }));
              }}
            />
            {errors.command && <ErrorText>{t(errors.command)}</ErrorText>}
          </div>
        </FormRow>
        <FormRow label={t("snippets.f.tags")} columns={LABEL_COLUMN}>
          <TagInput
            value={tags}
            placeholder={t("hosts.f.addTag")}
            suggestions={[...new Set(snippets.flatMap((x) => x.tags))].sort()}
            onChange={setTags}
          />
        </FormRow>
      </Group>
      {errors.general && <ErrorText>{errors.general}</ErrorText>}
    </FormSheet>
  );
}
