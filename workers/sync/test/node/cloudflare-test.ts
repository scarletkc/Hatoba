// Stands in for `cloudflare:test` when vitest.node.config.ts runs the Worker's tests on Node.
import { fileURLToPath } from "node:url";
import type { SqliteD1 } from "../../node/database";

export type D1Migration = { name: string; queries: string[] };

export async function applyD1Migrations(db: SqliteD1): Promise<void> {
  db.migrate(fileURLToPath(new URL("../../migrations/", import.meta.url)));
}
