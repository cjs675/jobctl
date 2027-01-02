---
title: "Review and integrate"
description: "Read the full report, inspect a worktree and decide what to bring back."
---

## Read the latest event

```sh
jobctl inbox
jobctl history 1
jobctl read 5
```

Use the task ID for `history` and the event ID for `read`. Read the full message before acting. A final worker reply that starts with `BLOCKED:` asks for a decision.

## Inspect the worktree

For a dispatched task, find the worktree and base commit with `jobctl runs 1`. In that worktree, replace the example base with the recorded commit.

```sh
git status --short
git log --oneline BASE_COMMIT..HEAD
git diff BASE_COMMIT
```

Check untracked files separately. Run the project's tests and compare the result to the original assignment. Manual tasks may have only a report to review.

## Make one decision

| Task state | Lead command | Result |
| --- | --- | --- |
| Blocked with a question | `jobctl answer 1 "Trace the spot balance cache"` | Resume work with the decision |
| Submitted, needs edits | `jobctl revise 1 "Cover empty responses too"` | Send feedback for another turn |
| Submitted, verified | `jobctl approve 1 "Tests passed locally"` | Record acceptance |

Answers and revisions can start a paid turn in the same session and worktree. After a failed run, an answer hands control to the worker label for manual follow-up.

Approval leaves the branch and worktree in place. Integrate reviewed commits using your usual Git process. Check for uncommitted work before removing a worktree.

## Review from jobctl

v0.4 adds an optional Git workflow. Run these steps individually, substituting your task, branch and full reviewed commit ID.

```sh
jobctl diff 42
jobctl verify 42 -- cargo test
jobctl approve 42 "Reviewed changes and tests"
jobctl integrate 42 --into main --commit FULL_REVIEWED_SHA
```

The preview compares tracked files to the dispatch base, lists untracked paths and marks patches over 256 KiB as truncated. Review untracked content and larger patches directly in Git. `verify` runs your explicit command in the worker checkout with your permissions. Only run trusted code. Check output goes to stderr. Failure returns a nonzero status. Approval is a separate decision.

Commit any intended edits in the worker checkout and review again before integration. Only the lead can fast-forward a clean, currently checked-out target branch to the specified worktree commit. For multiple branches, use the combined preview below. jobctl never pushes these changes.

In the dashboard, **D** opens a snapshot. Scroll with **j/k**, PgUp or PgDn. For an approved, clean, untruncated preview, **i** then **y** requests integration. A changed worker commit or target requires a new review.

On `main`, the diff shows the commit that passed automatic verification. If the worker branch has moved, the result is stale and the dashboard disables integration. Review the new commit and rerun checks with `jobctl verify 42 --configured`. Manual checks leave the original automatic result in history. To proceed, add `--allow-stale-check` to `integrate` or to both the preview and confirmation of `integrate-many`.

## Check for overlapping edits

**New in v0.5.0.** Run `jobctl conflicts` in the repository you dispatched from, or pass `--repo DIR`. Use `jobctl conflicts --watch` to repeat the scan every two seconds and print only changed reports. Press **Ctrl+C** to stop.

The scan compares each unapproved worker checkout with its dispatch commit, including committed, staged, unstaged and non-ignored untracked files. It leaves the index and working copies untouched. Check `skipped` in the JSON report for unavailable worktrees.

| Risk | Meaning |
| --- | --- |
| `overlap` | Two tasks edited the same base lines or inserted at the same position. The report shows the first match per pair. |
| `separate_lines` | The same file changed in distinct ranges. |
| `untracked` | At least one worker has an untracked file at this path. |
| `different_bases` | Workers started from different commits, so line numbers may differ. |
| `shared` | Line comparison was inconclusive, for example with binary files or truncated diffs. |

Treat this as an early warning. A clean report cannot guarantee a clean merge. Review the affected diffs before integrating.

## Combine parallel branches

Use `integrate-many` for two or more approved tasks in the same repository. Commit each worker's changes, review each full commit and keep the target and worker checkouts clean. Run the preview as the lead. The order of the task IDs determines merge order.

```sh
jobctl integrate-many 42 43 --into main -- cargo test
```

jobctl merges the commits in a disposable, detached Git worktree and runs the supplied check there. A conflict reports the task and paths. Resolve it separately, review the new commits and preview again. Failed checks, conflicts and stale confirmations leave the target untouched. Verification executes code with your permissions, so only run trusted checks and code. The temporary checkout shares Git data with your repository.

Inspect the source SHAs, combined patch and check results before proceeding. For a truncated patch, use the JSON output's `target_head` and `tree` with `git diff TARGET_HEAD TREE`. Copy the full `preview_id` into the same command before the `--` separator.

```sh
jobctl integrate-many 42 43 --into main --confirm PREVIEW_ID -- cargo test
```

Confirmation rebuilds the candidate and checks the repository, target branch and HEAD, ordered tasks and commits, combined Git tree and check arguments against the preview. It repeats the checks and revalidates the sources before fast-forwarding the checked-out target to the local merge commits. Do not edit or switch checkouts during integration. The worker branches and worktrees remain available. The generated merge commits use `jobctl <jobctl@localhost>` and are unsigned. The temporary worktree skips Git hooks. Use your usual Git workflow if you require signed merges or commit hooks.

Use `--configured` in place of `-- cargo test` on both commands to run [project checks](/cli#project-worker-roles). Omitting both performs no verification commands. The CLI still requires a matching preview ID to update the target.

## Retire a worktree

In v0.4, `jobctl gc` previews your approved tasks and estimates the disk space occupied by eligible checkouts. `jobctl gc --repo .` also lists registered Git worktrees on `exp/jobctl-*` branches that this home does not recognize. They may belong to another home. Inspect them manually. Missing paths and unrecognized checkouts are never removed.

```sh
jobctl gc --repo . --older-than 7
jobctl gc 42 --confirm --older-than 7
```

Use the task ID from your preview. Estimates use `du -sk` when available and exclude shared Git objects. Actual space freed may differ on filesystems with shared blocks. If any estimate is unavailable the total is null. The existing `cleanup` commands enforce the same removal checks.

```sh
jobctl cleanup --dry-run --older-than 7
jobctl cleanup 42 --confirm --older-than 7
```

The preview checks your approved tasks. The optional minimum age counts days since approval. Removal requires an explicit task ID and confirmation. jobctl checks that the recorded branch is still in its linked checkout, its commit is in the original repository's current HEAD and no dirty, untracked or ignored files remain. Git may also refuse a locked worktree. The branch, task and run history remain. Nothing is deleted on a schedule.

## Keep the record

Use `jobctl ack 5` to clear a received event from your inbox. The dashboard acknowledges the event when you send a response there. Search later with `jobctl recall demo "balance cache"` and check the cited events for newer decisions.
