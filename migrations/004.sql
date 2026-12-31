BEGIN IMMEDIATE;
-- Rebuild the table to widen the backend CHECK while preserving existing sessions.
CREATE TABLE runs_new (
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
    updated_at INTEGER NOT NULL DEFAULT (unixepoch()),
    backend TEXT NOT NULL DEFAULT 'opencode'
        CHECK (backend IN ('opencode','agy','codex','claude','hermes','amp'))
) STRICT;
INSERT INTO runs_new
    SELECT task_id,repo,base,branch,worktree,model,session,prompt_id,input_event,phase,updated_at,backend
    FROM runs;
DROP TABLE runs;
ALTER TABLE runs_new RENAME TO runs;
PRAGMA user_version = 4;
COMMIT;
