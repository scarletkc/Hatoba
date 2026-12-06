# Agent notes for Hatoba

What a coding agent must know before changing this repository. What the docs already say has its
home there: this file points to it instead of repeating it, and the doc wins when a pointer here
disagrees with it. The rest is the owner's calls that no doc spells out, on UI copy, translations,
the assistant's prompts, docs and shipping. Those parts say "stated only here".

Sessions that the owner runs follow all of it. An agent that works for an outside contributor
follows [CONTRIBUTING.md](CONTRIBUTING.md) wherever it asks for more than this file: the pull
request template, a linked issue, screenshots, branch names, the full set of checks, and a change
that keeps to its issue. The
[PR policy workflow](.github/workflows/pr-policy.yml) closes an outside pull request that lacks one
of the first three.

## Never

- Never break a [core principle](docs/hatoba-spec.md#32-core-principles) or the
  [security model](docs/hatoba-spec.md#4-security-model-and-encryption). The first principle
  applies to every new command and event: nothing sent to the frontend holds the vault key, a
  private key or a password in plaintext.
- Never change the security model, encryption, a data format or the sync protocol before the owner
  agrees, and change the spec in the same pull request:
  [Include what the issue needs](CONTRIBUTING.md#include-what-the-issue-needs).
- Never edit an existing migration, and never change the app version outside a release:
  [Open a pull request](CONTRIBUTING.md#open-a-pull-request), [Release Hatoba](docs/releasing.md).
- Stated only here: no `Co-authored-by` trailer that credits a coding agent, in a commit or in a
  pull request body. A squash merge copies the trailers of the branch's commits into the commit on
  `main`.

## Build, run, check

- `pnpm dev` runs the frontend in a browser on the mock backend with sample data, and URL
  parameters select its states: [Run](docs/development.md#run).
- `hatoba-desktop` embeds the frontend build, so run `pnpm build` once before the first `cargo`
  command: [Testing](docs/development.md#testing).
- Stated only here: CI runs every suite on each pull request, so locally run only the tests and
  checks that cover what you changed.
- The SSH integration tests run only on Linux:
  [SSH integration tests](docs/development.md#ssh-integration-tests).
- Check a changed page at the smallest window size with the AI panel open, in each language, and
  a changed shared component in the gallery: [Run](docs/development.md#run).
- A changed Rust command, event or DTO needs new bindings:
  [Update the TypeScript bindings](docs/development.md#update-the-typescript-bindings).
- Format and lint: [Checks before committing](docs/development.md#checks-before-committing).

## Rules every change follows

- The rules in the [spec](docs/hatoba-spec.md#0-scope-and-conventions) bind the code: the core
  principles, the security model, the data formats and the sync protocol.
  [Out of scope](docs/hatoba-spec.md#12-out-of-scope) lists what Hatoba doesn't do.
- [Open a pull request](CONTRIBUTING.md#open-a-pull-request) lists what each change keeps to: UI
  from the shared components and design tokens, copy in the locale files, the spec and the other
  docs updated with the behavior, and a new migration for a schema change.
- A change to UI, settings or a feature updates the built-in `hatoba` skill:
  [Keep the built-in skill current](docs/development.md#keep-the-built-in-skill-current).
- A change to the `hatoba` command updates `HELP`, not the coding agents' skill:
  [Keep the coding agents' skill short](docs/development.md#keep-the-coding-agents-skill-short).
- A change to the sync Worker raises its version:
  [Raise the Worker version](docs/development.md#raise-the-worker-version).

## Docs and comments

Stated only here.

- The code is the source of truth for what Hatoba does. When a doc or a comment describes it
  differently, the code wins: fix or delete the description. Rules are the opposite case: code that
  breaks a core principle, the security model, or a format or protocol that older apps and Workers
  depend on is a bug in the code.
- Don't write into a doc how the code works: such text is out of date as soon as the code changes.
  Docs hold what can't be read from the code: how to build, use and release the app, rules and
  scope, the contracts with what is deployed separately, and why a decision was made.
- Comments say why, not what: a reason, an invariant, a trap, or a fact about an external system.
  Before writing a comment that explains what code does, try a better name or a smaller function.

## Copy and UI

Stated only here.

### Judge like this

- **Do what comparable apps do, then decide yourself.** The apps are listed in
  [principle 5 of spec §3.2](docs/hatoba-spec.md#32-core-principles), which also limits the text
  shown up front. What modern apps ship beats older platform guidelines: buttons and menu items
  have no trailing "…" (#316) although the macOS and Windows guidelines ask for one. Only progress
  text and placeholders keep it. Conveniences survive the cuts: an MCP preset only fills in fields,
  but its "create token" link stays (#116).
- **Design for someone opening Hatoba for the first time.** Add no "moved here" hint, migration note
  or note for existing users.
- **Every sentence holds in every state, mode and platform.** *Counter-example: a Touch ID error told
  the user to use their master password, which is wrong for a vault unlocked with a PIN (#217).*
- **Leave out what users can't see.** Release notes and posts don't mention prompt rewrites or
  refactors.

### UI copy

- English uses Title Case for buttons, menu items, tabs, section headers, setting labels that are
  noun phrases, and the titles of dialogs that do something. It uses sentence case for switch
  labels, choices, tooltips, status lines, empty states and titles that are questions. The website
  uses sentence case for its buttons and links. No em dash, exclamation mark, "please" or "we".
- Labels say what happens, and don't read like their neighbors. "Auto-start" next to a Start button
  became "Start on connect" (#284), and "Leave Out of Dashboard" became "Don’t Read Usage" (#306).
- Hints show only when they apply, and never refer to something the reader hasn't seen (#234).
- Delete confirmations don't explain sync: "This can’t be undone." is enough.
- The UI implies nothing the user didn't do. The permission mode divider shows only when the mode
  changes, because on the first message it read like a switch nobody made (#160).

### Translations

- zh-TW is written for Taiwan, not converted: 「」 quotes and Taiwan terms (連線, 終端機, 連接埠轉送,
  工作階段). OpenCC gives a first draft at most (#329).
- Developer-facing errors stay in English, as other tools leave them: `AppError.detail` and
  messages from MCP servers. Translate a whole family of errors or none of it.
- Every language looks the same: the same sizes, weights and line heights, and no line break inside
  a CJK word.

### The assistant's prompt and tool descriptions

- The prompt holds the context, how to choose tools, and rules that span tools. A tool description
  holds what the tool does, its limits with exact numbers, its preconditions, and what to do when it
  fails. Lists of allowed values go in the schema. Nothing is said in both places (#105, #242).
- Every statement holds in every permission mode, and the prompt names no value that a user setting
  decides: the current value arrives as a note in the messages (#160).
- No IMPORTANT, MUST or capitals for emphasis, no extra line that restates a rule more firmly, and no
  prompt variants per model.
- Explain only what is active. The prompt explained `<mcp_tools>` even when no tools were deferred,
  and models told users that tools were missing (#336).
- Names and parameters mean what a model expects: `read_terminal` with `lines: 5` returns the last
  five lines. One concept gets one word: memory notes and the `memory` tool both say `scope` (#276).
- A prompt change starts from a real model mistake, a false statement or a repeated fact. A
  reviewer's "this could be spoofed" is not a reason to add text.

### Docs

- The built-in `hatoba` skill names no outside tools, and no alternatives to what the app shows.
- The README's only media is the promo video. No screenshots, no translated README, no links to
  policy files.
- Positioning copy (the tagline, the README intro, the website's headings, the repository
  description) promises nothing about how the AI is provided: no "bring your own key", no "Hatoba
  runs no AI service".
- Docs record no verification status, such as "verified on a real Mac" or "not yet tested on
  Linux". Ask the owner what has been checked.

### Look and behavior

- Nothing changes size when its state changes. A button doesn't carry status: progress goes in the
  status line (#284, #285, #305).
- Reuse a pattern the app already has before making a new one: the keys list works like the hosts
  list (#390), and key sequences are edited as chips like host tags (#234).
- AI surfaces follow Claude Code and Codex: the model picker on the right of the composer, the
  thinking level always shown, a context ring colored rather than labeled with a percentage.
- Follow the platform: no tray icon on macOS, menus that behave like native ones, and Ctrl with the
  mouse wheel changes the terminal's font size, not the window's.

## Deciding on your own

Stated only here.

Decide yourself, and say what you chose in one line of the pull request or reply: all wording in
every language, including strings the owner wrote earlier; layout and interaction details; which of
two reasonable options to take. Don't hand these back as a list of uncertain spots, screenshots for
the owner to judge, or a menu of options. When the owner asks "is this reasonable?" or "what do
others do?", check comparable apps and come back with a decision.

Fix a small problem you find outside the change along with it, and say what you fixed in the same
line. Report a larger one and leave it alone.

Ask the owner first about positioning copy and anything published under the owner's name, about
departing from what comparable apps do in either direction, and about product scope: adding or
removing a settings page, a feature, or the way into one.

External contributors get no work on copy, translations, docs, prompts or how the UI looks. When
their pull request still gets these wrong after a review, keep their logic and rewrite everything a
user or the model reads in an owner pull request, with `Co-authored-by: <contributor>` in its body
(#234 became #242).

## Landing a change

Commits and pull request titles follow Conventional Commits, pull requests are squash-merged, and
the title becomes the commit on `main`: [Write commits](CONTRIBUTING.md#write-commits),
[Open a pull request](CONTRIBUTING.md#open-a-pull-request). The changelog sorts commits by their
type: [Release notes](docs/releasing.md#release-notes).

The rest of this section is stated only here, and is how the owner's sessions work.

### Commits and pull requests

- On long work, commit a checkpoint whenever a milestone is done.
- The pull request body is a few sentences on what changed and why, because it becomes the squash
  commit's body word for word. Skip the pull request template and its checklist.

### Review bots

CodeRabbit, Devin Review and Codex review each pull request. CI decides the merge, not the bots.

- A bot's comment is a lead, not a verdict. Check its claim against the code, the docs or a primary
  source before acting on it, and don't write a claim you couldn't confirm into code or docs as fact.
- Fix what a real user or maintainer plausibly runs into: a state the app can reach, an input it
  can receive, a platform it supports. Add no fallback for a case that nothing can produce.
- Decline the rest: reply in the thread with the reason, then resolve it.
- After a round of fixes, ask for one more `@codex review` at most.
- Comments you post on GitHub are the owner's words: first person, no AI footer. A problem that
  belongs to another open pull request of the owner's goes there as a comment.
- Moving code reopens a CodeQL alert that was dismissed at the old path. Ask the owner to dismiss the
  new one with the old reason.

### Merge

1. Wait for CI. A pull request that changes only Markdown can merge right away: add `--admin` to
   the command below to skip the checks.
2. Read the pull request's comments (`gh pr view <n> --comments`): the owner posts reviews there.
3. Run `gh pr merge --repo scarletkc/Hatoba <n> --squash`. The ruleset requires the CI checks but
   no approval. If GitHub refuses because the branch is behind `main`, run
   `gh pr update-branch --repo scarletkc/Hatoba <n>`, wait for CI again, and retry.
4. If you made a worktree yourself with `git worktree add`, remove it with `git worktree remove
   <path>`. On Windows it leaves the `node_modules` links behind, so delete the rest with
   `Remove-Item -LiteralPath <path> -Recurse -Force` and run `git worktree prune`. Then delete the
   local branch with `git branch -D <branch>`. Leave the worktree the app made for your session, the
   one you run in: archiving the session cleans it up.

## Read before touching

- The vault, encryption, an item type or sync: spec
  [§4](docs/hatoba-spec.md#4-security-model-and-encryption),
  [§5](docs/hatoba-spec.md#5-data-model) and [§6](docs/hatoba-spec.md#6-sync).
- Connections, the terminal, SFTP or port forwarding: spec
  [§7](docs/hatoba-spec.md#7-ssh-requirements).
- A page, or anything a platform does differently: spec
  [§9](docs/hatoba-spec.md#9-ui-requirements), with Windows in §9.1 and macOS in §9.2.
- A command or event between the frontend and Rust: spec
  [§10](docs/hatoba-spec.md#10-ipc-conventions).
- The AI assistant: [ai-assistant.md](docs/ai-assistant.md), its architecture and requirements.
- The website or its docs pages: [Website](docs/development.md#website).
- Workflows, the version, release notes or the package managers: [releasing.md](docs/releasing.md).
- A security report or fix: [SECURITY.md](SECURITY.md), what counts as a vulnerability.
