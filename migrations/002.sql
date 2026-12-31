BEGIN IMMEDIATE;
CREATE TABLE runs (
    task_id INTEGER PRIMARY KEY REFERENCES tasks(id),
    repo TEXT NOT NULL,
    base TEXT NOT NULL,
    branch TEXT NOT NULL,
    worktree TEXT NOT NULL UNIQUE,
    model TEXT NOT NULL,
    session TEXT NOT NULL DEFAULT '',
    prompt_id TEXT NOT NULL UNIQUE,
    input_event INTEGER NOT NULL REFERENCES events(id),
    phase TEXT NOT NULL CHECK(phase IN ('queued','preparing','watching','submitted','blocked','failed')),
    updated_at INTEGER NOT NULL DEFAULT (unixepoch())
) STRICT;
PRAGMA user_version = 2;
COMMIT;
