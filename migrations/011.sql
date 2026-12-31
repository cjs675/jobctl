BEGIN IMMEDIATE;
CREATE TABLE verification_plans (
    task_id INTEGER PRIMARY KEY REFERENCES tasks(id),
    commands TEXT NOT NULL,
    max_retries INTEGER NOT NULL CHECK(max_retries BETWEEN 0 AND 5),
    repairs INTEGER NOT NULL DEFAULT 0 CHECK(repairs BETWEEN 0 AND max_retries)
) STRICT;
ALTER TABLE attempts ADD COLUMN check_status TEXT;
ALTER TABLE attempts ADD COLUMN check_commit TEXT;
-- Board reads stay bounded without scanning attempt history for each task.
ALTER TABLE tasks ADD COLUMN check_status TEXT;
CREATE TRIGGER show_check AFTER UPDATE OF check_status ON attempts BEGIN
    UPDATE tasks SET check_status=new.check_status WHERE id=new.task_id;
END;
CREATE TRIGGER clear_check AFTER INSERT ON attempts BEGIN
    UPDATE tasks SET check_status=NULL WHERE id=new.task_id AND check_status IS NOT NULL;
END;
PRAGMA user_version=11;
COMMIT;
