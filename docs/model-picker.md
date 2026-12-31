---
title: "Profiles and model picker"
description: "Reuse a backend and model or select a worker before dispatch."
---

The v0.4 development build on main uses installed worker CLIs. Each CLI manages its account, credentials, model access and billing. Browsing the picker sends no prompts. Read the [upgrade notes](/lifecycle) before using the new build with existing tasks.

## Save a profile

```sh
jobctl profile set fast --backend codex
jobctl profile set review --backend claude --model sonnet
jobctl profile list
jobctl dispatch 42 --repo . --profile fast
```

Omit `--model` to use the worker's configured default. The accepted override depends on the [worker](/workers). For example, Amp takes an agent mode and OpenCode takes `provider/model`. Use `profile set` again to replace a choice, or `jobctl profile remove fast` to forget it. Profiles are shared in the current `JOBCTL_HOME`. Answers, revisions and retries keep the run's saved settings.

## Choose interactively

Press **m** on an assigned task you lead, choose `/model` in the command palette, or run the command below in a terminal.

```sh
jobctl dispatch 42 --repo . --pick
```

1. Type to filter saved profiles, recent overrides and CLI defaults. Press **Tab** to sort by provider where known. A missing executable is disabled. Use `jobctl doctor` to check the daemon's PATH.
2. Select with the arrow keys and press **Enter** to edit. Type an override in the model field or leave it empty for the worker default. Press **Ctrl+P** in any launch form to reopen the picker.
3. Press **Enter** to review the repository, base commit, worker and model. Only **y** starts the launch. Esc backs out.

The picker uses local choices. It cannot tell whether a provider will accept a model ID or what a turn will cost. Keep API keys in your worker's own configuration. For scripts, choose either `--profile` or explicit `--backend` and `--model` flags.
