import { Icon } from "@hatoba/ui";
import { useT } from "@/i18n";
import type { ImportCandidate } from "@/ipc/types";
import { bracketHost } from "@/lib/address";
import s from "./ImportDialog.module.css";

/** Where a session connects and its folder, which tell apart sessions with the same name. */
export function CandidateLocation({ candidate: c }: { candidate: ImportCandidate }) {
  const t = useT();
  return (
    <>
      <span className={s.target}>
        {c.username && <span className={s.dim}>{c.username}@</span>}
        {bracketHost(c.address)}
        <span className={s.dim}>:{c.port}</span>
      </span>
      {c.folder && (
        <span className={s.via} title={`${t("hosts.f.group")}: ${c.folder}`}>
          <Icon name="folder-simple" />
          <span className={s.chipText}>{c.folder}</span>
        </span>
      )}
    </>
  );
}
