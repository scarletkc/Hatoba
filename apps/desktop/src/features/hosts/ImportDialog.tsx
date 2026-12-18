import { useEffect, useMemo, useState } from "react";
import { Button, Checkbox, ErrorText, FooterSpacer, Icon, Sheet, SheetHeader, Spinner, toast } from "@hatoba/ui";
import { useVaultData } from "@/app/data";
import { errorMessage } from "@/app/errors";
import { useApp } from "@/app/store";
import { useT } from "@/i18n";
import { api, toAppError } from "@/ipc/api";
import type { ImportPreview, ImportResult, ImportSource } from "@/ipc/types";
import { cx } from "@/lib/cx";
import { pickOpenPath } from "@/lib/native";
import { ImportActions, usePicked } from "./ImportActions";
import { ImportWarnings } from "./ImportWarnings";
import s from "./ImportDialog.module.css";

export const IMPORT_APPS = {
  xshell: "Xshell",
  finalshell: "FinalShell",
  mobaxterm: "MobaXterm",
  putty: "PuTTY",
  securecrt: "SecureCRT",
  tabby: "Tabby",
} satisfies Record<Exclude<ImportSource, "ssh_config">, string>;

type Choice = { directory: true } | { extensions: string[] };

const CHOOSE: Record<ImportSource, Choice[]> = {
  ssh_config: [],
  xshell: [{ extensions: ["xts"] }, { directory: true }],
  finalshell: [{ directory: true }],
  mobaxterm: [{ extensions: ["mxtsessions", "ini"] }],
  putty: [{ extensions: ["reg"] }],
  securecrt: [{ extensions: ["xml"] }, { directory: true }],
  tabby: [{ extensions: ["yaml", "yml"] }],
};

const fileName = (path: string) => path.split(/[\\/]/).pop() || path;

/**
 * Their private keys are imported only when the user ticks the separate option, which lists the files
 * it reads.
 */
