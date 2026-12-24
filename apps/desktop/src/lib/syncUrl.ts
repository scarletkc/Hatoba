import type { MessageKey } from "@/i18n";

const LOOPBACK = ["localhost", "127.0.0.1", "[::1]"];

/**
 * The address of a sync Worker, or of a self-hosted `server`, as Hatoba uses it, or why it can't be one. Rust checks the
 * same rules (`normalize_worker_url` in crates/hatoba-core/src/sync/worker.rs), except that a Worker's host always has a
 * dot: a server's may be a short LAN name.
 */
export function checkSyncUrl(raw: string, server: boolean): { url: string } | { problem: MessageKey } {
  const text = raw.trim();
  let url: URL | null = null;
  try {
    url = new URL(text.includes("://") ? text : `https://${text}`);
  } catch {
    // Reported below, with an address of another scheme.
  }
  const local = !!url && LOOPBACK.includes(url.hostname);
  if (!url || !/^https?:$/.test(url.protocol) || !(server || local || url.hostname.includes(".")))
    return { problem: server ? "vault.restore.badServerUrl" : "vault.restore.badUrl" };
  if (url.protocol === "http:" && !local) return { problem: "sync.url.err.http" };
  // An empty query or fragment shows only in `href`.
  if (url.username || url.password || /[?#]/.test(url.href)) return { problem: "sync.url.err.extra" };
  return { url: url.href.replace(/\/+$/, "") };
}
