import { fileURLToPath } from "node:url";
import { defineConfig } from "vitest/config";

const path = (relative: string) => fileURLToPath(new URL(relative, import.meta.url));

/** Runs the Worker's tests, and the self-hosted server's own, on Node with SQLite in place of D1. */
export default defineConfig({
  resolve: {
    alias: {
      "cloudflare:workers": path("./test/node/cloudflare-workers.ts"),
      "cloudflare:test": path("./test/node/cloudflare-test.ts"),
    },
  },
  test: {
    environment: "node",
    execArgv: ["--disable-warning=ExperimentalWarning"],
    include: ["test/*.test.ts", "test/node/*.test.ts"],
    setupFiles: ["./test/setup.ts"],
  },
});
