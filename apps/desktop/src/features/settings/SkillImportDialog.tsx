import { useId, useRef, useState, type ReactNode } from "react";
import {
  ErrorText,
  Group,
  HintText,
  Icon,
  Section,
  Sheet,
  SheetActions,
  SheetHeader,
  StatusLine,
  TextField,
  toast,
} from "@hatoba/ui";
import { formatBytes, useT, type MessageKey } from "@/i18n";
import { api, toAppError } from "@/ipc/api";
import type { AppError, SkillImportPreview, SkillIssue, SkillView } from "@/ipc/types";
import { cx } from "@/lib/cx";
import { describeIssue, nameProblemKey, skillNameProblem, sourceName, suggestSkillName } from "./skillsLogic";
import { SkillFiles, SkillLoadFailed, SkillRejection } from "./SkillParts";
import { useLiveLoad } from "./liveLoad";
import s from "./SkillsSection.module.css";

type Choice = "rename" | "replace";

/**
 * When the name is taken, the user replaces the saved skill or imports under a new name; the built-in
 * skill's name is never replaced, so the skill is imported under a new name.
 */
export function SkillImportDialog({
  path,
  takenNames,
  onClose,
  onImported,
}: {
  path: string;
  takenNames: string[];
  onClose: () => void;
  onImported: (skill: SkillView) => void;
}) {
  const t = useT();
  const ids = { form: useId(), rename: useId() };
  const [preview, setPreview] = useState<SkillImportPreview | null>(null);
  const [loadError, setLoadError] = useState<unknown>(null);
  const [choice, setChoice] = useState<Choice>("rename");
  const [newName, setNewName] = useState("");
  const [open, setOpen] = useState<Set<string>>(() => new Set());
  const [importing, setImporting] = useState(false);
  const [rejected, setRejected] = useState<AppError | null>(null);
  const live = useRef(true);

  const load = async () => {
    setLoadError(null);
    setPreview(null);
    try {
      const got = await api.skill_import_preview(path);
      if (!live.current) return;
      setPreview(got);
      setNewName(got.name ? suggestSkillName(got.name, takenNames) : "");
      setOpen(new Set());
    } catch (e) {
      if (live.current) setLoadError(e);
    }
  };

  useLiveLoad(live, load, [path]);

  const reserved = !!preview && preview.reserved_name && preview.issues.length === 0;
  const clash = !!preview && !reserved && preview.existing_id !== null && preview.issues.length === 0;
  const renameProblem = skillNameProblem(newName.trim(), takenNames);
  const renaming = reserved || (clash && choice === "rename");
  const canImport = !!preview && preview.issues.length === 0 && !importing && (!renaming || !renameProblem);

  const doImport = async () => {
    if (!preview || !canImport) return;
    setImporting(true);
    setRejected(null);
    try {
      const replacing = clash && choice === "replace";
      const skill = await api.skill_import(
        path,
        replacing ? preview.existing_id : null,
        renaming ? newName.trim() : null,
      );
      toast(
        t(replacing ? "aiSettings.skills.imp.replaced" : "aiSettings.skills.imp.done", { name: skill.name }),
        "success",
      );
      onImported(skill);
      onClose();
    } catch (e) {
      if (!live.current) return;
      setRejected(toAppError(e));
      setImporting(false);
    }
  };

  const issueText = (issue: SkillIssue): string => {
    const { kind, params } = describeIssue(issue);
    const shown: Record<string, string | number> = { ...params };
    if (kind === "file_too_large" || kind === "too_large") {
      for (const k of ["size", "bytes", "max"]) if (typeof shown[k] === "number") shown[k] = formatBytes(shown[k]);
    }
    return t(`aiSettings.skills.issue.${kind}` as MessageKey, shown);
  };

  const renameError = renaming && renameProblem ? t(`aiSettings.skills.err.${nameProblemKey(renameProblem)}`) : null;
  const renameField = (
    <div className={cx(s.stack, s.rename)}>
      <TextField
        id={ids.rename}
        mono
        autoFocus
        aria-label={t("aiSettings.skills.imp.newName")}
        value={newName}
        invalid={!!renameError}
        onChange={(e) => setNewName(e.target.value)}
      />
      {renameProblem !== "invalid" && <HintText>{t("aiSettings.skills.f.nameHint")}</HintText>}
      {renameError && <ErrorText className={s.problem}>{renameError}</ErrorText>}
    </div>
  );

  return (
    <Sheet
      width={720}
      onClose={importing ? undefined : onClose}
      closeOnBackdrop={false}
      footer={
        <SheetActions
          label={
            clash && choice === "replace" ? t("aiSettings.skills.imp.submitReplace") : t("aiSettings.skills.imp.submit")
          }
          busy={importing}
          disabled={!canImport}
          form={ids.form}
          onCancel={onClose}
        />
      }
    >
      <SheetHeader title={t("aiSettings.skills.imp.title")} subtitle={t("aiSettings.skills.imp.subtitle")} />

      {!preview && !loadError && (
        <StatusLine tone="progress" className={s.loading}>
          {t("aiSettings.skills.imp.loading", { source: sourceName(path) })}
        </StatusLine>
      )}
      {!!loadError && (
        <SkillLoadFailed failed={t("aiSettings.skills.imp.failed")} error={loadError} onRetry={() => void load()} />
      )}

      {preview && (
        <form
          id={ids.form}
          className={s.form}
          onSubmit={(e) => {
            e.preventDefault();
            void doImport();
          }}
        >
          {preview.issues.length > 0 && (
            <div className={s.issues} role="alert">
              <Icon name="warning-circle" />
              <div>
                <div className={s.issuesTitle}>{t("aiSettings.skills.imp.issuesTitle")}</div>
                <HintText className={s.note}>{t("aiSettings.skills.imp.issuesBody")}</HintText>
                <ul className={cx(s.issuesList, "selectable")}>
                  {preview.issues.map((issue, i) => (
                    <li key={i}>{issueText(issue)}</li>
                  ))}
                </ul>
              </div>
            </div>
          )}

          {(preview.name !== null || preview.description !== null) && (
            <Group>
              <div className={s.summary}>
                <span className={cx(s.summaryName, "selectable")}>{preview.name || "—"}</span>
                <span className={cx(s.summaryDescription, "selectable")}>{preview.description || "—"}</span>
              </div>
            </Group>
          )}

          {reserved && preview.name && (
            <Group>
              <div className={s.clash}>
                <div className={s.clashTitle}>{t("aiSettings.skills.imp.reservedTitle", { name: preview.name })}</div>
                {renameField}
              </div>
            </Group>
          )}

          {clash && preview.name && (
            <Group>
              <div
                className={s.clash}
                role="radiogroup"
                aria-label={t("aiSettings.skills.imp.clashTitle", { name: preview.name })}
              >
                <div className={s.clashTitle}>{t("aiSettings.skills.imp.clashTitle", { name: preview.name })}</div>
                <Radio checked={choice === "rename"} onSelect={() => setChoice("rename")}>
                  <span className={s.choiceLabel}>{t("aiSettings.skills.imp.rename")}</span>
                </Radio>
                {choice === "rename" && renameField}
                <Radio checked={choice === "replace"} onSelect={() => setChoice("replace")}>
                  <span className={s.choice}>
                    <span className={s.choiceLabel}>{t("aiSettings.skills.imp.replace")}</span>
                    <span className={s.choiceHint}>{t("aiSettings.skills.imp.replaceHint")}</span>
                  </span>
                </Radio>
              </div>
            </Group>
          )}

          {preview.body !== null && (
            <SkillFiles
              title={t("aiSettings.skills.imp.files")}
              body={preview.body}
              files={preview.files}
              open={open}
              setOpen={setOpen}
            />
          )}

          {preview.frontmatter_keys.length > 0 && (
            <HintText className={s.note}>
              {t("aiSettings.skills.imp.frontmatter", { keys: preview.frontmatter_keys.join(", ") })}
            </HintText>
          )}

          {preview.skipped.length > 0 && (
            <Section title={t("aiSettings.skills.imp.skipped")}>
              <HintText>{t("aiSettings.skills.imp.skippedBody")}</HintText>
              <Group>
                <ul className={cx(s.skippedList, "selectable")}>
                  {preview.skipped.map((p) => (
                    <li key={p}>{p}</li>
                  ))}
                </ul>
              </Group>
            </Section>
          )}

          {rejected && <SkillRejection error={rejected} />}
        </form>
      )}
    </Sheet>
  );
}

function Radio({ checked, onSelect, children }: { checked: boolean; onSelect: () => void; children: ReactNode }) {
  return (
    <button type="button" role="radio" aria-checked={checked} className={s.radio} onClick={onSelect}>
      <span className={cx(s.radioDot, checked && s.radioDotOn)} aria-hidden />
      {children}
    </button>
  );
}
