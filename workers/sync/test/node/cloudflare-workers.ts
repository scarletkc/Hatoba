// Stands in for `cloudflare:workers` when vitest.node.config.ts runs the Worker's tests on Node.
import app from "../../src/index";
import { SqliteD1 } from "../../node/database";
import { createBindings } from "../../node/server";

const db = new SqliteD1(":memory:");

// The tests compare /v1/health with what a Cloudflare deployment answers.
export const env = {
  ...createBindings(db, "test-setup-token-0123456789abcdef"),
  SELF_HOSTED: undefined,
  TEST_MIGRATIONS: [],
};

export const exports = { default: { fetch: (request: Request) => app.fetch(request, env) } };
