import { HOST_NOTES_MAX_BYTES } from "@/lib/ai/instructions";
import { byteCount } from "@/lib/bytes";
import { addressInvalid, nameTooLong } from "@/lib/hostInput";
import { appError } from "../api";
import type {
  AppError,
  EventMap,
  GroupView,
  HostInput,
  HostView,
  KeyView,
  KnownHostKeyView,
  LocalPrefs,
  ProxyView,
  SerialHostView,
  SessionStateEvent,
  SnippetView,
  TelnetHostInput,
  TelnetHostView,
} from "../types";

/** One trusted key, as the vault stores it; `known_hosts_list` groups them by address and port. */
export type KnownHostRecord = KnownHostKeyView & { id: string; host: string; port: number };

/** Matches known hosts as the host key check does, the address case-insensitively. */
export const atAddress =
  (host: string, port: number) =>
  (k: { host: string; port: number }): boolean =>
    k.port === port && k.host.toLowerCase() === host.toLowerCase();

export type MockEmit = <K extends keyof EventMap>(event: K, payload: EventMap[K]) => void;

export interface MockState {
  hosts: HostView[];
  telnetHosts: TelnetHostView[];
  serialHosts: SerialHostView[];
  groups: GroupView[];
  keys: KeyView[];
  knownHosts: KnownHostRecord[];
  proxies: ProxyView[];
  snippets: SnippetView[];
  prefs: LocalPrefs;
  /** By host, SSH and Telnet alike, or proxy. */
  passwords: Map<string, string>;
}

export interface MockDeps {
  state: MockState;
  emit: MockEmit;
  needUnlocked(): void;
  id(prefix: string): string;
  touch(): void;
  placeNewHost(after?: string): number;
  storePrefs(): void;
}

export function fail(code: AppError["code"], detail: string = code, extra: Partial<AppError> = {}): never {
  throw appError(code, detail, extra);
}

export const delay = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));

export function checkNotes(aiNotes: string) {
  if (byteCount(aiNotes) > HOST_NOTES_MAX_BYTES)
    fail("invalid_input", "AI notes are limited to 16 KB", { field: "ai_notes" });
}

export function checkName(name: string) {
  if (nameTooLong(name)) fail("invalid_input", "name is too long", { field: "name" });
}

export function checkAddress(field: string, address: string) {
  if (!address.trim()) fail("invalid_input", "address is required", { field });
  if (addressInvalid(address)) fail("invalid_input", "address is not a valid host name or IP", { field });
}

/** What a save keeps of an SSH host and a Telnet host alike, once it refused what it doesn't take. */
export function savedHostFields(state: MockState, input: HostInput | TelnetHostInput) {
  checkName(input.name);
  checkAddress("address", input.address);
  if (!input.port) fail("invalid_input", "port must be between 1 and 65535", { field: "port" });
  checkNotes(input.ai_notes);
  if (input.proxy_mode === "proxy" && !state.proxies.some((p) => p.id === input.proxy_id))
    fail("invalid_input", "proxy not found", { field: "proxy_id" });
  return {
    name: input.name.trim() || Array.from(input.address.trim()).slice(0, 128).join(""),
    address: input.address.trim(),
    port: input.port,
    username: input.username.trim(),
    group_id: liveGroup(state, input.group_id),
    tags: input.tags,
    favorite: input.favorite,
    proxy_mode: input.proxy_mode,
    proxy_id: input.proxy_mode === "proxy" ? input.proxy_id : null,
    note: input.note,
    ai_notes: input.ai_notes,
    updated_at: Date.now(),
  };
}

/** What Show finds for a host or proxy of the sample data. */
const SAMPLE_PASSWORD = "correct-horse-battery-staple";

export const savedPassword = (state: MockState, itemId: string) => state.passwords.get(itemId) ?? SAMPLE_PASSWORD;

/** How a host signs in: the password method with none saved asks for one, as in the backend. */
export function signInMethod(
  input: Pick<HostInput, "auth_kind" | "password">,
  existing: HostView | undefined,
): Pick<HostView, "auth_kind" | "has_password"> {
  const has_password =
    input.auth_kind === "password" && (input.password !== null ? input.password.length > 0 : !!existing?.has_password);
  return { auth_kind: input.auth_kind === "password" && !has_password ? "ask" : input.auth_kind, has_password };
}

/** Why a connection to `host` can't start with the `password` entered for it, as the backend finds before it connects. */
export function signInRefusal(
  hosts: HostView[],
  host: Pick<HostView, "name" | "auth_kind" | "jump_host_id">,
  password: string | null,
): AppError | null {
  const jumpOf = (h: Pick<HostView, "jump_host_id">) => hosts.find((x) => x.id === h.jump_host_id);
  for (let jump = jumpOf(host); jump; jump = jumpOf(jump)) {
    if (jump.auth_kind === "ask")
      return appError("ssh", `jump host ${jump.name} needs a saved password or key`, {
        ssh_kind: "jump_password_missing",
        host: jump.name,
      });
  }
  if (host.auth_kind === "ask" && !password)
    return appError("ssh", "a password is required for this host", { ssh_kind: "password_missing", host: host.name });
  return null;
}

/** A group that no longer exists is no group, as in Rust. */
export const liveGroup = (state: MockState, groupId: string | null) =>
  state.groups.some((g) => g.id === groupId) ? groupId : null;

export const allHosts = (state: MockState) => [...state.hosts, ...state.telnetHosts, ...state.serialHosts];

/** Changes hosts of any kind. */
export function editHosts(state: MockState, edit: <T extends HostView | TelnetHostView | SerialHostView>(h: T) => T) {
  state.hosts = state.hosts.map(edit);
  state.telnetHosts = state.telnetHosts.map(edit);
  state.serialHosts = state.serialHosts.map(edit);
}

export type SessionStates = (state: SessionStateEvent["state"], extra?: Partial<SessionStateEvent>) => void;

/** Sends the `ssh://state` events of session `sid`, with no latency, error or end unless `extra` has one. */
export function sessionStates(emit: MockEmit, sid: string, hostId: string | null): SessionStates {
  return (state, extra = {}) =>
    emit("ssh://state", {
      session_id: sid,
      host_id: hostId,
      state,
      latency_ms: null,
      error: null,
      end: null,
      ...extra,
    });
}

export function frame(tag: number, payload: Uint8Array): Uint8Array {
  const out = new Uint8Array(payload.length + 1);
  out[0] = tag;
  out.set(payload, 1);
  return out;
}
