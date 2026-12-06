import { existsSync } from "node:fs";
import { join } from "node:path";
import { repoRoot } from "./docs";

const DEMO_DIR = "apps/site/public/demo";

export function demoBuilt(): boolean {
  return existsSync(join(repoRoot(), DEMO_DIR, "index.html"));
}
