import { useState } from "react";
import { Button, ErrorText, Icon, Segmented, StatusLine, TextField } from "@hatoba/ui";
import { enterUnlocked } from "@/app/boot";
import { errorMessage } from "@/app/errors";
import { workspace } from "@/app/parts";
import { deployError } from "@/features/sync/syncUtils";
import { useT } from "@/i18n";
import { api, appError, toAppError } from "@/ipc/api";
import type { AppError, SyncConfigInput } from "@/ipc/types";
import { usePasswordForm } from "@/lib/passwordForm";
import { checkSyncUrl } from "@/lib/syncUrl";
import { WizardActions, WizardCard } from "./WizardCard";
import s from "./RestoreVault.module.css";

/** `server` is a self-hosted sync server, reached like a Worker. */
type Method = "worker" | "server" | "d1";
type TestStatus = { state: "idle" } | { state: "running" } | { state: "ok" | "warn" | "error"; text: string };

export function RestoreConnect({
  steps,
  onBack,
  onConnected,
}: {
  steps: string[];
  onBack: () => void;
  onConnected: (config: SyncConfigInput) => void;
}) {
  const t = useT();
  const [method, setMethod] = useState<Method>("worker");
  const [url, setUrl] = useState("");
  const [accountId, setAccountId] = useState("");
  const [databaseId, setDatabaseId] = useState("");
  const [apiToken, setApiToken] = useState("");
  const [status, setStatus] = useState<TestStatus>({ state: "idle" });
  /** The field of the config that can't be used, and why. */
  const [invalid, setInvalid] = useState<{ field: string; text: string } | null>(null);

  const reset = () => {
    setStatus({ state: "idle" });
    setInvalid(null);
  };

  const byUrl = method !== "d1";
  const buildConfig = (): SyncConfigInput | null => {
    if (byUrl) {
      const checked = checkSyncUrl(url, method === "server");
      if ("problem" in checked) {
        setInvalid({ field: "url", text: t(checked.problem) });
        return null;
      }
      return { kind: "worker", url: checked.url, setup_token: null };
    }
    if (!accountId.trim() || !databaseId.trim() || !apiToken.trim()) return null;
    return { kind: "d1", account_id: accountId.trim(), database_id: databaseId.trim(), api_token: apiToken.trim() };
  };

  const filled = byUrl
    ? url.trim() !== ""
    : accountId.trim() !== "" && databaseId.trim() !== "" && apiToken.trim() !== "";
  const ready = status.state === "ok";

  const showFailure = (error: AppError) => {
    const text = byUrl ? errorMessage(t, error) : deployError(t, error);
    const field = error.code === "invalid_input" ? error.field : null;
    setInvalid(field ? { field, text } : null);
    setStatus(field ? { state: "idle" } : { state: "error", text });
  };

  const test = async () => {
    const config = buildConfig();
    if (!config) return;
    setStatus({ state: "running" });
    try {
      const r = await api.sync_test(config);
      if (!r.ok) {
        showFailure(r.error ?? appError("sync", ""));
      } else if (!r.initialized) {
        setStatus({ state: "warn", text: t("err.remote_not_initialized") });
      } else {
        const base = t("vault.restore.found");
        setStatus({ state: "ok", text: r.latency_ms !== null ? `${base} · ${r.latency_ms} ms` : base });
      }
    } catch (e) {
      showFailure(toAppError(e));
    }
  };

  const submit = () => {
    if (!ready) return void test();
    const config = buildConfig();
    if (config) onConnected(config);
  };

  return (
    <WizardCard
      steps={steps}
      current={2}
      title={t("vault.restore.title")}
      body={t("vault.restore.body")}
      onSubmit={submit}
      footer={<WizardActions disabled={!ready} submitLabel={t("btn.continue")} onBack={onBack} />}
    >
      <div className={s.field}>
        <span className={s.label}>{t("vault.restore.method")}</span>
        <Segmented
          ariaLabel={t("vault.restore.method")}
          value={method}
          onChange={(m) => {
            setMethod(m);
            reset();
          }}
          options={[
            { value: "worker", label: t("vault.restore.worker"), icon: "cloud-arrow-up" },
            { value: "server", label: t("vault.restore.server"), icon: "hard-drives" },
            { value: "d1", label: t("vault.restore.d1"), icon: "database" },
          ]}
        />
      </div>

      {byUrl ? (
        <div className={s.field}>
          <label className={s.label} htmlFor="restore-url">
            {t(method === "server" ? "vault.restore.serverUrl" : "vault.restore.workerUrl")}
          </label>
          <TextField
            id="restore-url"
            large
            mono
            autoFocus
            inputMode="url"
            placeholder={t(
              method === "server" ? "vault.restore.serverUrlPlaceholder" : "vault.restore.workerUrlPlaceholder",
            )}
            value={url}
            invalid={invalid?.field === "url"}
            trailing={
              status.state === "ok" ? <Icon name="check-circle" fill size={16} color="var(--green)" /> : undefined
            }
            onChange={(e) => {
              setUrl(e.target.value);
              reset();
            }}
          />
          {invalid?.field === "url" && <ErrorText>{invalid.text}</ErrorText>}
        </div>
      ) : (
        <>
          <div className={s.field}>
            <label className={s.label} htmlFor="restore-account">
              {t("vault.restore.accountId")}
            </label>
            <TextField
              id="restore-account"
              large
              mono
              autoFocus
              value={accountId}
              invalid={invalid?.field === "account_id"}
              onChange={(e) => (setAccountId(e.target.value), reset())}
            />
            {invalid?.field === "account_id" && <ErrorText>{invalid.text}</ErrorText>}
          </div>
          <div className={s.field}>
            <label className={s.label} htmlFor="restore-database">
              {t("vault.restore.databaseId")}
            </label>
            <TextField
              id="restore-database"
              large
              mono
              value={databaseId}
              invalid={invalid?.field === "database_id"}
              onChange={(e) => (setDatabaseId(e.target.value), reset())}
            />
            {invalid?.field === "database_id" && <ErrorText>{invalid.text}</ErrorText>}
          </div>
          <div className={s.field}>
            <label className={s.label} htmlFor="restore-token">
              {t("vault.restore.apiToken")}
            </label>
            <TextField
              id="restore-token"
              large
              secret
              value={apiToken}
              onChange={(e) => (setApiToken(e.target.value), reset())}
            />
          </div>
        </>
      )}

      <div className={s.testRow}>
        <Button icon="plugs-connected" disabled={!filled} busy={status.state === "running"} onClick={() => void test()}>
          {t("vault.restore.test")}
        </Button>
        <div className={s.status} role="status">
          {status.state === "running" && <StatusLine tone="progress">{t("vault.restore.testing")}</StatusLine>}
          {(status.state === "ok" || status.state === "warn" || status.state === "error") && (
            <StatusLine tone={status.state === "ok" ? "success" : status.state === "warn" ? "warning" : "error"}>
              {status.text}
            </StatusLine>
          )}
        </div>
      </div>
    </WizardCard>
  );
}

