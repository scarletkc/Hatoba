# Development guide

Build, run, and test Hatoba locally. [`.github/workflows/ci.yml`](../.github/workflows/ci.yml) has the full set of checks that CI runs.

## Requirements

- Rust stable, a current release of Node.js 22 or 24 (Astro and jsdom refuse older ones), and pnpm (the version is in `packageManager` in the root [`package.json`](../package.json)).
- Windows: WebView2 (included in Windows 11).
- macOS 13 or later: the Xcode Command Line Tools (`xcode-select --install`), and Rust from [rustup](https://rustup.rs/). The Rust version that Homebrew installs may be older than `rust-version` in the root [`Cargo.toml`](../Cargo.toml), so make sure `rustc --version` reports the rustup toolchain.
- Linux: the Tauri dependencies, such as `libwebkit2gtk-4.1-dev`. [`setup-tauri-linux`](../.github/actions/setup-tauri-linux/action.yml) has the full list that CI installs.
- The SSH integration tests and the end-to-end test need an OpenSSH server (`sshd`).

## Run

```sh
pnpm install
pnpm tauri dev            # Start the desktop app
pnpm dev                  # Start only the frontend, with a mock backend in the browser
```

A release build runs one Hatoba at a time and hands the arguments of a second launch to it ([§8.2](hatoba-spec.md#82-hosts)). A development build skips this, so it can run beside the installed app, unless `HATOBA_SINGLE_INSTANCE` is set.

In the browser, `pnpm dev` uses the mock backend in `apps/desktop/src/ipc/mock` with sample data. URL parameters switch demo states, such as `?state=locked` and `?sync=conflict`. The comment on `createMockApi` in `apps/desktop/src/ipc/mock/index.ts` lists most of them, and the AI mocks beside it (`ai.ts`, `aiSettings.ts`, `aiExtensions.ts`, `aiMemory.ts`) list theirs.

`/?gallery` opens the component gallery instead of the app: every control and pattern in `packages/ui` (`@hatoba/ui`) in each state, in light, dark or side by side, at either density. Check it after changing a shared component. Only development builds include it.

Check a changed page in a browser window of the smallest window size with the AI panel open, in each language, since labels differ in length ([narrow pages in §9](hatoba-spec.md#9-ui-requirements)).

## Build

`pnpm tauri build --no-sign` produces the NSIS installer on Windows, and the deb package and the AppImage on Linux, without the update signatures that only release builds carry.

On macOS, don't pass `--no-sign`: it also drops the ad-hoc code signature, and Apple Silicon Macs report an app without one as damaged once it is downloaded or copied from another Mac. Turn off the update artifacts instead, and the build produces the app bundle and the DMG:

```sh
pnpm tauri build --config '{"bundle":{"createUpdaterArtifacts":false}}'
```

## Testing

CI runs these suites on pull requests, so locally run only the tests you added or edited, each by its own name.

Don't write flaky tests: a test gives the same result on every run, on a slow machine too and while the other tests run beside it. So it waits for a condition instead of a fixed time, sets the clock and the random seed it depends on, and relies on nothing that another test can take, such as a port it has just closed. To test a refused connection, connect to `127.0.0.1:1`.

`hatoba-desktop` embeds the frontend build output at compile time, so build the frontend once before your first `cargo` command:

```sh
pnpm build
```

Then, to run a whole suite:

```sh
cargo test --workspace                # Rust unit tests
cargo test -p hatoba-assistant        # The AI assistant's tests alone, without building Tauri
pnpm typecheck && pnpm test           # Frontend type check and unit tests
node --test "scripts/**/*.test.mjs"   # Release and CI scripts
python -m unittest discover -s packaging/microsoft-store   # The Microsoft Store listing
```

[§12 of the architecture and requirements](hatoba-spec.md#12-testing) lists what is checked by hand before a release.

### Sync sequences

`sync::tests::sequences` in `hatoba-core` runs random edits, deletions, syncs and lost answers on two devices, and checks that they end up equal without losing a version (§6.4). Its seed is fixed, so CI tries the same sequences every time. After changing the sync engine, the store or the conflict rules, try others:

```sh
PROPTEST_RNG_SEED=1 PROPTEST_CASES=4000 cargo test -p hatoba-core --lib sync::tests::sequences
```

A failure prints the shortest sequence that still fails. Add it to `sync/tests.rs` as a test of its own along with the fix.

### SSH integration tests

These tests start a throwaway local `sshd` and need the OpenSSH server installed. They are skipped unless `HATOBA_SSH_IT=1` is set. The test harness needs `/run/sshd`, the privilege separation directory of Linux OpenSSH, so run them on Linux; CI runs them only in the `rust-linux` job.

```sh
HATOBA_SSH_IT=1 cargo test -p hatoba-ssh
HATOBA_SSH_IT=1 cargo test -p hatoba-desktop reload_tests   # Files still edited when the window reloads
```

### Sync Worker

Run these in `workers/sync`:

```sh
npm install
npm run typecheck
npm test               # Vitest, runs every API test on local workerd with a local D1, then on Node with SQLite
```

Each test starts with an empty local D1, and the migrations are applied when the test run starts. `npm run test:node` runs the second half alone: the same API tests against the self-hosted server's SQLite in place of D1, plus that server's own tests in `test/node`.

For manual debugging:

```sh
cp .dev.vars.example .dev.vars        # Its SETUP_TOKEN is for local use only
npm run db:migrate:local
npm run dev                           # http://localhost:8787
```

Local `wrangler dev` has no `CF-Connecting-IP` header, so all requests share one rate limit counter.

To run the self-hosted server instead, on http://localhost:8080 with its database in `hatoba-sync.db` (it needs Node 22.13 or later, for `node:sqlite`):

```sh
npm run build:server
SETUP_TOKEN=local-setup-token-0123456789 npm run start:server
```

`docker build -t hatoba-sync .` builds its image.

### Statistics Worker

`workers/telemetry` counts the [usage statistics](../PRIVACY.md#usage-statistics), in the project's own Cloudflare account. Its [README](../workers/telemetry/README.md) covers testing, deploying, and reading them. Development builds send none.

### In-app deployment

`pnpm tauri build` packages the Worker for [in-app deployment](hatoba-spec.md#67-in-app-deployment) with `scripts/worker/bundle.mjs`, and `build.rs` embeds the package. Other builds, such as `pnpm tauri dev` and `cargo test`, embed the package from the last run of `pnpm worker:bundle`, and without one the deploy commands report that the build has no Worker bundle. Run it again after changing the Worker. `pnpm worker:bundle --no-install` skips `npm ci` and uses the dependencies already installed in `workers/sync`.

### Client and Worker integration

`crates/hatoba-core/tests/worker_live.rs` syncs the Rust client with a real Worker running in `wrangler dev`, and is skipped unless `HATOBA_WORKER_URL` is set. The comment at the top of that file has the commands that start the Worker and run the test. The self-hosted server works in its place: start it with an empty database, point `HATOBA_WORKER_URL` at it, and set `HATOBA_SETUP_TOKEN` to its setup token.

### End-to-end smoke test

Linux only. See [Run the end-to-end smoke test](../apps/desktop/e2e/README.md).

### Signed updates

The tests in `apps/desktop/src-tauri/src/update.rs` run the updater against a mock endpoint and a mock list of releases. To try an update end to end on Windows without publishing a release, install a test build and serve it a newer one from this machine. The test builds have their own name, identifier, and executable, so they install next to Hatoba without touching it or its vault.

1. Generate a throwaway key outside the repository:

   ```sh
   pnpm tauri signer generate --ci -p test -w <dir>/test.key
   ```

2. Write `<dir>/old.json`, with the contents of `<dir>/test.key.pub` as `pubkey`:

   ```json
   {
     "productName": "Hatoba Update Test",
     "mainBinaryName": "HatobaUpdateTest",
     "identifier": "app.hatoba.updatetest",
     "version": "1.0.0",
     "plugins": {
       "updater": {
         "pubkey": "<contents of test.key.pub>",
         "endpoints": ["http://127.0.0.1:18765/latest.json"],
         "dangerousInsecureTransportProtocol": true
       }
     }
   }
   ```

   Write `<dir>/new.json` with the same contents and `"version": "1.0.1"`. Both versions are stable ones: a prerelease version looks for updates in the GitHub releases instead of the configured endpoint.

3. Build each version, and copy its installer and `.sig` out of `target/release/bundle/nsis` before the next build:

   ```sh
   export TAURI_SIGNING_PRIVATE_KEY=<dir>/test.key TAURI_SIGNING_PRIVATE_KEY_PASSWORD=test
   pnpm tauri build --bundles nsis --config <dir>/old.json
   pnpm tauri build --bundles nsis --config <dir>/new.json
   ```

4. Run the older installer, then serve the newer one:

   ```sh
   node scripts/release/serve-update.mjs --installer "<dir>/Hatoba Update Test_1.0.1_x64-setup.exe" --pubkey <dir>/test.key.pub
   ```

5. Open **Hatoba Update Test** and create a vault. It finds the newer version and downloads it, and **Settings → About** says that the version installs when you quit. Then test either way to install it:
   - Quit from the tray menu. No window shows, and the next launch is the newer version.
   - Choose **Restart and Update**. Hatoba closes, the installer runs without a window, and the new version opens.
6. Uninstall **Hatoba Update Test** in the Windows settings, delete `%LOCALAPPDATA%\app.hatoba.updatetest`, and delete the throwaway key.

On Linux, build with `--bundles deb,appimage` and copy the packages out of `target/release/bundle/deb` and `target/release/bundle/appimage`. Install the older deb package or run the older AppImage, then pass the newer package of the same kind to `serve-update.mjs`, which serves it under the key that kind of build looks for in `latest.json`. The deb package doesn't install on quit: choose **Download and Install** in **Settings → About**. Afterwards, remove the deb package with `sudo apt remove hatoba-update-test`, and delete `~/.local/share/app.hatoba.updatetest`, `~/.cache/app.hatoba.updatetest`, and the throwaway key.

On macOS, build each version with `--bundles app` and copy `Hatoba Update Test.app`, `Hatoba Update Test.app.tar.gz`, and its `.sig` out of `target/release/bundle/macos` before the next build. Copy the older app to Applications and open it, then pass the newer `.app.tar.gz` to `serve-update.mjs`. The updater replaces the app, and opens it again only after **Restart and Update**. Afterwards, delete the app, `~/Library/Application Support/app.hatoba.updatetest`, `~/Library/Caches/app.hatoba.updatetest`, and the throwaway key.

## Update the TypeScript bindings

After changing a Rust command, event, or DTO, regenerate `apps/desktop/src/ipc/bindings.ts`:

```sh
cargo test -p hatoba-desktop export_bindings
```

The frontend has no IPC types of its own: `apps/desktop/src/ipc/types.ts` re-exports the bindings, and `HatobaApi` in `apps/desktop/src/ipc/api.ts` is derived from their `commands`. So `pnpm typecheck` fails wherever the frontend or the browser mock no longer matches a changed command or DTO, and the doc comments on the Rust items are what the frontend's editor shows. CI fails when the bindings are out of date.

## Raise the Worker version

The sync Worker has a version of its own, separate from the app version. A pull request that changes the Worker raises it ([Versions in §6.7](hatoba-spec.md#worker-bundle)), and `workerInputs` in [`scripts/ci/worker-version.mjs`](../scripts/ci/worker-version.mjs) lists the files, dependencies, and `tsconfig.json` options that count. From the repository root:

```sh
node scripts/release/bump.mjs --worker patch   # Or minor, major, or an explicit version
node scripts/ci/worker-version.mjs             # Compare with where the branch left origin/main
```

The Sync Worker job in CI runs the same check against the base branch, and fails when the Worker changed but its version did not.

## Keep the built-in skill current

The AI assistant ships with a built-in `hatoba` skill in [`crates/hatoba-ai/src/skills/builtin/hatoba`](../crates/hatoba-ai/src/skills/builtin/hatoba). Its `SKILL.md` and `references/` files describe the current interface, settings, and features, so the assistant can answer questions about Hatoba, and the [website](#website) publishes them as its docs. A pull request that adds, renames, or removes UI, settings, or a feature that the skill describes updates the skill in the same pull request.

- Each file stays under 15,000 characters, half of `MAX_RESULT_CHARS` in `crates/hatoba-ai/src/tools/results.rs`, above which `read_skill` shortens a file.
- Name UI labels in English, copied character for character from the `en` message tables in `apps/desktop/src/i18n/locales`. The other languages go in the label files, not the text.
- The label files in `references/labels/` give those labels in each other language, by file and `## ` section, so the assistant can quote what the user sees. They are written from `AREAS` in `apps/desktop/src/i18n/hatobaSkillLabels.ts`, which lists the message keys of each section; only messages without a `|` can be listed, and a placeholder such as `{host}` stays in the text. To add a label, add its key there and write the files again (below). A new language gets its files from `LANGUAGE_NAME` in the same file, and each new file goes in `SKILL.md`'s list and in `crates/hatoba-ai/src/skills/builtin.rs`.
- `{{HATOBA_VERSION}}` in `SKILL.md` is a placeholder that the app replaces with the running version.

`apps/desktop/src/i18n/hatobaSkill.test.ts` runs with `pnpm test`. It checks the label files against the message tables, the sections they name, the frontmatter, the size limit, and the links between the files. After a label changes, write the label files again:

```bash
pnpm --filter @hatoba/desktop exec vitest run src/i18n/hatobaSkill.test.ts -u
```

## Keep the coding agents' skill short

[`skills/hatoba-cli`](../skills/hatoba-cli/SKILL.md) is the skill that coding agents install to use the `hatoba` command. It tells them to run `hatoba --help` first, so the commands, options, exit codes, and prompts are described in `HELP` in [`crates/hatoba-cli/src/args.rs`](../crates/hatoba-cli/src/args.rs), and a change to the command updates `HELP`, not the skill. The skill keeps a line only when the help doesn't say it and an agent would get it wrong without it, such as following a host's `ai_notes`, or giving a call that waits for the user a long timeout. It leaves out:

- what the help already says;
- what agents do anyway, such as asking when several hosts fit, or passing a server's message on to the user;
- general shell knowledge, such as quoting or batch flags. A Hatoba bug that agents trip over is fixed in Hatoba, not worked around in the skill.

Claude Code, Codex, and DeepSeek Harness get the skill as a plugin from `hatoba-agent-plugin` on npm, whose source is [`packaging/agent-plugin`](../packaging/agent-plugin). For Claude Code and Codex it is a plugin with the manifest in `.claude-plugin/plugin.json` and `.codex-plugin/plugin.json`, which the marketplaces in the repository's [`.claude-plugin/marketplace.json`](../.claude-plugin/marketplace.json) and [`.agents/plugins/marketplace.json`](../.agents/plugins/marketplace.json) install from npm. For DeepSeek Harness it is a bundle: `dsh.bundle` in its `package.json` names `cordis.patch.yml`, which mounts `index.mjs`, a skill provider for the package's `skills/`, by the package's name. [`scripts/release/agent-plugin.mjs`](../scripts/release/agent-plugin.mjs) writes the package with `skills/hatoba-cli` and the release's version in each manifest, and each stable release publishes it, as [Package managers](releasing.md#package-managers) describes.

## Website

The website at https://hatoba.fog.moe is an Astro site in [`apps/site`](../apps/site), in English, Simplified and Traditional Chinese, and Japanese. Its text is in `apps/site/src/i18n`, where `en.ts` holds the English that the other files translate. The scripts in [`scripts/media`](../scripts/media/README.md) make its screenshots, the README's promo film, and the repository's social preview. The [Site workflow](../.github/workflows/site.yml) builds it for pull requests that touch it or the desktop frontend, and deploys it to GitHub Pages from `main` and after each release.

```sh
pnpm --filter @hatoba/site dev    # http://localhost:4321
pnpm --filter @hatoba/site test
pnpm --filter @hatoba/site build  # writes apps/site/dist
pnpm --filter @hatoba/site layout:check  # after build: fails when a page moves while it loads (needs Chrome)
```

The build reads the newest release from the GitHub API (set `GITHUB_TOKEN` if it hits the rate limit) and takes the docs from the built-in skill at that release's tag, so they describe the version people download. To preview a change to the docs, run it with `HATOBA_DOCS_REF=worktree`. A new reference file needs a place in `DOC_GROUPS` in [`apps/site/src/lib/docs.ts`](../apps/site/src/lib/docs.ts), which a test checks.

The home page's **Try it in your browser** button swaps its first screenshot for the app's demo at `/demo/`: the browser frontend and its mock backend, built with `--mode demo` for visitors (`VISITOR` in [`apps/desktop/src/ipc/mock/visitor.ts`](../apps/desktop/src/ipc/mock/visitor.ts)). The button shows only when the demo was built before the site:

```sh
pnpm --filter @hatoba/site demo        # writes apps/site/public/demo from the release's tag
pnpm --filter @hatoba/site demo:check  # after build: opens the demo in Chrome and runs it to its first approval card
```

Like the docs, the demo comes from the release's tag, so it shows the version people download, and a release from before the demo builds none. `HATOBA_DEMO_REF=worktree` builds your checkout instead, as pull requests do, and `pnpm dev --mode demo` in `apps/desktop` runs the visitors' version with hot reload.

## Format and lint checks

CI runs these checks on every pull request, so there is no need to run them locally:

```sh
cargo fmt --all --check
node scripts/ci/comment-width.mjs   # Rust comment lines within 100 characters, which rustfmt does not wrap
cargo clippy --workspace --all-targets -- -D warnings
pnpm lint           # ESLint for the desktop frontend and packages/ui; warnings fail too
pnpm format:check   # Prettier; `pnpm format` rewrites the files it reports
pnpm duplicates     # jscpd: fails on copied code in Rust, TypeScript and JavaScript outside tests
```

Move copied code into one shared function or component. Where two copies must stay apart, such as two formats that change separately, wrap one in `jscpd:ignore-start` and `jscpd:ignore-end` comments and say why next to them.

ESLint also reports a raw control where `@hatoba/ui` has one, and a file dialog, clipboard or link call outside the shared function for it.

## Troubleshooting

- When you add a dependency in `workers/sync`, npm 10 may fail with `Cannot read properties of null (reading 'edgesOut')`. This is a known npm 10.x issue with resolving the optional peer dependencies of vitest. Upgrade to npm 11 or use pnpm. A plain `npm install` or `npm ci` from the existing `package-lock.json` is not affected.
