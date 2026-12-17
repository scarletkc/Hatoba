import { useState } from "react";
import { Button, FooterSpacer, Group, Sheet, SheetHeader } from "@hatoba/ui";
import { useT } from "@/i18n";
import type { BuiltinSkillView } from "@/ipc/types";
import { cx } from "@/lib/cx";
import { SkillFiles } from "./SkillParts";
import { SKILL_MD } from "./skillsLogic";
import s from "./SkillsSection.module.css";

export function BuiltinSkillDialog({ skill, onClose }: { skill: BuiltinSkillView; onClose: () => void }) {
  const t = useT();
  const [open, setOpen] = useState<Set<string>>(() => new Set([SKILL_MD]));

  return (
    <Sheet
      width={720}
      onClose={onClose}
      footer={
        <>
          <FooterSpacer />
          <Button variant="primary" onClick={onClose}>
            {t("btn.close")}
          </Button>
        </>
      }
    >
      <SheetHeader title={t("aiSettings.skills.builtin.title")} subtitle={t("aiSettings.skills.builtin.subtitle")} />
      <div className={s.form}>
        <Group>
          <div className={s.summary}>
            <span className={cx(s.summaryName, "selectable")}>{skill.name}</span>
            <span className={cx(s.summaryDescription, "selectable")}>{skill.description}</span>
          </div>
        </Group>
        <SkillFiles
          title={t("aiSettings.skills.files")}
          body={skill.body}
          files={skill.files}
          open={open}
          setOpen={setOpen}
        />
      </div>
    </Sheet>
  );
}
