import { useEffect, useId, useMemo, useState } from "react";
import { Button, Checkbox, Chip, ErrorText, FooterSpacer, Sheet, SheetHeader, Spinner, toast } from "@hatoba/ui";
import { errorMessage } from "@/app/errors";
import { useApp } from "@/app/store";
import { useT } from "@/i18n";
import { api } from "@/ipc/api";
import type { KnownHostsImportPreview } from "@/ipc/types";
import { hostPort } from "@/lib/address";
import { pickOpenPath } from "@/lib/native";
import { hostKeyTypeLabel } from "./keyUtils";
import s from "./KnownHostsImport.module.css";

/** The host keys OpenSSH trusts, from `~/.ssh/known_hosts` or a file the user chooses. */
export function KnownHostsImportDialog({ onClose, onDone }: { onClose: () => void; onDone: () => void }) {
  const t = useT();
  const platform = useApp((st) => st.info.platform);
  const [path, setPath] = useState<string | null>(null);
  const [preview, setPreview] = useState<KnownHostsImportPreview | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const rowIds = useId();
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let cancelled = false;
    setPreview(null);
    setError(null);
    setPicked(new Set());
    api
      .known_hosts_import_preview(path)
      .then((found) => {
        if (cancelled) return;
        setPreview(found);
        setPicked(new Set(found.candidates.filter((c) => c.status === "new").map((c) => c.id)));
      })
      .catch((e) => !cancelled && setError(errorMessage(t, e)));
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [path]);

  const items = preview?.candidates ?? null;
  const open = useMemo(() => (items ?? []).filter((c) => c.status === "new"), [items]);
  const allPicked = open.length > 0 && open.every((c) => picked.has(c.id));
  // The default file is named as on the user's system; a chosen one by its path.
  const location = path ?? (platform === "windows" ? "%USERPROFILE%\\.ssh\\known_hosts" : "~/.ssh/known_hosts");

  const toggle = (id: string, on: boolean) =>
    setPicked((prev) => {
      const next = new Set(prev);
      if (on) next.add(id);
      else next.delete(id);
      return next;
    });

  // known_hosts has no extension to filter by.
  const chooseFile = async () => {
    const chosen = await pickOpenPath({}).catch(() => null);
    if (chosen) setPath(chosen);
  };

  const submit = async () => {
    setBusy(true);
    try {
      const n = await api.known_hosts_import(path, [...picked]);
      onClose();
      onDone();
      toast(t("keys.known.import.done", { n }), "success");
    } catch (e) {
      setError(errorMessage(t, e));
      setBusy(false);
    }
  };

  return (
    <Sheet
      onClose={busy ? undefined : onClose}
      footer={
        <>
          {open.length > 0 && (
            <Button size="sm" onClick={() => setPicked(allPicked ? new Set() : new Set(open.map((c) => c.id)))}>
              {allPicked ? t("hosts.import.selectNone") : t("hosts.import.selectAll")}
            </Button>
          )}
          <Button size="sm" disabled={busy} onClick={() => void chooseFile()}>
            {t("keys.import.chooseFile")}
          </Button>
          <FooterSpacer />
          <Button onClick={onClose} disabled={busy}>
            {t("btn.cancel")}
          </Button>
          <Button variant="primary" busy={busy} disabled={!items || picked.size === 0} onClick={() => void submit()}>
            {t("keys.known.import.submit", { n: picked.size })}
          </Button>
        </>
      }
    >
      <SheetHeader
        title={t("keys.known.import.title")}
        subtitle={
          items
            ? t(open.length > 0 ? "keys.known.import.subtitle" : "keys.known.import.none", { path: location })
            : undefined
        }
      />
      {error && <ErrorText icon="warning-circle">{error}</ErrorText>}
      {!preview && !error && (
        <div className={s.note}>
          <Spinner /> {t("keys.known.import.loading", { path: location })}
        </div>
      )}
      {items && items.length > 0 && (
        <div className={s.list} role="group">
          {items.map((c, i) => {
            const name = hostPort(c.host, c.port);
            const at = `${rowIds}-${i}`;
            return (
              <div key={c.id} className={s.item}>
                <Checkbox
                  checked={picked.has(c.id)}
                  disabled={c.status !== "new"}
                  onChange={(on) => toggle(c.id, on)}
                  describedBy={`${at}-type ${at}-fp ${at}-status`}
                >
                  <span title={name}>{name}</span>
                </Checkbox>
                <span>
                  <Chip mono title={c.fingerprint}>
                    <span id={`${at}-type`}>{hostKeyTypeLabel(c.key_type)}</span>
                  </Chip>
                  {/* A server can list several keys: read out which one, since the tooltip needs a mouse. */}
                  <span id={`${at}-fp`} hidden>
                    {c.fingerprint}
                  </span>
                </span>
                <span id={`${at}-status`}>
                  {c.status === "trusted" && <span className={s.status}>{t("keys.known.import.trusted")}</span>}
                  {c.status === "differs" && (
                    <span className={s.status} title={t("keys.known.import.differsTitle")}>
                      {t("keys.known.import.differs")}
                    </span>
                  )}
                </span>
              </div>
            );
          })}
        </div>
      )}
      {preview && (preview.hashed > 0 || preview.skipped > 0) && (
        <div className={s.left}>
          {preview.hashed > 0 && <p>{t("keys.known.import.hashed", { n: preview.hashed })}</p>}
          {preview.skipped > 0 && <p>{t("keys.known.import.skipped", { n: preview.skipped })}</p>}
        </div>
      )}
    </Sheet>
  );
}
