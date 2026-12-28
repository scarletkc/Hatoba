# Agent notes for Hatoba

What a coding agent must know before changing this repository. Rules that only some tasks need are
in the [guides by task](#guides-by-task). Where another doc already states a rule, this file or a
guide points to it and that doc wins. The rest is stated only here and in the guides: the owner's
calls on copy, translations, prompts, docs, comments and shipping.

The owner's sessions follow all of it. An agent that works for an outside contributor follows
[CONTRIBUTING.md](CONTRIBUTING.md) where it asks for more: the pull request template, a linked
issue, screenshots, branch names, and a change that keeps to its issue.

## Never

- Never break a [core principle](docs/hatoba-spec.md#32-core-principles) or the
  [security model](docs/hatoba-spec.md#4-security-model-and-encryption). Nothing sent to the
  frontend holds the vault key or a private key in plaintext, or a saved password, API key or MCP
  server value that the user didn't ask to see.
- Never change the security model, encryption, a data format or the sync protocol before the owner
  agrees, and change the spec in the same pull request:
  [CONTRIBUTING.md](CONTRIBUTING.md#include-what-the-issue-needs).
- Never edit an existing migration, and never change the app version outside a
  [release](docs/releasing.md): [CONTRIBUTING.md](CONTRIBUTING.md#open-a-pull-request).
- Stated only here: no `Co-authored-by` trailer that credits a coding agent, in a commit or a pull
  request body, and no commit with an agent as its author. A squash merge copies those trailers from
  the branch's commits into the commit on `main`, and adds one for each author of those commits.
  Where git's own identity is the agent's, as in a cloud session, commit with `--author` set to the
  person you work for, and check `git log --format='%an <%ae>' origin/main..` before you push.

## Guides by task

Read a guide before you start a task it covers:

- [Copy and UI](docs/house-rules/copy-and-ui.md): changes to what users see or read: the UI and
  how it looks or behaves, text in any language including error messages, the README, the website,
  the built-in `hatoba` skill, release notes and posts.
- [Design language](docs/design.md): building or restyling a screen: which component and token to
  use.
- [The assistant's prompt](docs/house-rules/assistant-prompt.md): changes to what the assistant's
  model reads: its system prompt, the tools' descriptions and schemas, and the notes and tool
  results in its messages, most of them in `crates/hatoba-ai/src/tools/`.
- [Pull requests](docs/house-rules/pull-requests.md): opening, updating or merging a pull request,
  answering its reviews, and posting any comment on GitHub.

## Branches and commits

Stated only here, for the owner's sessions.

- Start from the latest `main`: run `git fetch origin main`, then branch from `origin/main`, or
  fast-forward a branch that has no commits yet (`git merge --ff-only origin/main`). A session's
  worktree can be cut from a local `main` that lags behind what other sessions merged.
- On long work, commit a checkpoint whenever a milestone is done.

## Build and check

- `pnpm dev` runs the frontend in a browser on a mock backend with sample data, and
  `hatoba-desktop` needs one `pnpm build` before the first `cargo` command:
  [development guide](docs/development.md).
- Leave tests and checks to CI, which runs them on every pull request: local Rust builds are slow.
  That includes `cargo test`, clippy, and the format and lint checks, also after merging `main`. The
  one exception is the few tests this change adds or edits. Run each by its own name, never through
  a module filter such as `ai::`, a whole crate or the workspace, and never again on code that
  hasn't changed since you, the author or CI ran it. Commands that write files, such as the one for
  the bindings below, still run.
- Still compile the Rust you changed, once, after your last edit: `cargo check -p <crate>`, with
  `--tests` when you changed test code that none of the tests you run compiles. The command for the
  bindings compiles too, so it takes the plain check's place when you run it.
- Write no flaky tests: [what a test may rely on](docs/development.md#testing).
- CI fails on stale TypeScript bindings and on a Worker change without a new Worker version:
  [bindings](docs/development.md#update-the-typescript-bindings),
  [Worker version](docs/development.md#raise-the-worker-version).

## What a change also updates

- A change to UI, settings or a feature updates the built-in `hatoba` skill:
  [Keep the built-in skill current](docs/development.md#keep-the-built-in-skill-current).
- A change to the `hatoba` command updates `HELP`, not the coding agents' skill:
  [Keep the coding agents' skill short](docs/development.md#keep-the-coding-agents-skill-short).

## Code

Stated only here.

- Keep the same logic in one place wherever you can.

## Docs and comments

Stated only here.

- The code is the source of truth for what Hatoba does. When a doc or a comment describes it
  differently, the code wins: fix or delete the description. Rules are the opposite case: code that
  breaks a core principle, the security model, a data format or the sync protocol is a bug in the
  code.
- Don't write into a doc how the code works. Docs hold what can't be read from the code: how to
  build, use and release the app, rules and scope, the contracts with what is deployed separately,
  and why a decision was made.
- Docs record no verification status, such as "verified on a real Mac" or "not yet tested on
  Linux". Ask the owner what has been checked.
- Comments say why, not what: a reason, an invariant, a trap, or a fact about an external system.
  Before writing a comment that explains what code does, try a better name or a smaller function.
- Code, tests and comments cite a spec section only for a rule, a format or a protocol they keep.

## Deciding on your own

Stated only here.

Decide yourself, and say what you chose in one line of the pull request or reply: all wording in
every language, including strings the owner wrote earlier; layout and interaction details; which of
two reasonable options to take. Don't hand these back as a list of uncertain spots, screenshots for
the owner to judge, or a menu of options. When the owner asks "is this reasonable?" or "what do
others do?", check
[comparable apps](docs/hatoba-spec.md#32-core-principles) and come back with a decision.

Fix a small problem you find outside the change along with it, and say what you fixed in the same
line. Report a larger one and leave it alone. A problem that belongs to another open pull request of
the owner's goes there as a comment.

Ask the owner first about
[positioning copy](docs/house-rules/copy-and-ui.md#readme-website-and-built-in-skill) and anything
published under the owner's name, about departing from what comparable apps do in either direction,
and about product scope: adding or removing a settings page, a feature, or the way into one.

External contributors get no work on copy, translations, docs, prompts or how the UI looks. When
their pull request still gets these wrong after a review, keep their logic and rewrite everything a
user or the model reads in an owner pull request, with `Co-authored-by: <contributor>` in its body
(#234 became #242).
