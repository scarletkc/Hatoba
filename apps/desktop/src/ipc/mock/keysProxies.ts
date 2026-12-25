import type { HatobaApi } from "../api";
import type { GenerateAlgorithm, KeyView, KnownHostImportStatus, KnownHostView, ProxyView } from "../types";
import * as D from "./data";
import { atAddress, delay, fail, savedPassword, signInRefusal, type KnownHostRecord, type MockDeps } from "./shared";

const GENERATED: Record<GenerateAlgorithm, { bits: number; publicPrefix: string; delayMs: number }> = {
  ed25519: { bits: 256, publicPrefix: "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAI", delayMs: 300 },
  rsa: { bits: 4096, publicPrefix: "ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAACAQ", delayMs: 1500 },
  mldsa44_ed25519: { bits: 512, publicPrefix: "ssh-mldsa44-ed25519 AAAAE3NzaC1tbGRzYTQ0LWVkMjU1MTkAAA", delayMs: 300 },
};

type KeysProxiesApi = Pick<
  HatobaApi,
  | "proxies_list"
  | "proxy_save"
  | "proxy_delete"
  | "proxy_show_password"
  | "keys_list"
  | "key_import"
  | "key_generate"
  | "key_rename"
  | "key_delete"
  | "key_public"
  | "key_deploy"
  | "known_hosts_list"
  | "known_host_delete"
  | "known_hosts_import_preview"
  | "known_hosts_import"
>;