export function ImportDialog({ source, onClose }: { source: ImportSource; onClose: () => void }) {
  const t = useT();
  const platform = useApp((st) => st.info.platform);
  const app = source === "ssh_config" ? null : IMPORT_APPS[source];
  const [path, setPath] = useState<string | null>(null);
  const [preview, setPreview] = useState<ImportPreview | null>(null);
  const [error, setError] = useState<string | null>(null);
  const { picked, setPicked, toggle } = usePicked();
  const [importKeys, setImportKeys] = useState(false);
  const [busy, setBusy] = useState(false);
  const [incomplete, setIncomplete] = useState<ImportResult | null>(null);

  const describe = (e: unknown) =>
    app && toAppError(e).code === "invalid_input" ? t("hosts.import.unreadable", { app }) : errorMessage(t, e);

  useEffect(() => {
    let cancelled = false;
    setPreview(null);
    setError(null);
    // Ids and key files belong to the sessions they were read from.
    setPicked(new Set());
    setImportKeys(false);
    api
      .hosts_import_preview(source, path)
      .then((found) => {
        if (cancelled) return;
        setPreview(found);
        setPicked(new Set(found.candidates.filter((c) => !c.exists).map((c) => c.id)));
      })
      .catch((e) => !cancelled && setError(describe(e)));
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [source, path]);

  const items = preview?.candidates ?? null;
  // `~/.ssh/config` is named as on the user's system; another client's sessions where they were read.
  const location = app ? preview?.location : platform === "windows" ? "%USERPROFILE%\\.ssh\\config" : "~/.ssh/config";

  const keyFiles = useMemo(
    () => [
      ...new Set(
        (items ?? []).filter((c) => picked.has(c.id) && c.identity_file_found).flatMap((c) => c.identity_file ?? []),
      ),
    ],
    [items, picked],
  );

  const chooseOther = async (choice: Choice) => {
    if (!app) return;
    const chosen = await pickOpenPath(
      "directory" in choice
        ? { directory: true }
        : { filter: { name: t("hosts.import.filter", { app }), extensions: choice.extensions } },
    ).catch(() => null);
    if (chosen) setPath(chosen);
  };

  const submit = async () => {
    setBusy(true);
    try {
      // Only the files listed here are read, even if the sessions changed since the preview.
      const result = await api.hosts_import(source, path, [...picked], importKeys ? keyFiles : []);
      const complete = result.warnings.length === 0;
      if (complete) onClose();
      else setIncomplete(result);
      await useVaultData.getState().reload();
      if (complete) toast(t("hosts.import.done", { n: result.hosts_created }), "success");
    } catch (e) {
      setError(describe(e));
      setBusy(false);
    }
  };

  const none = () => {
    if (!app) return t("hosts.import.none", { path: location ?? "" });
    if (preview?.encrypted) return t("hosts.import.encrypted", { app });
    return location ? t("hosts.import.noneAt", { app, path: location }) : t("hosts.import.noneHere", { app });
  };

  if (incomplete) {
    return (
      // Nothing shows these again, so a click beside the sheet doesn't close it.
      <Sheet
        onClose={onClose}
        closeOnBackdrop={false}
        footer={
          <>
            <FooterSpacer />
            <Button variant="primary" autoFocus onClick={onClose}>
              {t("btn.done")}
            </Button>
          </>
        }
      >
        <SheetHeader
          title={t("hosts.import.done", { n: incomplete.hosts_created })}
          subtitle={t("hosts.import.warnings")}
        />
        <ImportWarnings warnings={incomplete.warnings} app={app} />
      </Sheet>
    );
  }

  return (
    <Sheet
      onClose={busy ? undefined : onClose}
      footer={
        <ImportActions
          pickable={items?.map((c) => c.id) ?? []}
          picked={picked}
          setPicked={setPicked}
          label={t("hosts.import.submit", { n: picked.size })}
          busy={busy}
          ready={!!items}
          onImport={() => void submit()}
          onCancel={onClose}
        >
          {CHOOSE[source].map((choice) => (
            <Button
              key={"directory" in choice ? "folder" : "file"}
              size="sm"
              disabled={busy}
              onClick={() => void chooseOther(choice)}
            >
              {"directory" in choice ? t("hosts.import.chooseFolder") : t("hosts.import.chooseFile")}
            </Button>
          ))}
        </ImportActions>
      }
    >
      <SheetHeader
        title={app ? t("hosts.import.titleFrom", { app }) : t("hosts.import.title")}
        subtitle={
          location && (!app || (items && items.length > 0)) ? t("hosts.import.subtitle", { path: location }) : undefined
        }
      />
      {error && <ErrorText icon="warning-circle">{error}</ErrorText>}
      {!items && !error && (
        <div className={s.note}>
          <Spinner /> {app ? t("hosts.import.loadingFrom", { app }) : t("hosts.import.loading")}
        </div>
      )}
      {items && items.length === 0 && <div className={s.note}>{none()}</div>}
      {items && items.length > 0 && (
        <div className={s.list} role="group">
          {items.map((c) => (
            <div key={c.id} className={s.item}>
              <Checkbox checked={picked.has(c.id)} onChange={(on) => toggle(c.id, on)}>
                <span className={s.alias}>{c.name}</span>
              </Checkbox>
              <span className={s.target}>
                {c.username && <span className={s.dim}>{c.username}@</span>}
                {c.address}
                <span className={s.dim}>:{c.port}</span>
              </span>
              {c.folder && (
                <span className={s.via} title={`${t("hosts.f.group")}: ${c.folder}`}>
                  <Icon name="folder-simple" />
                  <span className={s.chipText}>{c.folder}</span>
                </span>
              )}
              {c.jump && (
                <span className={s.via} title={t("hosts.viaTitle", { name: c.jump })}>
                  <Icon name="path" />
                  <span className={s.chipText}>{c.jump}</span>
                </span>
              )}
              {c.proxy && (
                <span className={s.via} title={`${t("hosts.f.proxy")}: ${c.proxy}`}>
                  <Icon name="globe" />
                  <span className={s.chipText}>{c.proxy}</span>
                </span>
              )}
              {c.identity_file && (
                <span
                  className={cx(s.via, !c.identity_file_found && s.missing)}
                  title={
                    c.identity_file_found ? c.identity_file : t("hosts.import.keyMissing", { path: c.identity_file })
                  }
                >
                  <Icon name="key" />
                  <span className={s.chipText}>{fileName(c.identity_file)}</span>
                </span>
              )}
              {app && c.kept_key !== null && !c.identity_file && (
                <span className={s.skipped} title={c.kept_key || undefined}>
                  <Icon name="key" />
                  {t("hosts.import.keyKept", { app })}
                </span>
              )}
              {c.skipped_proxy && (
                <span className={s.skipped} title={c.skipped_proxy}>
                  <Icon name="warning" />
                  {app ? t("hosts.import.proxySkipped") : t("hosts.import.proxyCommand")}
                </span>
              )}
              <span className={s.spacer} />
              {c.exists && <span className={s.exists}>{t("hosts.import.exists")}</span>}
            </div>
          ))}
        </div>
      )}
      {app && items && items.length > 0 && <p className={s.keysNote}>{t("hosts.import.passwordsNote")}</p>}
      {keyFiles.length > 0 && (
        <div className={s.keys}>
          <Checkbox checked={importKeys} onChange={setImportKeys}>
            {t("hosts.import.keys", { n: keyFiles.length })}
          </Checkbox>
          <p className={s.keysNote}>{t("hosts.import.keysNote")}</p>
          <ul className={s.keyFiles}>
            {keyFiles.map((f) => (
              <li key={f}>{f}</li>
            ))}
          </ul>
        </div>
      )}
    </Sheet>
  );
}
