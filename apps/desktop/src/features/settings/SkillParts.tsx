import type { Dispatch, SetStateAction } from "react";
import { Button, DisclosureCaret, ErrorText, Group, HintText, LinkButton, Section } from "@hatoba/ui";
import { errorMessage } from "@/app/errors";
import { formatBytes, useT } from "@/i18n";
import type { AppError, SkillFileView } from "@/ipc/types";
import { byteCount } from "@/lib/bytes";
import { cx } from "@/lib/cx";
import { SKILL_FILE_MAX_BYTES, SKILL_MD } from "./skillsLogic";
import s from "./SkillsSection.module.css";

/** Why a skill didn't load, and a way to try again. */
export function SkillLoadFailed({ failed, error, onRetry }: { failed: string; error: unknown; onRetry: () => void }) {
  const t = useT();
  return (
    <div className={s.loadFailed}>
      <ErrorText className={s.problem}>
        {failed} {errorMessage(t, error)}
      </ErrorText>
      <Button size="sm" onClick={onRetry}>
        {t("btn.retry")}
      </Button>
    </div>
  );
}

/** Why the backend turned the skill down, with its detail selectable to copy. */
export function SkillRejection({ error }: { error: AppError }) {
  const t = useT();
  return (
    <ErrorText className={s.problem}>
      {errorMessage(t, error)}
      {error.detail && <div className={cx(s.detail, "selectable")}>{error.detail}</div>}
    </ErrorText>
  );
}

/** A skill's SKILL.md and its other files, each folded or open. */
export function SkillFiles({
  title,
  body,
  files,
  open,
  setOpen,
}: {
  title: string;
  body: string;
  files: SkillFileView[];
  open: Set<string>;
  setOpen: Dispatch<SetStateAction<Set<string>>>;
}) {
  const t = useT();
  const allPaths = [SKILL_MD, ...files.map((f) => f.path)];
  const allOpen = allPaths.every((p) => open.has(p));
  const toggle = (p: string) =>
    setOpen((o) => {
      const next = new Set(o);
      if (!next.delete(p)) next.add(p);
      return next;
    });
  return (
    <Section title={title}>
      <div className={s.blockBar}>
        <HintText>{t("aiSettings.skills.fileCount", { n: allPaths.length })}</HintText>
        <LinkButton onClick={() => setOpen(new Set(allOpen ? [] : allPaths))}>
          {allOpen ? t("aiSettings.skills.imp.collapseAll") : t("aiSettings.skills.imp.expandAll")}
        </LinkButton>
      </div>
      <Group>
        <ContentBlock path={SKILL_MD} content={body} open={open.has(SKILL_MD)} onToggle={() => toggle(SKILL_MD)} />
        {files.map((f) => (
          <ContentBlock
            key={f.path}
            path={f.path}
            content={f.content}
            open={open.has(f.path)}
            onToggle={() => toggle(f.path)}
          />
        ))}
      </Group>
    </Section>
  );
}

function ContentBlock({
  path,
  content,
  open,
  onToggle,
}: {
  path: string;
  content: string;
  open: boolean;
  onToggle: () => void;
}) {
  const t = useT();
  const bytes = byteCount(content);
  return (
    <div className={s.block}>
      {/* eslint-disable-next-line no-restricted-syntax -- a file's row, with its size at the end */}
      <button
        type="button"
        className={s.blockHead}
        aria-expanded={open}
        aria-label={t("aiSettings.skills.file.toggle", { path })}
        onClick={onToggle}
      >
        <DisclosureCaret open={open} className={s.blockCaret} />
        <span className={s.blockPath}>{path}</span>
        <span className={cx(s.size, bytes > SKILL_FILE_MAX_BYTES && s.counterOver)}>{formatBytes(bytes)}</span>
      </button>
      {open && (
        <pre className={cx(s.content, "selectable", content === "" && s.contentEmpty)} tabIndex={0}>
          {content === "" ? t("aiSettings.skills.imp.noContent") : content}
        </pre>
      )}
    </div>
  );
}