export function createKeysProxiesMock(ctx: MockDeps): KeysProxiesApi {
  const { state } = ctx;

  function proxyViews(): ProxyView[] {
    return state.proxies
      .map((p) => ({
        ...p,
        host_ids: [...state.hosts, ...state.telnetHosts]
          .filter((h) => h.proxy_mode === "proxy" && h.proxy_id === p.id)
          .map((h) => h.id),
      }))
      .sort((a, b) => a.name.toLowerCase().localeCompare(b.name.toLowerCase()));
  }

  function keyViews(): KeyView[] {
    return state.keys.map((k) => ({
      ...k,
      used_by: state.hosts.filter((h) => h.auth_kind === "key" && h.key_id === k.id).map((h) => h.id),
    }));
  }

  function knownHostViews(): KnownHostView[] {
    const groups = new Map<string, KnownHostRecord[]>();
    for (const k of state.knownHosts) {
      const at = `${k.host.toLowerCase()}:${k.port}`;
      groups.set(at, [...(groups.get(at) ?? []), k]);
    }
    return [...groups.values()].map((records) => {
      const keys = [...records].sort((a, b) => a.trusted_at - b.trusted_at || a.key_type.localeCompare(b.key_type));
      const { host, port } = keys[0];
      return {
        host,
        port,
        keys: keys.map(({ key_type, public_key, fingerprint, trusted_at }) => ({
          key_type,
          public_key,
          fingerprint,
          trusted_at,
        })),
        used_by: state.hosts.filter((h) => atAddress(host, port)({ host: h.address, port: h.port })).map((h) => h.id),
      };
    });
  }

  const candidateId = (k: KnownHostRecord) => `${k.host.toLowerCase()} ${k.port} ${k.fingerprint}`;

  /** As in Rust: a key in the file never replaces one trusted here. */
  function importStatus(k: KnownHostRecord): KnownHostImportStatus {
    const sameType = state.knownHosts.filter(
      (x) => x.host.toLowerCase() === k.host.toLowerCase() && x.port === k.port && x.key_type === k.key_type,
    );
    if (sameType.some((x) => x.public_key === k.public_key)) return "trusted";
    return sameType.length > 0 ? "differs" : "new";
  }

  return {
    proxies_list: async () => {
      ctx.needUnlocked();
      return proxyViews();
    },
    proxy_save: async (input) => {
      ctx.needUnlocked();
      if (!input.name.trim()) fail("invalid_input", "name is required", { field: "name" });
      const address = input.address.trim().replace(/^\[(.*)\]$/, "$1");
      if (!address) fail("invalid_input", "address is required", { field: "address" });
      if (/\s/.test(address)) fail("invalid_input", "address is not a valid host name or IP", { field: "address" });
      if (!input.port) fail("invalid_input", "port must be between 1 and 65535", { field: "port" });
      const username = input.username.trim();
      if (input.kind === "http" && username.includes(":"))
        fail("invalid_input", "an HTTP proxy username can't contain a colon", { field: "username" });
      const existing = input.id ? state.proxies.find((p) => p.id === input.id) : undefined;
      if (input.id && !existing) fail("not_found");
      const view: ProxyView = {
        id: existing?.id ?? ctx.id("p"),
        name: input.name.trim(),
        kind: input.kind,
        address,
        port: input.port,
        username,
        has_password: !!username && (input.password !== null ? input.password.length > 0 : !!existing?.has_password),
        host_ids: [],
        updated_at: Date.now(),
      };
      state.proxies = existing ? state.proxies.map((p) => (p.id === view.id ? view : p)) : [...state.proxies, view];
      if (view.has_password && input.password) state.passwords.set(view.id, input.password);
      ctx.touch();
      return proxyViews().find((p) => p.id === view.id)!;
    },
    proxy_show_password: async (pid) => {
      ctx.needUnlocked();
      const proxy = state.proxies.find((p) => p.id === pid) ?? fail("not_found", "proxy");
      if (!proxy.has_password) fail("invalid_input", "this proxy has no saved password", { field: "password" });
      return savedPassword(state, pid);
    },
    proxy_delete: async (pid) => {
      if (!state.proxies.some((p) => p.id === pid)) fail("not_found");
      state.proxies = state.proxies.filter((p) => p.id !== pid);
      state.hosts = state.hosts.map((h) =>
        h.proxy_mode === "proxy" && h.proxy_id === pid ? { ...h, proxy_mode: "device_default", proxy_id: null } : h,
      );
      state.telnetHosts = state.telnetHosts.map((h) =>
        h.proxy_mode === "proxy" && h.proxy_id === pid ? { ...h, proxy_mode: "device_default", proxy_id: null } : h,
      );
      if (state.prefs.default_proxy_id === pid || state.prefs.app_proxy_id === pid) {
        state.prefs = {
          ...state.prefs,
          default_proxy_id: state.prefs.default_proxy_id === pid ? null : state.prefs.default_proxy_id,
          app_proxy_id: state.prefs.app_proxy_id === pid ? null : state.prefs.app_proxy_id,
        };
        ctx.storePrefs();
      }
      ctx.touch();
    },

    keys_list: async () => {
      ctx.needUnlocked();
      return keyViews();
    },
    key_import: async (input) => {
      await delay(300);
      const text = input.private_key ?? "";
      if (!input.path && !text.includes("PRIVATE KEY") && !text.includes("PuTTY-User-Key-File"))
        fail("key_parse", "unsupported format", { key_kind: "unsupported_format" });
      if (text.includes("ENCRYPTED") && !input.passphrase)
        fail("key_parse", "passphrase required", { key_kind: "passphrase_required" });
      // Stands in for the key's own, so that the same key imported twice is found.
      const source = new TextEncoder().encode(input.path ?? text.trim());
      const hash = new Uint8Array(await crypto.subtle.digest("SHA-256", source));
      const fingerprint = `SHA256:${btoa(String.fromCharCode(...hash)).replace("=", "")}`;
      const saved = state.keys.find((k) => k.fingerprint === fingerprint);
      if (saved) fail("key_exists", saved.name);
      const k: KeyView = {
        ...D.KEYS[1],
        fingerprint,
        id: ctx.id("k"),
        name: input.name || "imported-key",
        created_at: Date.now(),
        updated_at: Date.now(),
        has_passphrase: !!input.passphrase,
        used_by: [],
      };
      state.keys = [...state.keys, k];
      ctx.touch();
      return k;
    },
    key_generate: async (input) => {
      const generated = GENERATED[input.algorithm];
      await delay(generated.delayMs);
      const k: KeyView = {
        id: ctx.id("k"),
        name: input.name,
        algorithm: input.algorithm,
        bits: generated.bits,
        public_key: `${generated.publicPrefix}${Math.random().toString(36).slice(2, 30)} ${input.comment}`,
        fingerprint: `SHA256:${btoa(String(Math.random())).replace(/=/g, "").slice(0, 43)}`,
        comment: input.comment,
        has_passphrase: !!input.passphrase,
        created_at: Date.now(),
        updated_at: Date.now(),
        used_by: [],
      };
      state.keys = [...state.keys, k];
      ctx.touch();
      return k;
    },
    key_rename: async (kid, name) => {
      state.keys = state.keys.map((k) => (k.id === kid ? { ...k, name, updated_at: Date.now() } : k));
      ctx.touch();
      return keyViews().find((k) => k.id === kid)!;
    },
    key_delete: async (kid) => {
      state.keys = state.keys.filter((k) => k.id !== kid);
      state.hosts = state.hosts.map((h) => (h.key_id === kid ? { ...h, key_id: null, auth_kind: "ask" } : h));
      ctx.touch();
    },
    key_public: async (kid) => state.keys.find((k) => k.id === kid)?.public_key ?? fail("not_found"),
    key_deploy: async (_kid, hostId, options) => {
      const host = state.hosts.find((h) => h.id === hostId) ?? fail("not_found", "host not found");
      const refusal = signInRefusal(state.hosts, host, options.password);
      if (refusal) throw refusal;
      await delay(900);
    },
    known_hosts_list: async () => {
      ctx.needUnlocked();
      return knownHostViews();
    },
    known_host_delete: async (host, port) => {
      const matches = atAddress(host, port);
      if (!state.knownHosts.some(matches)) fail("not_found", "known host not found");
      state.knownHosts = state.knownHosts.filter((k) => !matches(k));
      ctx.touch();
    },
    known_hosts_import_preview: async (path) => {
      ctx.needUnlocked();
      await delay(200);
      const candidates = D.KNOWN_HOSTS_FILE.map((k) => ({
        id: candidateId(k),
        host: k.host,
        port: k.port,
        key_type: k.key_type,
        fingerprint: k.fingerprint,
        status: importStatus(k),
      })).sort(
        (a, b) =>
          a.host.toLowerCase().localeCompare(b.host.toLowerCase()) ||
          a.port - b.port ||
          a.key_type.localeCompare(b.key_type),
      );
      return { location: path ?? "~/.ssh/known_hosts", candidates, ...D.KNOWN_HOSTS_FILE_LEFT_OUT };
    },
    known_hosts_import: async (_path, ids) => {
      ctx.needUnlocked();
      await delay(300);
      const chosen = D.KNOWN_HOSTS_FILE.filter((k) => ids.includes(candidateId(k)) && importStatus(k) === "new");
      const now = Date.now();
      state.knownHosts.push(...chosen.map((k) => ({ ...k, id: ctx.id("kh"), trusted_at: now })));
      if (chosen.length > 0) ctx.touch();
      return chosen.length;
    },
  };
}
