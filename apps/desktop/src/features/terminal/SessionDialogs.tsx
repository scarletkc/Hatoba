import { useCallback, useEffect, useState, type FormEvent } from "react";
import { Button, ErrorText, Icon, Modal, Spinner, TextField } from "@hatoba/ui";
import { SerialPortField } from "@/features/hosts/SerialPortField";
import { useT } from "@/i18n";
import { bracketHost } from "@/lib/address";
import { cx } from "@/lib/cx";
import { openExternal } from "@/lib/external";
import { SERIAL_ICON } from "@/lib/OsIcon";
import { firstLink, messageParts } from "@/session/banner";
import { startSessionListeners } from "@/session/listeners";
import {
  answerAuth,
  answerBanner,
  answerHostKey,
  answerSecret,
  answerSerialPort,
  answerUsername,
  usePrompts,
  type PromptItem,
} from "@/session/prompts";
import s from "./SessionDialogs.module.css";

export function SessionDialogs() {
  const item = usePrompts((st) => st.items[0]);
  // Backend events are wired once, after boot, and stay wired while the vault is locked.
  useEffect(() => startSessionListeners(), []);
  if (!item) return null;
  switch (item.kind) {
    case "hostkey":
      return item.prompt.kind === "changed" ? (
        <HostKeyChanged key={item.key} item={item as HostKeyItem} />
      ) : (
        <HostKeyNew key={item.key} item={item as HostKeyItem} />
      );
    case "auth":
      return <AuthPromptDialog key={item.key} item={item} />;
    case "banner":
      return <BannerDialog key={item.key} item={item} />;
    case "secret":
      return <SecretDialog key={item.key} item={item} />;
    case "username":
      return <UsernameDialog key={item.key} item={item} />;
    case "serial-port":
      return <SerialPortDialog key={item.key} item={item} />;
  }
}

type HostKeyItem = PromptItem & { kind: "hostkey" };

function HostKeyNew({ item }: { item: HostKeyItem }) {
  const t = useT();
  const p = item.prompt;
  const other =
    p.known_key_type !== null && p.known_fingerprint !== null
      ? { keyType: p.known_key_type, fingerprint: p.known_fingerprint }
      : null;
  const reject = useCallback(() => answerHostKey(item, false), [item]);
  return (
    <Modal center onClose={reject} closeOnBackdrop={false}>
      <div role="alertdialog" aria-modal aria-labelledby="hk-title" className={s.card}>
        <div className={s.head}>
          <Icon name="shield-check" size={20} color="var(--accent)" />
          <div id="hk-title" className={s.title}>
            {t(other ? "terminal.hostkey.additionalTitle" : "terminal.hostkey.newTitle", {
              host: bracketHost(p.host),
              port: p.port,
            })}
          </div>
        </div>
        <div className={s.body}>{t(other ? "terminal.hostkey.additionalBody" : "terminal.hostkey.newBody")}</div>
        {other && <Fingerprint label={t("terminal.hostkey.known")} keyType={other.keyType} value={other.fingerprint} />}
        <Fingerprint
          label={t(other ? "terminal.hostkey.received" : "terminal.hostkey.fingerprint")}
          keyType={p.key_type}
          value={p.fingerprint}
        />
        <div className={s.actions}>
          <Button onClick={reject}>{t("btn.cancel")}</Button>
          <Button variant="primary" onClick={() => answerHostKey(item, true)}>
            {t("terminal.hostkey.trust")}
          </Button>
        </div>
      </div>
    </Modal>
  );
}

/**
 * The connection is blocked; disconnecting is the default (first, focused) action and updating the
 * fingerprint is an explicit, danger-styled choice.
 */
function HostKeyChanged({ item }: { item: HostKeyItem }) {
  const t = useT();
  const p = item.prompt;
  const reject = useCallback(() => answerHostKey(item, false), [item]);
  return (
    <Modal center onClose={reject} closeOnBackdrop={false}>
      <div role="alertdialog" aria-modal aria-labelledby="hk-title" className={cx(s.card, s.cardDanger)}>
        <div className={s.head}>
          <Icon name="warning-octagon" fill size={24} color="var(--red)" />
          <div id="hk-title" className={cx(s.title, s.titleDanger)}>
            {t("terminal.hostkey.changedTitle")}
          </div>
        </div>
        <div className={s.body}>{t("terminal.hostkey.changedBody", { host: bracketHost(p.host), port: p.port })}</div>
        <Fingerprint
          label={t("terminal.hostkey.known")}
          keyType={p.known_key_type ?? p.key_type}
          value={p.known_fingerprint ?? "—"}
        />
        <Fingerprint label={t("terminal.hostkey.received")} keyType={p.key_type} value={p.fingerprint} danger />
        <div className={s.actions}>
          <Button variant="primary" autoFocus onClick={reject}>
            {t("terminal.hostkey.abort")}
          </Button>
          <Button variant="danger" onClick={() => answerHostKey(item, true)}>
            {t("terminal.hostkey.update")}
          </Button>
        </div>
      </div>
    </Modal>
  );
}

