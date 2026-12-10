import type { ProxyKind } from "@/ipc/types";
import type { KeyDraft } from "./aiLogic";

export const DEFAULT_PORT: Record<ProxyKind, number> = { socks5: 1080, http: 8080 };

export const KIND_LABEL: Record<ProxyKind, string> = { socks5: "SOCKS5", http: "HTTP" };

/** The longest SOCKS5 username or password in bytes (RFC 1929); HTTP proxies get the same limit. */
export const MAX_CREDENTIAL_BYTES = 255;

export function authority(address: string, port: number): string {
  return address.includes(":") ? `[${address}]:${port}` : `${address}:${port}`;
}

export function proxySummary(p: { kind: ProxyKind; address: string; port: number; username: string }): string {
  return `${KIND_LABEL[p.kind]} · ${p.username ? `${p.username}@` : ""}${authority(p.address, p.port)}`;
}

export interface ParsedProxyUrl {
  kind: ProxyKind;
  address: string;
  port: number | null;
  username: string;
  password: string;
}

/** `null` for anything else, including schemes Hatoba cannot use (`https://` proxies, SOCKS4). */
export function parseProxyUrl(text: string): ParsedProxyUrl | null {
  const m = /^(socks5h?|socks|http):\/\/(?:([^:@/]*)(?::([^@/]*))?@)?(\[[^\]]+\]|[^:/@[\]]+)(?::(\d{1,5}))?\/?$/i.exec(
    text.trim(),
  );
  if (!m) return null;
  const decode = (s: string | undefined) => {
    try {
      return decodeURIComponent(s ?? "");
    } catch {
      return s ?? "";
    }
  };
  const port = m[5] ? Number(m[5]) : null;
  if (port !== null && (port < 1 || port > 65535)) return null;
  return {
    kind: m[1].toLowerCase() === "http" ? "http" : "socks5",
    address: m[4].replace(/^\[(.*)\]$/, "$1"),
    port,
    username: decode(m[2]),
    password: decode(m[3]),
  };
}

/**
 * The sign-in a proxy URL stands for. The URL says all of it: without a password it removes a saved
 * one, so the old password never goes to the proxy the URL names.
 */
export function signInFromUrl(url: ParsedProxyUrl, hasSaved: boolean): { username: string; password: KeyDraft } {
  return {
    username: url.username,
    password: url.password
      ? { mode: "replace", value: url.password }
      : { mode: hasSaved ? "clear" : "keep", value: "" },
  };
}

export function passwordForInput(draft: KeyDraft, hasSaved: boolean): string | null {
  const typed = draft.mode === "replace" ? draft.value : "";
  if (typed) return typed;
  return hasSaved && draft.mode !== "clear" ? null : "";
}

export type ProxyField = "name" | "address" | "port" | "username" | "password";

export interface ProxyFormValues {
  name: string;
  kind: ProxyKind;
  address: string;
  port: string;
  username: string;
  password: string;
}

export function validateProxy(
  f: ProxyFormValues,
): Partial<
  Record<
    ProxyField,
    "nameRequired" | "addressRequired" | "addressInvalid" | "portInvalid" | "usernameColon" | "tooLong"
  >
> {
  const e: ReturnType<typeof validateProxy> = {};
  if (!f.name.trim()) e.name = "nameRequired";
  const address = f.address.trim().replace(/^\[(.*)\]$/, "$1");
  if (!address) e.address = "addressRequired";
  // A colon belongs only to an IPv6 address, which the backend parses: `host:port` goes in two fields.
  else if (/[\s@/\\#?]/.test(address) || (address.includes(":") && !/^[\da-f.]*:[\da-f.]*:[\da-f:.]*$/i.test(address)))
    e.address = "addressInvalid";
  const port = Number(f.port);
  if (!/^\d+$/.test(f.port.trim()) || port < 1 || port > 65535) e.port = "portInvalid";
  const username = f.username.trim();
  const bytes = (s: string) => new TextEncoder().encode(s).length;
  if (f.kind === "http" && username.includes(":")) e.username = "usernameColon";
  else if (bytes(username) > MAX_CREDENTIAL_BYTES) e.username = "tooLong";
  if (bytes(f.password) > MAX_CREDENTIAL_BYTES) e.password = "tooLong";
  return e;
}
