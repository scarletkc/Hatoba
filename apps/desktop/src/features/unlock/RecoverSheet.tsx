import { useState } from "react";
import { ErrorText, FormSheet, HintText, TextField } from "@hatoba/ui";
import { enterUnlocked } from "@/app/boot";
import { errorMessage } from "@/app/errors";
import { workspace } from "@/app/parts";
import { NewPasswordFields, useNewPassword } from "@/features/onboarding/PasswordStrength";
import { useT } from "@/i18n";
import { api, toAppError } from "@/ipc/api";
import s from "./RecoverSheet.module.css";

function formatCode(raw: string): string {
  const clean = raw
    .toUpperCase()
    .replace(/[^0-9A-Z]/g, "")
    .slice(0, 40);
  return clean.match(/.{1,4}/g)?.join("-") ?? "";
}

export function RecoverSheet({ onClose }: { onClose: () => void }) {
  const t = useT();
  const pw = useNewPassword();
  const [code, setCode] = useState("");
  const [busy, setBusy] = useState(false);
  const [codeError, setCodeError] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const codeOk = code.replace(/-/g, "").length >= 16;
  const canSubmit = codeOk && pw.valid && !busy;

  const submit = async () => {
    if (!canSubmit) return;
    setBusy(true);
    setCodeError(null);
    setError(null);
    workspace.preload();
    try {
      await api.vault_recover(code, pw.password);
      pw.setPassword("");
      pw.setConfirm("");
      await enterUnlocked();
    } catch (err) {
      // The vault locked while the workspace loaded: the new password opens it from the lock screen.
      if (toAppError(err).code === "cancelled") return onClose();
      if (toAppError(err).code === "wrong_recovery_code") setCodeError(errorMessage(t, err));
      else setError(errorMessage(t, err));
      setBusy(false);
    }
  };

  return (
    <FormSheet
      title={t("vault.recover.title")}
      subtitle={t("vault.recover.subtitle")}
      busy={busy}
      disabled={!canSubmit}
      submitLabel={t("vault.recover.submit")}
      closeOnBackdrop={false}
      // Opened from the lock screen, where every other dialog stays hidden.
      whileLocked
      className={s.form}
      onSubmit={() => void submit()}
      onClose={onClose}
    >
      <div className={s.field}>
        <label className={s.label} htmlFor="recovery-code">
          {t("vault.recover.code")}
        </label>
        <TextField
          id="recovery-code"
          large
          mono
          autoFocus
          autoComplete="off"
          invalid={!!codeError}
          placeholder="XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX"
          value={code}
          onChange={(e) => {
            setCode(formatCode(e.target.value));
            setCodeError(null);
          }}
        />
        {codeError ? <ErrorText>{codeError}</ErrorText> : <HintText>{t("vault.recover.codeHint")}</HintText>}
      </div>
      <NewPasswordFields
        state={pw}
        disabled={busy}
        passwordLabel={t("vault.recover.newPassword")}
        confirmLabel={t("vault.field.confirm")}
      />
      {error && <ErrorText>{error}</ErrorText>}
    </FormSheet>
  );
}
