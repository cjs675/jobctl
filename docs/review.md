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

The v0.4 development build on main adds an optional Git workflow. Run these steps individually, substituting your task, branch and full reviewed commit ID.

```sh
jobctl diff 42
jobctl verify 42 -- cargo test
jobctl approve 42 "Reviewed changes and tests"
jobctl integrate 42 --into main --commit FULL_REVIEWED_SHA
```

The preview compares tracked files to the dispatch base, lists untracked paths and marks patches over 256 KiB as truncated. Review untracked content and larger patches directly in Git. `verify` runs your explicit command in the worker checkout with your permissions. Only run trusted code. Check output goes to stderr. Failure returns a nonzero status. Approval is a separate decision.

Commit any intended edits in the worker checkout and review again before integration. Only the lead can fast-forward a clean, currently checked-out target branch to the specified worktree commit. If branches diverged, integrate manually. jobctl never pushes these changes.

In the dashboard, **D** opens a snapshot. Scroll with **j/k**, PgUp or PgDn. For an approved, clean, untruncated preview, **i** then **y** requests integration. A changed worker commit or target requires a new review.

## Retire a worktree

```sh
jobctl cleanup --dry-run --older-than 7
jobctl cleanup 42 --confirm --older-than 7
```

The preview checks your approved tasks. The optional minimum age counts days since approval. Removal requires an explicit task ID and confirmation. jobctl checks that the recorded branch is still in its linked checkout, its commit is in the original repository's current HEAD and no dirty, untracked or ignored files remain. Git may also refuse a locked worktree. The branch, task and run history remain. Nothing is deleted on a schedule.

## Keep the record

Use `jobctl ack 5` to clear a received event from your inbox. The dashboard acknowledges the event when you send a response there. Search later with `jobctl recall demo "balance cache"` and check the cited events for newer decisions.
