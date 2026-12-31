BEGIN IMMEDIATE;
CREATE TABLE runs_next (
    task_id INTEGER PRIMARY KEY REFERENCES tasks(id),
    repo TEXT NOT NULL,
    base TEXT NOT NULL,
    branch TEXT NOT NULL,
    worktree TEXT NOT NULL UNIQUE,
    model TEXT NOT NULL,
    session TEXT NOT NULL DEFAULT '',
    prompt_id TEXT NOT NULL UNIQUE,
    input_event INTEGER NOT NULL REFERENCES events(id),
    phase TEXT NOT NULL CHECK(phase IN ('queued','preparing','watching','submitted','blocked','failed','cancelled')),
    updated_at INTEGER NOT NULL DEFAULT (unixepoch()),
    backend TEXT NOT NULL DEFAULT 'opencode' CHECK (backend IN ('opencode','agy','codex','claude','hermes','amp','pi','omp'))
) STRICT;
INSERT INTO runs_next SELECT task_id,repo,base,branch,worktree,model,session,prompt_id,input_event,phase,updated_at,backend FROM runs;
DROP TABLE runs;
ALTER TABLE runs_next RENAME TO runs;

-- The existing run is a snapshot. Never fabricate timing or cost for older turns.
CREATE TABLE attempts (
    id INTEGER PRIMARY KEY,
    task_id INTEGER NOT NULL REFERENCES tasks(id),
    prompt_id TEXT UNIQUE NOT NULL,
    input_event INTEGER NOT NULL REFERENCES events(id),
    backend TEXT NOT NULL, model TEXT NOT NULL,
    queued_ms INTEGER, started_ms INTEGER, finished_ms INTEGER,
    activity_ms INTEGER, outcome TEXT, cancel_requested INTEGER DEFAULT 0,
    input_tokens INTEGER, cached_tokens INTEGER, output_tokens INTEGER, cost_usd REAL
) STRICT;
CREATE INDEX task_attempts ON attempts(task_id,id);
INSERT INTO attempts(task_id,prompt_id,input_event,backend,model,outcome)
SELECT task_id,prompt_id,input_event,backend,model,
    CASE WHEN phase NOT IN ('queued','preparing','watching') THEN phase END FROM runs;
CREATE TABLE turn_log (
    id INTEGER PRIMARY KEY, task_id INTEGER NOT NULL REFERENCES tasks(id),
    attempt INTEGER NOT NULL REFERENCES attempts(id), phase TEXT NOT NULL,
    at_ms INTEGER NOT NULL DEFAULT (CAST(unixepoch('subsec')*1000 AS INTEGER))
) STRICT;
CREATE INDEX logs_by_task ON turn_log(task_id,id);
CREATE TABLE requests (
    actor TEXT NOT NULL, key TEXT NOT NULL, command TEXT NOT NULL, reply TEXT NOT NULL,
    PRIMARY KEY(actor,key)
) STRICT;
CREATE TRIGGER new_run AFTER INSERT ON runs BEGIN
    INSERT INTO attempts(task_id,prompt_id,input_event,backend,model,queued_ms)
    VALUES(new.task_id,new.prompt_id,new.input_event,new.backend,new.model,CAST(unixepoch('subsec')*1000 AS INTEGER));
    INSERT INTO turn_log(task_id,attempt,phase) VALUES(new.task_id,last_insert_rowid(),new.phase);
END;
CREATE TRIGGER track_phase AFTER UPDATE OF phase ON runs
WHEN new.phase!=old.phase OR new.prompt_id!=old.prompt_id BEGIN
    INSERT INTO attempts(task_id,prompt_id,input_event,backend,model,queued_ms)
    SELECT new.task_id,new.prompt_id,new.input_event,new.backend,new.model,CAST(unixepoch('subsec')*1000 AS INTEGER)
    WHERE new.prompt_id!=old.prompt_id;
    INSERT INTO turn_log(task_id,attempt,phase) SELECT new.task_id,id,new.phase FROM attempts WHERE prompt_id=new.prompt_id;
    UPDATE attempts SET
      started_ms=CASE WHEN new.phase='preparing' THEN CAST(unixepoch('subsec')*1000 AS INTEGER) ELSE started_ms END,
      activity_ms=CAST(unixepoch('subsec')*1000 AS INTEGER),
      finished_ms=CASE WHEN new.phase NOT IN ('queued','preparing','watching') THEN CAST(unixepoch('subsec')*1000 AS INTEGER) END,
      outcome=CASE WHEN new.phase NOT IN ('queued','preparing','watching') THEN new.phase END
    WHERE prompt_id=new.prompt_id;
END;
PRAGMA user_version=6;
COMMIT;
