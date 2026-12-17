import { useCallback, useState, type FormEvent } from "react";
import {
  Button,
  Dialog,
  ErrorText,
  FooterSpacer,
  Sheet,
  SheetActions,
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
    <Dialog
      title={t("settings.verify.title")}
      body={body}
      icon="lock-key"
      onClose={busy ? undefined : onClose}
      actions={
        <>
          <Button onClick={onClose} disabled={busy}>
            {t("btn.cancel")}
          </Button>
          <Button variant="primary" busy={busy} disabled={!password} onClick={() => void submit()}>
            {t("settings.verify.submit")}
          </Button>
        </>
      }
    >
      <form
        className={s.verify}
        onSubmit={(e) => {
          e.preventDefault();
          void submit();
        }}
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
        <button type="submit" hidden />
      </form>
    </Dialog>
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

  const submit = async (e?: FormEvent) => {
    e?.preventDefault();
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
    <Sheet
      width={480}
      onClose={busy ? undefined : onClose}
      closeOnBackdrop={false}
      footer={
        <SheetActions
          label={t("settings.change.submit")}
          busy={busy}
          disabled={!canSubmit}
          onAction={() => void submit()}
          onCancel={onClose}
        />
      }
    >
      <SheetHeader title={t("settings.change.title")} subtitle={syncOn ? t("sync.password.body") : undefined} />
      <form className={s.form} onSubmit={(e) => void submit(e)}>
        <div className={s.field}>
          <label className={s.label} htmlFor="current-password">
            {t("settings.change.current")}
          </label>
          <TextField
            id="current-password"
            large
            secret
            autoFocus
            autoComplete="current-password"
            invalid={!!currentError}
            readOnly={busy}
            value={current}
            onChange={(e) => {
              setCurrent(e.target.value);
              setCurrentError(null);
            }}
          />
          {currentError && <ErrorText>{currentError}</ErrorText>}
        </div>
        <NewPasswordFields
          state={pw}
          disabled={busy}
          passwordLabel={t("settings.change.new")}
          confirmLabel={t("vault.field.confirm")}
        />
        {error && <ErrorText>{error}</ErrorText>}
        <button type="submit" hidden />
      </form>
    </Sheet>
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

  const submit = async (e?: FormEvent) => {
    e?.preventDefault();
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
    <Sheet
      width={420}
      onClose={busy ? undefined : onClose}
      closeOnBackdrop={false}
      footer={
        <SheetActions
          label={t("settings.pin.submit")}
          busy={busy}
          disabled={!canSubmit}
          onAction={() => void submit()}
          onCancel={onClose}
        />
      }
    >
      <SheetHeader title={t("settings.pin.title")} subtitle={t("settings.pin.body")} />
      <form className={s.form} onSubmit={(e) => void submit(e)}>
        <div className={s.field}>
          <label className={s.label} htmlFor="pin-master-password">
            {t("vault.field.master")}
          </label>
          <TextField
            id="pin-master-password"
            large
            secret
            autoFocus
            autoComplete="current-password"
            invalid={!!passwordError}
            readOnly={busy}
            value={password}
            onChange={(e) => {
              setPassword(e.target.value);
              setPasswordError(null);
            }}
          />
          {passwordError && <ErrorText>{passwordError}</ErrorText>}
        </div>
        <div className={s.field}>
          <label className={s.label} htmlFor="pin-new">
            {t("settings.pin.pin")}
          </label>
          <TextField
            id="pin-new"
            large
            secret
            autoComplete="off"
            invalid={tooShort}
            readOnly={busy}
            value={pin}
            onChange={(e) => {
              setPin(e.target.value);
              setError(null);
            }}
          />
          {tooShort && <ErrorText>{t("settings.pin.tooShort")}</ErrorText>}
        </div>
        <div className={s.field}>
          <label className={s.label} htmlFor="pin-confirm">
            {t("settings.pin.confirm")}
          </label>
          <TextField
            id="pin-confirm"
            large
            secret
            autoComplete="off"
            invalid={mismatch}
            readOnly={busy}
            value={confirm}
            onChange={(e) => {
              setConfirm(e.target.value);
              setError(null);
            }}
          />
          {mismatch && <ErrorText>{t("settings.pin.mismatch")}</ErrorText>}
        </div>
        {error && <ErrorText>{error}</ErrorText>}
        <button type="submit" hidden />
      </form>
    </Sheet>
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
