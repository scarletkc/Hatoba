import { useCallback, useId, useState } from "react";
import {
  Button,
  ErrorText,
  FooterSpacer,
  FormDialog,
  FormSheet,
  Sheet,
  SheetHeader,
  TextField,
  toast,
} from "@hatoba/ui";
import { errorMessage } from "@/app/errors";
import { useApp } from "@/app/store";
import { NewPasswordFields, useNewPassword } from "@/features/onboarding/PasswordStrength";
import { RecoveryCodeSection } from "@/features/onboarding/RecoveryCode";
import { useT } from "@/i18n";
import { api, toAppError } from "@/ipc/api";
import { usePasswordForm } from "@/lib/passwordForm";
import s from "./dialogs.module.css";

/**
 * The dialogs that change the master password or the recovery code, for whichever of `"password"` and `"recovery"` is
 * `open`. A new recovery code asks for the password first, and its code stays on screen after that dialog closes.
 */
export function VaultSecretDialogs({ open, onClose }: { open: string | null; onClose: () => void }) {
  const t = useT();
  const [newCode, setNewCode] = useState<string | null>(null);
  return (
    <>
      {open === "recovery" && (
        <VerifyPasswordDialog
          body={t("settings.verify.recovery")}
          onClose={onClose}
          onVerify={async (pw) => setNewCode(await api.vault_rotate_recovery(pw))}
        />
      )}
      {open === "password" && <ChangePasswordDialog onClose={onClose} />}
      {newCode && <NewRecoveryDialog code={newCode} onClose={() => setNewCode(null)} />}
    </>
  );
}

export function VerifyPasswordDialog({
  body,
  onVerify,
  onClose,
}: {
  body: string;
  /** Runs the action with the entered password; throw to show the error and keep the dialog open. */
  onVerify: (password: string) => Promise<void>;
  onClose: () => void;
}) {
  const t = useT();
  const { password, setPassword, busy, error, setError, submit } = usePasswordForm(async (entered, clear) => {
    await onVerify(entered);
    clear();
    onClose();
  });

  return (
    <FormDialog
      title={t("settings.verify.title")}
      body={body}
      icon="lock-key"
      busy={busy}
      disabled={!password}
      submitLabel={t("settings.verify.submit")}
      className={s.verify}
      onSubmit={() => void submit()}
      onClose={onClose}
    >
      <TextField
        large
        secret
        autoFocus
        autoComplete="current-password"
        aria-label={t("vault.field.master")}
        invalid={!!error}
        readOnly={busy}
        value={password}
        onChange={(e) => {
          setPassword(e.target.value);
          setError(null);
        }}
      />
      <div className={s.errorSlot} role="alert">
        {error}
      </div>
    </FormDialog>
  );
}

/** A password or a PIN with its label and error. The one asked for as `current` starts focused. */
function SecretField({
  label,
  current,
  value,
  error,
  busy,
  onChange,
}: {
  label: string;
  current?: boolean;
  value: string;
  error: string | null;
  busy: boolean;
  onChange: (value: string) => void;
}) {
  const id = useId();
  return (
    <div className={s.field}>
      <label className={s.label} htmlFor={id}>
        {label}
      </label>
      <TextField
        id={id}
        large
        secret
        autoFocus={current}
        autoComplete={current ? "current-password" : "off"}
        invalid={!!error}
        readOnly={busy}
        value={value}
        onChange={(e) => onChange(e.target.value)}
      />
      {error && <ErrorText>{error}</ErrorText>}
    </div>
  );
}