function Fingerprint({
  label,
  keyType,
  value,
  danger,
}: {
  label: string;
  keyType: string;
  value: string;
  danger?: boolean;
}) {
  return (
    <div className={cx(s.fp, danger && s.fpDanger)}>
      <div className={s.fpLabel}>
        <span>{label}</span>
        <span className={s.fpType}>{keyType}</span>
      </div>
      <div className={cx(s.fpValue, "selectable")}>{value}</div>
    </div>
  );
}

function AuthPromptDialog({ item }: { item: PromptItem & { kind: "auth" } }) {
  const t = useT();
  const p = item.prompt;
  const [answers, setAnswers] = useState<string[]>(() => p.prompts.map(() => ""));
  const cancel = useCallback(() => answerAuth(item, null), [item]);
  const submit = (e: FormEvent) => {
    e.preventDefault();
    answerAuth(item, answers);
  };
  return (
    <Modal center onClose={cancel} closeOnBackdrop={false}>
      <form role="dialog" aria-modal aria-labelledby="auth-title" className={s.card} onSubmit={submit}>
        <div className={s.head}>
          <Icon name="password" size={20} color="var(--accent)" />
          <div id="auth-title" className={s.title}>
            {p.name.trim() ? p.name : t("terminal.auth.title")}
          </div>
        </div>
        {p.instructions.trim() && <div className={cx(s.body, s.instructions)}>{p.instructions}</div>}
        <div className={s.fields}>
          {p.prompts.map((q, i) => (
            <label key={i} className={s.field}>
              <span className={s.fieldLabel}>{q.prompt}</span>
              <TextField
                secret={!q.echo}
                mono
                large
                autoFocus={i === 0}
                value={answers[i]}
                onChange={(e) => setAnswers((a) => a.map((v, j) => (j === i ? e.target.value : v)))}
              />
            </label>
          ))}
        </div>
        <SubmitActions label={t("terminal.auth.submit")} onCancel={cancel} />
      </form>
    </Modal>
  );
}

/**
 * A message the server sent while signing in, shown while the server holds the login, as Tailscale SSH's
 * check mode does until the user signs in at its link. It closes when the server goes on; **Cancel** stops
 * connecting.
 */
function BannerDialog({ item }: { item: PromptItem & { kind: "banner" } }) {
  const t = useT();
  const b = item.banner;
  const link = firstLink(b.text);
  const cancel = useCallback(() => answerBanner(item), [item]);
  return (
    <Modal center onClose={cancel} closeOnBackdrop={false}>
      <div role="dialog" aria-modal aria-labelledby="banner-title" className={s.card}>
        <div className={s.head}>
          <Icon name="chat-text" size={20} color="var(--accent)" />
          <div id="banner-title" className={s.title}>
            {t("terminal.banner.title", { target: b.target })}
          </div>
        </div>
        <div className={cx(s.message, "selectable")}>
          {messageParts(b.text).map(({ text, href }, i) =>
            href ? (
              <a
                key={i}
                href={href}
                onClick={(e) => {
                  e.preventDefault();
                  void openExternal(href);
                }}
              >
                {text}
              </a>
            ) : (
              text
            ),
          )}
        </div>
        <div className={s.actions}>
          <div className={s.waiting} role="status">
            <Spinner size={14} />
            {t("terminal.banner.waiting")}
          </div>
          <Button onClick={cancel}>{t("btn.cancel")}</Button>
          {link && (
            <Button variant="primary" autoFocus onClick={() => void openExternal(link)}>
              {t("terminal.banner.open")}
            </Button>
          )}
        </div>
      </div>
    </Modal>
  );
}

