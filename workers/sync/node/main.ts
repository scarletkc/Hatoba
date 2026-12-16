import { fileURLToPath } from "node:url";
import { VERSION } from "../src/config";
import { SqliteD1 } from "./database";
import { createSyncServer } from "./server";

const env = process.env;
const port = Number(env.PORT ?? 8080);
const databasePath = env.DATABASE_PATH ?? "hatoba-sync.db";
// Beside the bundle in dist/, and beside this file when run from source.
const migrations = fileURLToPath(new URL("../migrations/", import.meta.url));

const db = new SqliteD1(databasePath);
for (const name of db.migrate(migrations)) console.log(`applied migration ${name}`);
if (!env.SETUP_TOKEN) console.warn("SETUP_TOKEN is not set, so the first device cannot set up sync");

const server = createSyncServer({ db, setupToken: env.SETUP_TOKEN || undefined, ipHeader: env.IP_HEADER || undefined });
server.listen(port, env.HOST || undefined, () => console.log(`hatoba-sync ${VERSION} listening on port ${port}`));

// As PID 1 in a container, Node gets no default handling of these signals.
for (const signal of ["SIGINT", "SIGTERM"] as const) {
  process.on(signal, () => {
    server.close(() => {
      db.close();
      process.exit(0);
    });
    server.closeIdleConnections();
  });
}
