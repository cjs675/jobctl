# Model picker proposal

Status — design only. The current interface is `jobctl dispatch --backend … --model …`.

## First release

Press `m` on an assigned task in the Board. Keep `/` for the existing filter. Offer the same picker from an interactive `jobctl dispatch 42 --repo ../lighter --pick`. Scripts continue to use explicit flags.

```text
  #42   Investigate wallet cache invalidation
  Search models, providers and workers…

  Favorites                              Worker
    sonnet                  alias         Claude Code
    medium                  mode          Amp

  Configured defaults
    Use CLI default                       Codex
    Use CLI default                       OpenCode

  Unavailable
    Hermes                                Check hermes chat --help

  Tab group by worker / provider     f favorite
  Enter review     e enter ID        Esc cancel
```

1. Show favorites and recent choices first. Group the rest by worker or provider. Show the worker beside every choice, even when two workers expose the same model. Group unknown providers under “CLI configured”.
2. Ask the daemon which executables it can run. Offer the CLI default and manual entry for each usable worker. Add discovery where the CLI has a reliable listing command. Cache results, bound refresh time and keep the picker usable offline. Never probe availability by sending a prompt.
3. Label the entry by what the worker accepts. OpenCode takes a provider/model pair. Pi also accepts model patterns, and Oh My Pi accepts configured roles. Claude Code accepts aliases. Amp takes a mode, which can change tools and instructions too. Show which choices come from manual entry. Leave uncertain account availability and cost marked unknown.
4. Enter opens a review showing the task, repository, base commit, worker and selected override. Require an explicit dispatch action before creating a worktree or starting a billable turn. Esc leaves the task untouched.
5. Remember favorites and recent choices locally by worker, provider when known, and model or mode. Save a project default only on request. Keep answers and revisions on the original session. Changing a preference affects future dispatches only.

## Provider connections

For the first release, use credentials already managed by each CLI. Where setup is missing, show the relevant sign-in command. A worker that supports only one configured provider should only advertise that connection.

Once jobctl can execute provider requests, add **Connect provider**. Offer OpenAI, Anthropic, Gemini, OpenRouter and a custom compatible endpoint. Collect a display name, endpoint when needed and a masked API key. Store the secret in the OS credential store and keep only a reference in jobctl. Never include keys in command arguments, SQLite history, logs or exported settings. Allow replacing and removing connections.

Show how a model is accessed before dispatch. The same model through two accounts may have different billing. Never switch accounts, providers or modes automatically after an error.

## Acceptance checks

- A missing executable or slow model list leaves other workers selectable.
- A favorite can be distinguished from an identically named model on another account.
- Selecting, previewing and cancelling cause no inference and leave Git and task state unchanged.
- Dispatch uses the reviewed repository and commit. A changed HEAD requires a fresh review.
- An existing session resumes on its saved worker after defaults change.
