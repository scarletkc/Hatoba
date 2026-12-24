import { describe, expect, it } from "vitest";
import { checkSyncUrl } from "./syncUrl";

describe("checkSyncUrl", () => {
  // The same addresses as `url_normalisation` and `url_rejections` in crates/hatoba-core/src/sync/worker.rs.
  it.each([
    ["sync.example.workers.dev", "https://sync.example.workers.dev"],
    ["  https://sync.example.workers.dev/  ", "https://sync.example.workers.dev"],
    ["https://sync.example.workers.dev///", "https://sync.example.workers.dev"],
    ["https://example.com/hatoba/", "https://example.com/hatoba"],
    ["http://localhost:8787/", "http://localhost:8787"],
    ["http://127.0.0.1:8787", "http://127.0.0.1:8787"],
    ["localhost:8787", "https://localhost:8787"],
    ["HTTPS://Example.COM", "https://example.com"],
  ])("takes %s", (raw, url) => {
    expect(checkSyncUrl(raw, false)).toEqual({ url });
    expect(checkSyncUrl(raw, true)).toEqual({ url });
  });

  it.each([
    ["", "vault.restore.badServerUrl"],
    ["   ", "vault.restore.badServerUrl"],
    ["http://example.com", "sync.url.err.http"],
    ["http://127.0.0.1.evil.com", "sync.url.err.http"],
    ["ftp://example.com", "vault.restore.badServerUrl"],
    ["https://user:pw@example.com", "sync.url.err.extra"],
    ["https://example.com/?token=1", "sync.url.err.extra"],
    ["https://example.com/?", "sync.url.err.extra"],
    ["https://example.com/#frag", "sync.url.err.extra"],
    ["https://", "vault.restore.badServerUrl"],
    ["not a url at all", "vault.restore.badServerUrl"],
  ])("refuses %s and says why", (raw, problem) => {
    expect(checkSyncUrl(raw, true)).toEqual({ problem });
  });

  it("takes a short name for a server, and never for a Worker", () => {
    expect(checkSyncUrl("nas", true)).toEqual({ url: "https://nas" });
    expect(checkSyncUrl("nas", false)).toEqual({ problem: "vault.restore.badUrl" });
  });
});
