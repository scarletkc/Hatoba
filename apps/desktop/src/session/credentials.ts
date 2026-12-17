import { toAppError } from "@/ipc/api";
import type { AppError, HostView } from "@/ipc/types";
import { hostConnected } from "./connections";
import { askPassword, askSecret } from "./prompts";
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
  return err.code === "invalid_input" && err.field === "password";
}

export type CredentialAttempt<T> = { ok: true; value: T } | { ok: false; cancelled: boolean; error: AppError };

/**
 * Runs an SSH connection attempt, retrying up to three times when the backend asks for a password
 * (an `ask` host whose shared connection closed) or a key passphrase. Kept outside `session.ts` so
 * callers such as port forwards do not pull `@xterm/xterm` into their bundle.
 */
export async function withHostCredentials<T>(
  options: {
    host: () => HostView | undefined;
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
      if (needsPassword(err) && password === null && host?.auth_kind === "ask" && round < 3) {
        // The host's connection closed after its password was skipped.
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
      return { ok: false, cancelled: false, error: err };
    }
  }
}
