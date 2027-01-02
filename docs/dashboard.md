---
title: "Terminal dashboard"
description: "Launch tasks, track runs and respond to workers from the keyboard."
---

Run `jobctl` or `jobctl ui` to start the daemon and open the dashboard. Press **q** to return to your shell. Workers keep running. Press **Ctrl+C** twice within two seconds to stop the shared daemon and exit. Another key cancels the confirmation. If a worker turn is queued or running, the dashboard stays open. Use `jobctl --as worker-b ui` to see another participant’s inbox. The [Ratatui](https://ratatui.rs/) dashboard displays Markdown reports alongside the task list. Narrow terminals stack the panes.

![The jobctl dashboard showing a worker report, event history and the animated Runs view](./images/dashboard.gif)

With **jobctl 0.3 or later**, the dashboard and live monitor subscribe to changes over the local daemon socket. Assignments, worker progress, replies and acknowledgements trigger a refresh. The daemon groups changes over 50 ms so a burst can share one redraw. Idle views no longer query the database on a timer. Press **r** to refresh manually. Closing the daemon closes its dashboards.

## Find commands and switch projects

In v0.4, an update in a different project can refresh sidebar counts without fetching your board rows again. The selected task loads only new history entries. Reading an older event keeps your place. The dashboard reuses the visible report until you scroll, resize, switch themes or change events.

The workspace controls below require **jobctl 0.3 or later**. Check `jobctl --version`. If your version is older, let active workers finish and run `jobctl daemon stop` before [upgrading jobctl](/install).

**Command palette.** Press **Ctrl+P** or `:` from the dashboard or live monitor. Type a name or description, move with ↑ / ↓ or Tab / Shift+Tab, and press Enter. Esc cancels. A leading slash is optional inside the palette. On the dashboard, `/` still filters the current tab.

Try `/project`, `/focus`, `/theme` or `/live`. Press `?` for keyboard help. Commands reflect the current selection. For example, `/dispatch` appears when you lead an assigned task on Board. Both `/new` and `/dispatch` open a form and require review before starting work.

**Projects.** Press `p` and use `j` / `k` or the arrow keys to select a project or worker. Press Enter to apply the selection to Board, Inbox and Runs. Pick **All projects** to reset it. New tasks inherit the selected labels, which you can edit. Check the repository before dispatching. Selecting a project does not change the working directory.

In v0.5.0, the board shows [waiting tasks](/cli#task-dependencies) with their prerequisite IDs. The diff preview lists dependent tasks that integration could launch. Integrating can start paid turns. Check `jobctl waiting` for tasks still on hold.

The sidebar shows open task counts by project. Worker symbols show blocked `?`, submitted `◆`, running `●`, assigned `○` or approved `✓` work in that priority order. Totals below the tree cover all projects. The live monitor also covers all projects.

**Layout.** On `main`, the dashboard opens with two panes by default. Press **p** for the project list. Press **Ctrl+S** or choose `/sidebar` to pin or hide the sidebar. When pinned, it appears at 122 columns by 18 rows or larger when tasks exist. In v0.5.0 the sidebar is pinned by default.

Press `z` to fill the dashboard with the selected task, inbox message or run. Use `j` / `k` to change rows and `h` / `l` to browse task history. Press `z` or Esc to return. jobctl saves the sidebar and focus preferences in `$JOBCTL_HOME/layout.json`. The selected project and worker only apply to the current session.

## Update jobctl

In v0.4, press **U** or choose `/update` from the command palette to compare your version with the latest stable release on GitHub. Press **r** to retry or **Esc** to close the panel and cancel a pending check.

For [Homebrew installations](/install#check-for-updates), press **i** to install an available update or **a** to change automatic updates. Confirm with **y**. Installation closes the dashboard and requires an idle daemon. Reopen jobctl after the upgrade.

Automatic updates run only when enabled and you shut down the idle daemon with **Ctrl+C** twice. Press **q** to leave workers running and skip the check.

## Manage a worker from the dashboard

These controls are new in v0.4.

- Press **m** or choose `/model` on an assignment you lead to open the [model picker](/model-picker). Inside a launch form, use **Ctrl+P**.
- In **Runs**, press **Enter** or choose `/inspect` for a [turn snapshot](/lifecycle). Press **r** to refresh it, **x** to request cancellation or **R** to retry a failed or cancelled attempt. Confirm with **y**. Esc backs out.
- Press **D** or choose `/diff` on a dispatched task for a [Git preview](/review#review-from-jobctl). Press **j** or **k** to scroll and Esc to close.

On `main`, the Board shows the first ten characters of the commit that passed automatic checks. Press **D** to compare the full checked commit with the current one. If they differ, the preview marks the check as stale and disables integration. See [review from jobctl](/review#review-from-jobctl) for the CLI steps.

## Read the dashboard

The ribbon uses your theme's colors. It moves faster when the filtered Board includes running tasks or Runs includes queued, preparing or watching workers. The spinner identifies those rows. The ribbon picks up the theme's error, warning or success color for failures, blocked tasks or questions, and submissions, in that order of priority. Board counts running tasks in the loaded list, and the Inbox badge shows unread events. On an expanded Runs screen, the header shows active and waiting turns against the [daemon limits](/cli#worker-limits), even when you filter the list.

On Board, use **←** and **→** to move through the selected task's history. The diamond at the bottom of the preview marks the event you're reading. Circles represent other events. An ellipsis indicates more history in that direction.

Press **v** to pause motion. The dashboard keeps receiving updates while motion is paused. Motion also pauses while you filter, choose a theme, edit or review a request, or read a confirmation. Terminals that report focus changes suspend animation when you switch away.

To start with motion paused, run `JOBCTL_NO_MOTION=1 jobctl ui`. The animation uses Unicode terminal characters and runs locally without extra daemon requests.

## Fullscreen live monitor

Press **f** from Board, Inbox or Runs, or run `jobctl live` directly. The monitor shows all projects in the current `JOBCTL_HOME`, independent of your dashboard filter. Opening it leaves messages unread and never starts a model turn.

![Live activity across terminal themes with assignments, a worker call and submitted reports](./images/live.gif)

Each line connects the hub to one open task. The label shows the lead, worker and project. During automatic dispatch you can also see the backend and run phase. Moving strands indicate running work. Blocked tasks pulse in the warning color and failures use the error color. A pulse shows the newest delivery for each visible task since the last refresh. Approval removes the task from the map and stays in the feed.

The map covers the 100 newest open tasks. Counts reflect those tasks. The feed lists the latest 50 events across projects in reverse order, with UTC timestamps. A `call` marks a worker turn entering the watching phase. It can appear between dispatch and submission even when the turn finishes within one refresh. Individual tools and provider requests inside a worker are outside this view.

| Key | Action |
| --- | --- |
| ↑ / ↓ or `k` / `j` | Scroll tasks |
| PgUp / PgDn or `h` / `l` | Page through the event feed |
| Home or `gg` / End or `G` | Jump to the newest or oldest loaded entries in both lists |
| `v` / `r` | Toggle motion or refresh now |
| `f` or Esc | Return to the previous dashboard view |
| `q` | Quit the client |
| Ctrl+C twice | Stop the idle daemon and exit |

Use `jobctl live --json` for one snapshot with `tasks` and `events`. Task titles and participant labels are visible. Message bodies, reports, session IDs and prompts stay out of the snapshot. Ordinary events have an `event_id` for `jobctl read`. Worker acknowledgements have a `call_id` instead. The daemon keeps the last 50 calls until it exits, separate from inboxes and searchable history.

After an upgrade, [restart the daemon](/troubleshooting#daemon-unavailable) to use the new version.

## Keyboard shortcuts

Vim keys work alongside the arrow keys. Type `gg` as two consecutive presses of **g**. In text fields and the task filter, letters stay literal. In the launch and response confirmation screens, use `j` and `k` to scroll.

| Key | Action |
| --- | --- |
| Ctrl+P or `:`, `?` | Open the command palette or shortcut help |
| `p`, Ctrl+S | Choose a project or worker, toggle the sidebar |
| `z` | Toggle focus mode |
| `1` / `2` / `3`, Tab | Switch between Board, Inbox and Runs |
| `gt` / `gT` | Next or previous tab |
| `n` on Board | Create a task and launch it in a new worktree |
| `d` on Board | Dispatch the selected assignment as its lead |
| Enter on Board or Inbox | Answer a question or review a submission as the task lead |
| ↑ / ↓ or `k` / `j` | Select a row |
| `gg` / `G` | Select the first or last visible result in the filtered list |
| ← / → or `h` / `l` | Browse the selected task’s event history on Board |
| `/`, Enter, Esc | Filter loaded rows, apply or clear |
| Ctrl+U / Ctrl+D, Ctrl+B / Ctrl+F | Scroll the preview up or down by half a page or a full page |
| PgUp / PgDn, Home | Scroll the preview or return to its start |
| `t` | Open the theme picker |
| `f` | Open the fullscreen live monitor |
| `v` | Pause or resume motion across tabs for this session |
| `a` | Acknowledge the selected inbox event. Previewing it leaves it unread. |
| `r`, `q` | Refresh or quit |

One-shot commands like `jobctl board` print compact summaries in a terminal. Pipe stdout or add `--json` for structured output. Without a subcommand, redirected output defaults to the board. Runtime errors go to stderr and return a nonzero exit code.

## Launch from the Board

Press **n**, type a title and press **Enter** to review. By default, jobctl uses the current Git repository, the repository directory name as the project, OpenCode with its configured model and the worker label `opencode-worker`.

- Use Tab, Shift+Tab or ↑ / ↓ to move between fields. On Backend, use ← / → or `h` / `l` to cycle through the nine worker CLIs. The default worker label follows the backend. Enter a custom label to route its inbox separately.
- Set a repository path to target another checkout. Optionally enter a model or attach a Markdown spec. Relative paths start in the directory where you opened the dashboard. Ctrl+U clears the focused field.
- Press **d** on an existing assigned task to choose its repository, backend and model. Its original assignment and spec stay intact.
- Review the repository root and base commit. **y** queues the turn. Once a slot opens, jobctl creates the worktree and starts the worker, which can consume model credits. Esc returns to editing, then Esc cancels. If HEAD changes during review, review the new commit before launching.
- The Board selects the queued task. Press **3** for the worktree path and branch. The daemon records a new assignment and its queue entry together. A worker failure after queueing leaves the task blocked for review.

## Answer and review from the dashboard

Select the latest question or submission on **Board** or **Inbox** and press **Enter**. Read the worker’s report and verify any changes in its worktree before approving.

- **Answer** sends a decision to the worker. For a failed run, an answer hands the task back to the worker label for manual follow-up.
- **Request changes** opens by default on submissions. Press **Tab** to switch to **Approve**. Each action keeps a separate draft while the dialog is open.
- Type or paste a message. **Ctrl+N** inserts a line break and **Ctrl+U** clears the draft. Press **Enter** to check the message, then **y** to send. **Esc** returns to editing or cancels from the editor.
- A successful response marks just that event read. If another participant advances the task, the daemon rejects the outdated response and leaves the draft open. Check the latest event before responding again.

Answers and revision requests on active worker sessions can consume model credits. Approval records the decision without starting a turn, merging changes or removing the worktree.

## Themes

Press **t** to preview colors on the live dashboard. Use ↑ / ↓ or Tab to browse, or type part of a theme name. A check mark shows the saved choice. Enter saves the preview and Esc cancels it.

The default on `main` is Crimson, with a black background and red accents. Atelier is also available on `main`. In v0.5.0 the default is Mint. Choose **Terminal** to follow the ANSI palette in Rex or another terminal. Other presets are Tokyo Night, Catppuccin Mocha, Dracula, Nord, Gruvbox Dark, Solarized Light and GitHub Light.

You can also list or set themes without starting the daemon.

```sh
jobctl theme
jobctl theme tokyo-night
jobctl theme "GitHub Light"
jobctl theme terminal
```

The preference lives in `$JOBCTL_HOME/theme` (default `~/.jobctl/theme`). It applies to new dashboard sessions and terminal command accents. The picker updates the current session immediately. JSON output stays unchanged.