/** A secret used once and never stored. */
function SecretDialog({ item }: { item: PromptItem & { kind: "secret" } }) {
  const t = useT();
  const r = item.request;
  const [value, setValue] = useState("");
  const isPassword = r.kind !== "passphrase";
  const cancel = useCallback(() => answerSecret(item, null), [item]);
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (value) answerSecret(item, value);
  };
  const title =
    r.kind === "sudo"
      ? t("terminal.sudo.title", { name: r.hostName })
      : isPassword
        ? t("terminal.password.title", { name: r.hostName })
        : t("terminal.passphrase.title");
  const body =
    r.kind === "sudo"
      ? t("terminal.sudo.body", { target: r.target })
      : isPassword
        ? !r.oneOff && t("terminal.password.body", { target: r.target })
        : t("terminal.passphrase.body", { name: r.hostName });
  const label = isPassword ? t("terminal.password.label") : t("terminal.passphrase.label");
  return (
    <Modal center onClose={cancel} closeOnBackdrop={false}>
      <form role="dialog" aria-modal aria-labelledby="secret-title" className={s.card} onSubmit={submit}>
        <div className={s.head}>
          <Icon name={isPassword ? "lock-key" : "key"} size={20} color="var(--accent)" />
          <div id="secret-title" className={s.title}>
            {title}
          </div>
        </div>
        {body && <div className={s.body}>{body}</div>}
        {r.wrong && (
          <ErrorText className={s.wrong}>
            {r.kind === "sudo" ? t("terminal.sudo.wrong") : t("terminal.passphrase.wrong")}
          </ErrorText>
        )}
        <div className={s.fields}>
          <TextField
            secret
            large
            mono
            autoFocus
            aria-label={label}
            placeholder={label}
            value={value}
            onChange={(e) => setValue(e.target.value)}
          />
        </div>
        <SubmitActions
          label={r.kind === "sudo" ? t("btn.continue") : t("terminal.connect")}
          disabled={!value}
          onCancel={cancel}
        />
      </form>
    </Modal>
  );
}

function UsernameDialog({ item }: { item: PromptItem & { kind: "username" } }) {
  const t = useT();
  const [value, setValue] = useState("");
  const name = value.trim();
  const cancel = useCallback(() => answerUsername(item, null), [item]);
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (name && !/\s/.test(name)) answerUsername(item, name);
  };
  return (
    <Modal center onClose={cancel} closeOnBackdrop={false}>
      <form role="dialog" aria-modal aria-labelledby="user-title" className={s.card} onSubmit={submit}>
        <div className={s.head}>
          <Icon name="user" size={20} color="var(--accent)" />
          <div id="user-title" className={s.title}>
            {t("terminal.user.title", { target: item.target })}
          </div>
        </div>
        <div className={s.fields}>
          <TextField
            large
            mono
            autoFocus
            spellCheck={false}
            autoCapitalize="off"
            aria-label={t("terminal.user.label")}
            placeholder={t("terminal.user.label")}
            value={value}
            onChange={(e) => setValue(e.target.value)}
          />
        </div>
        <SubmitActions label={t("terminal.connect")} disabled={!name || /\s/.test(name)} onCancel={cancel} />
      </form>
    </Modal>
  );
}

/** Asks which port a serial host is on here. The host keeps the answer for this device. */
function SerialPortDialog({ item }: { item: PromptItem & { kind: "serial-port" } }) {
  const t = useT();
  const [value, setValue] = useState(item.host.serial_port ?? "");
  const port = value.trim();
  const cancel = useCallback(() => answerSerialPort(item, null), [item]);
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (port) answerSerialPort(item, port);
  };
  return (
    <Modal center onClose={cancel} closeOnBackdrop={false}>
      <form role="dialog" aria-modal aria-labelledby="serial-title" className={s.card} onSubmit={submit}>
        <div className={s.head}>
          <Icon name={SERIAL_ICON} size={20} color="var(--accent)" />
          <div id="serial-title" className={s.title}>
            {t("terminal.serial.title", { name: item.host.name })}
          </div>
        </div>
        <div className={s.body}>{t("terminal.serial.body")}</div>
        <div className={s.fields}>
          <SerialPortField autoFocus aria-label={t("hosts.f.serialPort")} value={value} onChange={setValue} />
        </div>
        <SubmitActions label={t("terminal.connect")} disabled={!port} onCancel={cancel} />
      </form>
    </Modal>
  );
}

/** Cancel, and the button that sends the dialog's form. */
function SubmitActions({ label, disabled, onCancel }: { label: string; disabled?: boolean; onCancel: () => void }) {
  const t = useT();
  return (
    <div className={s.actions}>
      <Button onClick={onCancel}>{t("btn.cancel")}</Button>
      <Button variant="primary" type="submit" disabled={disabled}>
        {label}
      </Button>
    </div>
  );
}
