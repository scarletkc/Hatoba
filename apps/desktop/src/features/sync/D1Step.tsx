import { useEffect, useId, useRef } from "react";
import { Button, ErrorText, PopupSelect, StatusLine, TextField, isImeEvent } from "@hatoba/ui";
import { Field } from "@/features/keys/Field";
import { useT } from "@/i18n";
import { api, appError, toAppError } from "@/ipc/api";
import type { AppError, SyncConfigInput } from "@/ipc/types";
import { DeployErrorLink } from "./DeployStep";
import { deployError } from "./syncUtils";
import { EMPTY_D1, type D1Form, type Probe } from "./wizardTypes";
import { BackContinue, WizardFrame, WizardTitle } from "./WizardFrame";
import s from "./Wizard.module.css";

export function D1Step({
  form,
  update,
  onBack,
  onNext,
}: {
  form: D1Form;
  update: (patch: Partial<D1Form>) => void;
  onBack: () => void;
  onNext: (config: SyncConfigInput, join: boolean) => void;
}) {
  const t = useT();
  const accountId = useId();
  const tokenId = useId();
  const { verify } = form;
  const verified = verify.status === "ok";
  const canVerify = form.accountId.trim() && form.apiToken.trim() && verify.status !== "testing";
  const canContinue = verified && !!form.databaseId && !form.checking;
  const config = (databaseId: string): SyncConfigInput => ({
    kind: "d1",
    account_id: form.accountId.trim(),
    database_id: databaseId,
    api_token: form.apiToken.trim(),
  });

  const failed = (error: AppError): Probe => ({ status: "failed", message: deployError(t, error), error });
  const accountError = verify.status === "failed" && verify.error?.field === "account_id" ? verify.message : null;

  // Only the latest request's answer counts, for the credentials in the fields: whether the
  // database holds a vault decides the flow. A new request, an edit and leaving the step all end
  // the one in flight; the wizard keeps `form`, so a late answer would land in the next visit.
  // What was still running when the step comes back is one of those: a token check can be run
  // again, and the chosen database is checked again.
  const epoch = useRef(0);
  useEffect(() => {
    const current = epoch;
    return () => {
      current.current++;
    };
  }, []);

  const pickDatabase = async (databaseId: string) => {
    const n = ++epoch.current;
    update({ databaseId, initialized: false, checking: true });
    try {
      const result = await api.sync_test(config(databaseId));
      if (n === epoch.current) update({ initialized: result.ok && result.initialized, checking: false });
    } catch {
      if (n === epoch.current) update({ checking: false });
    }
  };

  useEffect(() => {
    if (verify.status === "testing") update({ verify: { status: "idle" } });
    if (form.checking) void pickDatabase(form.databaseId);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const runVerify = async () => {
    if (!canVerify) return;
    const n = ++epoch.current;
    update({ verify: { status: "testing" }, databaseId: "", databases: [], initialized: false });
    try {
      const result = await api.sync_test(config(""));
      if (n !== epoch.current) return;
      if (!result.ok) return update({ verify: failed(result.error ?? appError("sync", "")) });
      const databases = result.databases ?? [];
      update({ verify: { status: "ok", result }, databases });
      if (databases.length === 1) void pickDatabase(databases[0].id);
    } catch (e) {
      if (n === epoch.current) update({ verify: failed(toAppError(e)) });
    }
  };

  const reset = (patch: Partial<D1Form>) => {
    epoch.current++;
    update({ ...EMPTY_D1, accountId: form.accountId, apiToken: form.apiToken, ...patch });
  };

  const verifiedLine =
    verify.status === "ok"
      ? verify.result.latency_ms !== null
        ? t("sync.d1.verified", { n: form.databases.length, ms: verify.result.latency_ms })
        : t("sync.d1.verifiedNoMs")
      : null;

  return (
    <WizardFrame
      step={2}
      footer={
        <BackContinue
          disabled={!canContinue}
          onBack={onBack}
          onContinue={() => onNext(config(form.databaseId), form.initialized)}
        />
      }
    >
      <WizardTitle title={t("sync.d1.title")} body={t("sync.d1.body")} />
      <div className={s.fields}>
        <Field label={t("sync.accountId")} htmlFor={accountId} error={accountError}>
          <TextField
            id={accountId}
            mono
            large
            value={form.accountId}
            invalid={!!accountError}
            onChange={(e) => reset({ accountId: e.target.value })}
            onKeyDown={(e) => e.key === "Enter" && !isImeEvent(e) && void runVerify()}
          />
        </Field>

        <Field label={t("sync.apiToken")} htmlFor={tokenId}>
          <TextField
            id={tokenId}
            large
            secret
            value={form.apiToken}
            invalid={verify.status === "failed" && !accountError}
            onChange={(e) => reset({ apiToken: e.target.value })}
            onKeyDown={(e) => e.key === "Enter" && !isImeEvent(e) && void runVerify()}
          />
          {verify.status === "failed" && !accountError && (
            <ErrorText icon="warning-circle" className={s.tokenError}>
              <div>{verify.message}</div>
              <DeployErrorLink error={verify.error ?? null} />
            </ErrorText>
          )}
          <div className={s.testRow}>
            <Button
              size="sm"
              icon="seal-check"
              busy={verify.status === "testing"}
              disabled={!canVerify}
              onClick={() => void runVerify()}
            >
              {t("sync.d1.verify")}
            </Button>
            {verifiedLine && (
              <div className={s.testStatus} role="status">
                <StatusLine tone="success">{verifiedLine}</StatusLine>
              </div>
            )}
          </div>
        </Field>

        <Field
          label={t("sync.database")}
          hint={
            form.initialized
              ? t("sync.d1.hasVault")
              : verified && form.databases.length === 0
                ? t("sync.d1.noDb")
                : undefined
          }
        >
          <PopupSelect
            ariaLabel={t("sync.database")}
            icon="database"
            value={form.databaseId}
            disabled={!verified || form.databases.length === 0}
            placeholder={verified ? t("sync.database.choose") : t("sync.database.pending")}
            options={form.databases.map((d) => ({
              value: d.id,
              label: d.name,
              hint: d.region ?? undefined,
              monoHint: true,
            }))}
            onChange={(id) => void pickDatabase(id)}
          />
        </Field>
      </div>
    </WizardFrame>
  );
}
