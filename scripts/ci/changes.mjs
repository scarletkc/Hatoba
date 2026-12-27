// Says whether a pull request changes anything that the Rust jobs in ci.yml build or check, so
// that CI can skip those jobs when it does not. A change to Cargo.toml or Cargo.lock that only
// raises the release version, as a release pull request does, does not count.
import { pathToFileURL } from "node:url";
import { ROOT, gitRaw, nulSeparated } from "../lib/git.mjs";
import { setOutput } from "../lib/github.mjs";
import { onlyVersionChanged } from "../release/version.mjs";

const RUST_INPUTS = [
  "Cargo.toml",
  "Cargo.lock",
  "crates/",
  "apps/desktop/src-tauri/",
  // The Linux job checks that the tests leave this generated file unchanged.
  "apps/desktop/src/ipc/bindings.ts",
  // A hatoba-core test reads the migrations.
  "workers/sync/migrations/",
  // A hatoba-desktop test checks that the Worker counts what the app sends.
  "workers/telemetry/src/values.json",
  // hatoba-desktop embeds the coding agents' skill.
  "skills/hatoba-cli/SKILL.md",
  // comment-width.mjs runs in the Linux job, this script decides which jobs run, and both import
  // scripts/lib/git.mjs. The other scripts run in other jobs or workflows.
  "scripts/ci/comment-width.mjs",
  "scripts/ci/changes.mjs",
  "scripts/lib/git.mjs",
  ".github/actions/",
  ".github/workflows/ci.yml",
];

export const affectsRust = (path) =>
  RUST_INPUTS.some((input) => (input.endsWith("/") ? path.startsWith(input) : path === input));

function main(argv) {
  if (argv.length !== 1) {
    console.error("usage: node scripts/ci/changes.mjs BASE");
    return 2;
  }
  // Without rename detection, a file moved out of a Rust input counts as a change to it.
  const changed = nulSeparated(gitRaw(["diff", "--name-only", "-z", "--no-renames", argv[0], "HEAD"], ROOT));
  const inputs = changed.filter(affectsRust);
  const bumped = inputs.filter((path) => onlyVersionChanged(path, argv[0], "HEAD"));
  const rust = inputs.filter((path) => !bumped.includes(path));
  if (bumped.length > 0) console.log(`Only the release version changed in ${bumped.join(", ")}.`);
  console.log(
    rust.length > 0 ? `Rust inputs changed:\n${rust.map((path) => `  ${path}`).join("\n")}` : "No Rust inputs changed.",
  );
  setOutput("rust", rust.length > 0);
  return 0;
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
  process.exitCode = main(process.argv.slice(2));
}
