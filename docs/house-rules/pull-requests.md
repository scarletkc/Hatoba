# Pull requests

A pull request's title is a Conventional Commits header and becomes the squash commit on `main`:
[Write commits](../../CONTRIBUTING.md#write-commits). The rest of this guide is stated only here,
for the owner's sessions.

## Open, update and comment

- The pull request body is a few sentences on what changed and why, because it becomes the squash
  commit's body word for word. Skip the pull request template and its checklist.
- Update an open pull request whenever you find it behind `main`
  (`gh pr update-branch --repo scarletkc/Hatoba <n>`): the ruleset merges only a branch that is up
  to date, and GitHub updates none by itself. When GitHub refuses a merge for that reason, step 3
  of [Merge](#merge) decides instead.
- Comments you post on GitHub are the owner's words: first person, no AI footer.

## Review bots

CodeRabbit reviews each push by itself until its rate limit runs out, and then posts only a
"Review limit reached" note. Codex and Devin run only when a comment asks for them
(`@codex review`, `/devin review`), so don't wait for a review nobody asked for. CI decides the
merge, not the bots.

- A bot's comment is a lead, not a verdict. Check its claim against the code, the docs or a primary
  source before acting on it, and write no claim you couldn't confirm into code or docs as fact.
- Fix what a real user or maintainer plausibly runs into. Add no guard or fallback for a case that
  nothing can produce.
- Decline the rest: reply in the thread with the reason, then resolve it.
- After a round of fixes, ask for one more `@codex review` at most.
- Moving code reopens a CodeQL alert that was dismissed at the old path. Ask the owner to dismiss the
  new one with the old reason.

## Merge

1. Wait for the required checks (`gh pr checks --repo scarletkc/Hatoba <n> --required --watch`).
   Rust (macOS) isn't one, because GitHub's macOS runners often keep it queued: don't wait for it,
   but fix it first if it has already failed. A pull request that changes only Markdown can merge
   right away: add `--admin` to the command below to skip the checks.
2. Once they pass, read the pull request's comments (`gh pr view <n> --comments`), where the owner
   posts reviews, and its open review conversations. A push can bring a new review while the checks
   run, so a look from before then doesn't count. A review must cover the pull request's latest
   changes. When none does, ask Codex or Devin for a large or risky change, and review a small one
   yourself.
3. Run `gh pr merge --repo scarletkc/Hatoba <n> --squash`. The ruleset requires those checks and
   every review conversation resolved, but no approval. If GitHub refuses because the branch is
   behind `main`, read what reached `main` since the branch left it
   (`git log --stat HEAD..origin/main`). Add `--admin` only when the
   required checks passed on the branch, no review finding is open, and those commits touch neither
   the files the pull request changes nor anything its changes rely on: the push to `main` then
   reruns every check. Otherwise, as when they change a function the branch calls or the
   dependencies, run `gh pr update-branch --repo scarletkc/Hatoba <n>`, wait for CI again, and
   retry.
4. Fast-forward the local `main` of the main checkout, the first one `git worktree list` shows:
   `git -C <path> pull --ff-only origin main` when it has `main` checked out, otherwise
   `git fetch origin main:main`. If git refuses, leave it and say so.
5. If you made a worktree yourself with `git worktree add`, remove it with `git worktree remove
   <path>`. On Windows it leaves the `node_modules` links behind, so delete the rest with
   `Remove-Item -LiteralPath <path> -Recurse -Force` and run `git worktree prune`. Then delete the
   local branch with `git branch -D <branch>`. Leave the worktree the app made for your session, the
   one you run in: archiving the session cleans it up.
