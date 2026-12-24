import { toAppError } from "@/ipc/api";
import type { AppError, HostView } from "@/ipc/types";
import { hostConnected } from "./connections";
import { askPassword, askSecret, type SignInHost } from "./prompts";
import { formatTarget } from "./quickConnect";

/** They are passed to `ssh_connect` / `forward_start` and dropped. */
export interface Credentials {
  password: string | null;
  passphrase: string | null;
}

export const NO_CREDENTIALS: Credentials = { password: null, passphrase: null };

/**
 * A host whose connection is open gets no password prompt: a new tab or forward joins it without
 * signing in. Key passphrases are asked lazily, only if the backend reports it has none (see
 * LiveSession.connect).
 */
export async function collectCredentials(host: HostView, tabId?: string): Promise<Credentials | null> {
  if (host.auth_kind !== "ask" || hostConnected(host.id)) return NO_CREDENTIALS;
  const password = await askPassword(host, tabId);
  return password === null ? null : { password, passphrase: null };
}

export function needsPassphrase(err: AppError): boolean {
  return err.code === "key_parse" && (err.key_kind === "passphrase_required" || err.key_kind === "wrong_passphrase");
}

export function needsPassword(err: AppError): boolean {
  return err.code === "ssh" && err.ssh_kind === "password_missing";
}

export type CredentialAttempt<T> = { ok: true; value: T } | { ok: false; cancelled: boolean; error: AppError };

/**
 * Runs an SSH connection attempt, retrying up to three times when the backend asks for a password
 * or a key passphrase. Kept outside `session.ts` so callers such as port forwards do not pull
 * `@xterm/xterm` into their bundle.
 */
export async function withHostCredentials<T>(
  options: {
    host: () => SignInHost | undefined;
    initial: Credentials | null;
    tabId?: string;
    stale?: () => boolean;
  },
  attempt: (creds: Credentials) => Promise<T>,
): Promise<CredentialAttempt<T>> {
  let password = options.initial?.password ?? null;
  let passphrase = options.initial?.passphrase ?? null;
  for (let round = 0; ; round++) {
    try {
      return { ok: true, value: await attempt({ password, passphrase }) };
    } catch (e) {
      const err = toAppError(e);
      if (options.stale?.()) return { ok: false, cancelled: true, error: err };
      const host = options.host();
      // Whatever the host's view says: its connection may have closed after the password was skipped.
      if (needsPassword(err) && password === null && host && round < 3) {
        const answer = options.tabId !== undefined ? await askPassword(host, options.tabId) : await askPassword(host);
        if (options.stale?.()) return { ok: false, cancelled: true, error: err };
        if (answer === null) return { ok: false, cancelled: true, error: err };
        password = answer;
        continue;
      }
      if (needsPassphrase(err) && round < 3 && (host || options.tabId !== undefined)) {
        // The backend has no (or a wrong) saved passphrase: ask once, use it, forget it.
        const request = {
          kind: "passphrase" as const,
          hostName: host?.name ?? "",
          target: host ? formatTarget(host) : "",
          wrong: err.key_kind === "wrong_passphrase",
        };
        const answer = options.tabId !== undefined ? await askSecret(request, options.tabId) : await askSecret(request);
        if (options.stale?.()) return { ok: false, cancelled: true, error: err };
        if (answer === null) return { ok: false, cancelled: true, error: err };
        passphrase = answer;
        continue;
      }
      // Cancel in a question of the server's, such as a two-factor code, ends the attempt this way.
      return { ok: false, cancelled: err.code === "ssh" && err.ssh_kind === "cancelled", error: err };
    }
  }
}
