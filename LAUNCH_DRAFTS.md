# Launch Drafts: jobctl

Launch materials prepared for `jobctl` v0.5.1 (crates.io / GitHub).

---

## 1. GitHub Repository "About"

### Description (<160 characters)
Run coding agents in parallel Git worktrees and review their work from one terminal.

*(Character count: 86 characters)*

### Topics (Tags)
```text
rust, cli, tui, git, worktree, ratatui, developer-tools, ai-agents, coding-assistant, workflow-automation
```

### Homepage URL
```text
https://docs.jobctl.systems
```

---

## 2. Reddit r/rust "Show & Tell" Post

**Suggested Title:**
> [Show & Tell] jobctl – Run coding agents in parallel Git worktrees and review their diffs from one terminal

**Post Body:**

```markdown
Hi r/rust!

Over the past few months, I've been running multiple coding agent CLIs (Claude Code, OpenCode, Codex, etc.) simultaneously on various features and bug fixes. The biggest pain points were:
1. Managing chaotic terminal tabs and losing track of what each agent was doing or asking.
2. Agents conflicting with each other or making dirty, unreviewed modifications directly on my working branch.
3. Deciding how and when to cherry-pick or merge changes safely.

To solve this, I built **[jobctl](https://github.com/cjs675/jobctl)** (now published on [crates.io](https://crates.io/crates/jobctl)).

### What it does

`jobctl` is a local orchestration tool and terminal dashboard:
- **Worktree Isolation:** Every task is assigned an independent Git worktree. Agents never touch your main checkout.
- **Unified Terminal Dashboard:** Built with `ratatui` and `crossterm`. Features a split-pane inspector, real-time activity feeds, theme switching (Crimson, Ember, Slate, Nord), and an interactive diff review tool.
- **Model-Agnostic Supervision:** Works with Claude Code, OpenCode, Codex, GitHub Copilot, Pi, or custom scripts.
- **Verification Gates:** Run automatic pre-merge checks (`--auto-verify`) with configurable retry budgets for self-healing fixes.
- **Local Daemon + SQLite:** A background Unix domain socket daemon manages processes and records history into SQLite with FTS5.

### Quick Look (CLI)

```bash
# Install via Cargo
cargo install --locked jobctl

# Launch the fullscreen Ratatui dashboard
jobctl

# Or script it directly from shell:
jobctl run builder "Refactor database pool and add timeout" --auto-verify
jobctl follow 1       # Stream real-time activity & answer questions
jobctl review 1       # Interactive diff review & merge approval
jobctl conflicts --watch  # Spot overlapping edits across active worktrees
```

### Architecture & Design Trade-offs

1. **Local Daemon vs Embedded CLI:** We use a lightweight background Tokio daemon over a Unix domain socket (`~/.jobctl/jobctl.sock`). This ensures long-running agent tasks survive terminal closes or dashboard restarts, but adds socket lifecycle management.
2. **SQLite + FTS5 vs Flat JSON:** State, event timelines, and conversation search are persisted in SQLite with WAL mode. It scales easily to 10k+ tasks and 60k+ timeline entries without filesystem thrashing.
3. **Git Worktrees vs Virtual Containers:** Native Git worktrees are instantaneous, zero-overhead, and share the local object store. However, workers share the local machine environment, so verification plans run against local host toolchains unless wrapped in Docker.

### Feedback I'd love from the community

- **Review UX:** For those managing agent workflows, what diff review mechanics (cherry-picking vs squash vs rebase) do you find most natural inside a TUI?
- **Worktree Lifecycle:** How aggressive should automatic GC be for retired task branches and worktrees?
- **Daemon Resilience:** Any edge cases with Unix domain socket cleanup and process group termination across different Linux/macOS environments that you've run into?

Crate: https://crates.io/crates/jobctl  
Docs: https://docs.jobctl.systems  
Source: https://github.com/cjs675/jobctl

Looking forward to your feedback and thoughts!
```

---

## 3. This Week in Rust Submission

### Category: Updates from Rust Community / Project / Tooling Updates
```markdown
- [jobctl](https://github.com/cjs675/jobctl) - Run coding agents in parallel Git worktrees and review their work from one terminal.
```

### Category: Crate of the Week Nomination
```text
[jobctl](https://crates.io/crates/jobctl) — A local orchestration control plane and Ratatui dashboard for running coding agents in isolated Git worktrees with automated verification and interactive diff review.
```
