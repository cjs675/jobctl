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

## Keep the record

Use `jobctl ack 5` to clear a received event from your inbox. The dashboard acknowledges the event when you send a response there. Search later with `jobctl recall demo "balance cache"` and check the cited events for newer decisions.