export function RestorePassword({
  steps,
  config,
  onBack,
}: {
  steps: string[];
  config: SyncConfigInput;
  onBack: () => void;
}) {
  const t = useT();
  const { password, setPassword, busy, error, setError, submit } = usePasswordForm(async (entered, clear) => {
    workspace.preload();
    await api.vault_restore_from_cloud(config, entered);
    clear();
    await enterUnlocked();
  });

  return (
    <WizardCard
      steps={steps}
      current={3}
      title={t("vault.field.master")}
      body={t("vault.restore.passwordHint")}
      onSubmit={() => void submit()}
      footer={
        <>
          {busy && <span className={s.busyText}>{t("vault.restore.busy")}</span>}
          <WizardActions busy={busy} disabled={!password} submitLabel={t("vault.restore.submit")} onBack={onBack} />
        </>
      }
    >
      <div className={s.field}>
        <label className={s.label} htmlFor="restore-password">
          {t("vault.field.master")}
        </label>
        <TextField
          id="restore-password"
          large
          secret
          autoFocus
          autoComplete="current-password"
          readOnly={busy}
          invalid={!!error}
          value={password}
          onChange={(e) => {
            setPassword(e.target.value);
            setError(null);
          }}
        />
      </div>
      {error && <ErrorText icon="warning-circle">{error}</ErrorText>}
    </WizardCard>
  );
}
