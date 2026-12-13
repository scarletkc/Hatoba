// With --worker, sets the sync Worker version instead, which a change to the Worker raises.
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { pathToFileURL } from "node:url";
import { parseArgs } from "node:util";
import { SKILL_FILE, previousRelease, setSkillVersion, skillChangedSince } from "./notes.mjs";
import {
  NOTES_DIR,
  ROOT,
  VERSION_FILES,
  WORKER_VERSION_FILES,
  nextVersion,
  planBump,
  readVersion,
} from "./version.mjs";

const MODELS_DEV_SNAPSHOT = "crates/hatoba-ai/src/models/models-dev.json";

/**
 * Raises `metadata.hatoba-version` in `skills/hatoba-cli/SKILL.md` only when the skill itself
 * substantively changed since the previous release, so unchanged releases never mark existing
 * installations out of date.
 */
export function planSkillBump(root, changes, version) {
  const previous = previousRelease(version, root);
  if (previous === null || !skillChangedSince(previous, root)) return null;
  const current = readFileSync(join(root, SKILL_FILE), "utf8");
  const updated = setSkillVersion(current, version);
  if (updated === current) return null;
  changes.set(SKILL_FILE, updated);
  return SKILL_FILE;
}

export function planNote(root, changes, version, title) {
  const heading = title.trim();
  if (!heading || heading.includes("\n")) throw new Error("--note needs a title on one line.");
  const path = `${NOTES_DIR}/${version}.md`;
  if (existsSync(join(root, path))) throw new Error(`${path} already exists; edit it instead.`);
  changes.set(path, `## ${heading}\n\n`);
  return path;
}

function main() {
  const { values, positionals } = parseArgs({
    allowPositionals: true,
    options: {
      note: { type: "string" },
      worker: { type: "boolean", default: false },
      "dry-run": { type: "boolean", default: false },
    },
  });
  if (positionals.length > 1) throw new Error("Pass one version: patch, minor, major, or VERSION.");
  if (values.worker && values.note !== undefined)
    throw new Error("--note starts a release note; a Worker version has none.");
  const files = values.worker ? WORKER_VERSION_FILES : VERSION_FILES;
  const current = readVersion(ROOT, files);
  const version = nextVersion(current, positionals[0] ?? "patch");
  const changes = planBump(ROOT, version, files);
  if (!values.worker) planSkillBump(ROOT, changes, version);
  const note = values.note === undefined ? null : planNote(ROOT, changes, version, values.note);
  const dryRun = values["dry-run"];
  for (const [path, contents] of changes) {
    if (!dryRun) {
      mkdirSync(dirname(join(ROOT, path)), { recursive: true });
      writeFileSync(join(ROOT, path), contents);
    }
    const verb = path === note ? (dryRun ? "Would create" : "Created") : dryRun ? "Would update" : "Updated";
    console.log(`${verb} ${path}`);
  }
  if (!values.worker) {
    // The models.dev data the app ships. A release does not wait for models.dev: when it cannot be
    // reached, the snapshot stays as the last release had it.
    if (dryRun) console.log(`Would update ${MODELS_DEV_SNAPSHOT}`);
    else {
      try {
        execFileSync("cargo", ["run", "--quiet", "-p", "hatoba-ai", "--example", "models_dev_snapshot"], {
          cwd: ROOT,
          stdio: "inherit",
        });
      } catch {
        console.warn(`Could not refresh ${MODELS_DEV_SNAPSHOT}; it stays as it is.`);
      }
    }
  }
  console.log(`${current} -> ${version}`);
  if (note && !dryRun) console.log(`Write the body of ${note} before releasing.`);
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    main();
  } catch (error) {
    console.error(error.message);
    process.exit(1);
  }
}
