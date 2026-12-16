import type { AddressInfo } from "node:net";
import type { Server } from "node:http";
import { fileURLToPath } from "node:url";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { VERSION } from "../../src/config";
import { SqliteD1 } from "../../node/database";
import { createSyncServer } from "../../node/server";

const MIGRATIONS = fileURLToPath(new URL("../../migrations/", import.meta.url));
const SETUP_TOKEN = "node-setup-token-0123456789abcdef";
const key32 = (fill: number) => Buffer.alloc(32, fill).toString("base64");
const envelope = JSON.stringify({ v: 1, n: "bm9uY2Vub25jZW5v", c: "ciphertext" });

let db: SqliteD1;
let server: Server | undefined;

beforeEach(() => {
  db = new SqliteD1(":memory:");
  db.migrate(MIGRATIONS);
});

afterEach(async () => {
  vi.useRealTimers();
  if (server) await new Promise((resolve) => server!.close(resolve));
  server = undefined;
  db.close();
});

async function start(ipHeader?: string): Promise<(path: string, init?: RequestInit) => Promise<Response>> {
  server = createSyncServer({ db, setupToken: SETUP_TOKEN, ipHeader });
  await new Promise<void>((resolve) => server!.listen(0, "127.0.0.1", resolve));
  const { port } = server.address() as AddressInfo;
  return (path, init) => fetch(`http://127.0.0.1:${port}${path}`, init);
}

const post = (json: unknown, headers: Record<string, string> = {}): RequestInit => ({
  method: "POST",
  headers: { "Content-Type": "application/json", ...headers },
  body: JSON.stringify(json),
});

async function setUp(request: Awaited<ReturnType<typeof start>>): Promise<void> {
  const res = await request(
    "/v1/setup",
    post(
      {
        schema_version: 1,
        kdf_salt: "c2FsdHNhbHRzYWx0c2FsdA==",
        kdf_params: JSON.stringify({ alg: "argon2id" }),
        auth_key: key32(1),
        protected_vault_key: envelope,
        recovery_vault_key: envelope,
        recovery_auth: key32(2),
      },
      { Authorization: `Bearer ${SETUP_TOKEN}` },
    ),
  );
  expect(res.status).toBe(201);
}

const wrongLogin = (headers: Record<string, string> = {}) =>
  post({ auth_key: key32(99), device_id: "device-a", device_name: envelope }, headers);

describe("self-hosted server", () => {
  it("reports itself as self-hosted", async () => {
    const request = await start();
    const res = await request("/v1/health");
    expect(await res.json()).toEqual({
      service: "hatoba-sync",
      version: VERSION,
      api: 1,
      initialized: false,
      self_hosted: true,
    });
    expect(res.headers.get("Cache-Control")).toBe("no-store");
  });

  it("keys rate limits by the connection, whatever CF-Connecting-IP the client sends", async () => {
    vi.useFakeTimers({ toFake: ["Date"], now: 1_800_000_000_000 });
    const request = await start();
    await setUp(request);
    for (let i = 0; i < 10; i++) {
      const res = await request("/v1/login", wrongLogin({ "CF-Connecting-IP": `198.51.100.${i}` }));
      expect(res.status, `attempt ${i + 1}`).toBe(401);
    }
    const limited = await request("/v1/login", wrongLogin({ "CF-Connecting-IP": "198.51.100.200" }));
    expect(limited.status).toBe(429);
  });

  it("keys rate limits by the configured proxy header, taking the address the proxy added", async () => {
    vi.useFakeTimers({ toFake: ["Date"], now: 1_800_000_000_000 });
    const request = await start("X-Forwarded-For");
    await setUp(request);
    for (let i = 0; i < 10; i++) {
      const res = await request("/v1/login", wrongLogin({ "X-Forwarded-For": `10.0.0.${i}, 203.0.113.5` }));
      expect(res.status).toBe(401);
    }
    expect((await request("/v1/login", wrongLogin({ "X-Forwarded-For": "203.0.113.5" }))).status).toBe(429);
    expect((await request("/v1/login", wrongLogin({ "X-Forwarded-For": "203.0.113.6" }))).status).toBe(401);
  });

  it("refuses setup without a configured setup token", async () => {
    server = createSyncServer({ db });
    await new Promise<void>((resolve) => server!.listen(0, "127.0.0.1", resolve));
    const { port } = server.address() as AddressInfo;
    const res = await fetch(`http://127.0.0.1:${port}/v1/setup`, post({}, { Authorization: "Bearer x" }));
    expect(res.status).toBe(503);
    expect(await res.json()).toMatchObject({ error: "setup_token_not_configured" });
  });
});

describe("SQLite in place of D1", () => {
  it("rolls back the whole batch when one statement fails", async () => {
    await expect(
      db.batch([
        db.prepare("INSERT INTO items (id, envelope, revision, seq, updated_at) VALUES (?, ?, 1, 1, 0)").bind("a", "x"),
        db.prepare("INSERT INTO no_such_table VALUES (1)"),
      ]),
    ).rejects.toThrow();
    expect(await db.prepare("SELECT COUNT(*) AS n FROM items").first<{ n: number }>()).toEqual({ n: 0 });
  });

  it("reports changed rows and RETURNING rows, and no changes for a read", async () => {
    await db.prepare("INSERT INTO items (id, envelope, revision, seq, updated_at) VALUES ('a', 'x', 1, 1, 0)").run();
    const [update, read] = await db.batch([
      db.prepare("UPDATE items SET revision = revision + 1 WHERE id = ? RETURNING revision").bind("a"),
      db.prepare("SELECT id FROM items"),
    ]);
    expect(update).toMatchObject({ results: [{ revision: 2 }], meta: { changes: 1 } });
    expect(read).toMatchObject({ results: [{ id: "a" }], meta: { changes: 0 } });
  });

  it("refuses to bind undefined, as D1 does", () => {
    expect(() => db.prepare("SELECT ?").bind(undefined)).toThrow(TypeError);
  });

  it("applies each migration once and records it as wrangler does", async () => {
    expect(db.migrate(MIGRATIONS)).toEqual([]);
    const { results } = await db.prepare("SELECT name FROM d1_migrations").all<{ name: string }>();
    expect(results.map((row) => row.name)).toEqual(["0001_init.sql"]);
  });
});