export function ChangePasswordDialog({ onClose }: { onClose: () => void }) {
  const t = useT();
  const syncOn = useApp((st) => st.sync?.kind !== undefined && st.sync.kind !== "none");
  const pw = useNewPassword();
  const [current, setCurrent] = useState("");
  const [busy, setBusy] = useState(false);
  const [currentError, setCurrentError] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const canSubmit = !!current && pw.valid && !busy;

  const submit = async () => {
    if (!canSubmit) return;
    setBusy(true);
    setCurrentError(null);
    setError(null);
    try {
      await api.vault_change_password(current, pw.password);
      toast(t("settings.change.done"), "success");
      onClose();
    } catch (err) {
      if (toAppError(err).code === "wrong_password") setCurrentError(errorMessage(t, err));
      else setError(errorMessage(t, err));
      setBusy(false);
    }
  };

  return (
    <FormSheet
      title={t("settings.change.title")}
      subtitle={syncOn ? t("sync.password.body") : undefined}
      width={480}
      busy={busy}
      disabled={!canSubmit}
      submitLabel={t("settings.change.submit")}
      closeOnBackdrop={false}
      className={s.form}
      onSubmit={() => void submit()}
      onClose={onClose}
    >
      <SecretField
        label={t("settings.change.current")}
        current
        value={current}
        error={currentError}
        busy={busy}
        onChange={(value) => {
          setCurrent(value);
          setCurrentError(null);
        }}
      />
      <NewPasswordFields
        state={pw}
        disabled={busy}
        passwordLabel={t("settings.change.new")}
        confirmLabel={t("vault.field.confirm")}
      />
      {error && <ErrorText>{error}</ErrorText>}
    </FormSheet>
  );
}

/** A PIN has at least this many characters, of any kind (as the backend checks). */
const MIN_PIN_CHARS = 4;

/** It starts asking for the master password after a restart. */
export function SetPinDialog({ onClose }: { onClose: () => void }) {
  const t = useT();
  const [password, setPassword] = useState("");
  const [pin, setPin] = useState("");
  const [confirm, setConfirm] = useState("");
  const [busy, setBusy] = useState(false);
  const [passwordError, setPasswordError] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const pinLength = [...pin].length;
  const tooShort = pinLength > 0 && pinLength < MIN_PIN_CHARS;
  const mismatch = confirm.length > 0 && confirm !== pin;
  const canSubmit = !!password && pinLength >= MIN_PIN_CHARS && confirm === pin && !busy;

  const submit = async () => {
    if (!canSubmit) return;
    setBusy(true);
    setPasswordError(null);
    setError(null);
    try {
      await api.pin_enable(password, pin);
      await useApp.getState().refreshVault();
      onClose();
    } catch (err) {
      const code = toAppError(err).code;
      if (code === "wrong_password" || code === "throttled") setPasswordError(errorMessage(t, err));
      else setError(errorMessage(t, err));
      setBusy(false);
    }
  };

  return (
    <FormSheet
      title={t("settings.pin.title")}
      subtitle={t("settings.pin.body")}
      width={420}
      busy={busy}
      disabled={!canSubmit}
      submitLabel={t("settings.pin.submit")}
      closeOnBackdrop={false}
      className={s.form}
      onSubmit={() => void submit()}
      onClose={onClose}
    >
      <SecretField
        label={t("vault.field.master")}
        current
        value={password}
        error={passwordError}
        busy={busy}
        onChange={(value) => {
          setPassword(value);
          setPasswordError(null);
        }}
      />
      <SecretField
        label={t("settings.pin.pin")}
        value={pin}
        error={tooShort ? t("settings.pin.tooShort") : null}
        busy={busy}
        onChange={(value) => {
          setPin(value);
          setError(null);
        }}
      />
      <SecretField
        label={t("settings.pin.confirm")}
        value={confirm}
        error={mismatch ? t("settings.pin.mismatch") : null}
        busy={busy}
        onChange={(value) => {
          setConfirm(value);
          setError(null);
        }}
      />
      {error && <ErrorText>{error}</ErrorText>}
    </FormSheet>
  );
}

/** The old one is already void, so leaving needs the same confirmation as setup. */
export function NewRecoveryDialog({ code, onClose }: { code: string; onClose: () => void }) {
  const t = useT();
  const [confirmed, setConfirmed] = useState(false);
  const onConfirmed = useCallback((ok: boolean) => setConfirmed(ok), []);
  return (
    <Sheet
      closeOnBackdrop={false}
      footer={
        <>
          <FooterSpacer />
          <Button variant="primary" disabled={!confirmed} onClick={onClose}>
            {t("btn.done")}
          </Button>
        </>
      }
    >
      <SheetHeader title={t("settings.newCode.title")} subtitle={t("settings.newCode.body")} />
      <RecoveryCodeSection code={code} onConfirmedChange={onConfirmed} />
    </Sheet>
  );
}
