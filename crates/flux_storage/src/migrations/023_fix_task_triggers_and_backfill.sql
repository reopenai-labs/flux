-- Backfill legacy dirty rows before tightening priority triggers to P0/P1/P2 only.

DROP TRIGGER IF EXISTS trg_gantt_tasks_validate_insert;
DROP TRIGGER IF EXISTS trg_gantt_tasks_validate_update;

UPDATE gantt_tasks
SET title = '未命名任务'
WHERE length(trim(title)) = 0;

UPDATE gantt_tasks
SET priority = 'P2'
WHERE priority NOT IN ('P0', 'P1', 'P2');

UPDATE gantt_tasks
SET status = 'pending'
WHERE status NOT IN ('pending', 'in_progress', 'testing', 'uat', 'done');

UPDATE gantt_tasks
SET end_date = start_date
WHERE start_date IS NOT NULL
  AND end_date IS NOT NULL
  AND end_date < start_date;

UPDATE gantt_tasks
SET start_date = NULL, end_date = NULL
WHERE (start_date IS NULL) <> (end_date IS NULL);

CREATE TRIGGER trg_gantt_tasks_validate_insert
BEFORE INSERT ON gantt_tasks
BEGIN
    SELECT RAISE(ABORT, 'gantt_tasks title cannot be empty')
    WHERE length(trim(NEW.title)) = 0;

    SELECT RAISE(ABORT, 'gantt_tasks end_date precedes start_date')
    WHERE NEW.start_date IS NOT NULL
      AND NEW.end_date IS NOT NULL
      AND NEW.end_date < NEW.start_date;

    SELECT RAISE(ABORT, 'gantt_tasks invalid priority')
    WHERE NEW.priority NOT IN ('P0', 'P1', 'P2');

    SELECT RAISE(ABORT, 'gantt_tasks invalid status')
    WHERE NEW.status NOT IN ('pending', 'in_progress', 'testing', 'uat', 'done');

    SELECT RAISE(ABORT, 'gantt_tasks group_id does not belong to project')
    WHERE NEW.group_id IS NOT NULL
      AND NOT EXISTS (
          SELECT 1 FROM task_groups g
          WHERE g.id = NEW.group_id AND g.project_id = NEW.project_id
      );

    SELECT RAISE(ABORT, 'gantt_tasks release_id does not belong to project')
    WHERE NEW.release_id IS NOT NULL
      AND NOT EXISTS (
          SELECT 1 FROM project_releases r
          WHERE r.id = NEW.release_id AND r.project_id = NEW.project_id
      );
END;

CREATE TRIGGER trg_gantt_tasks_validate_update
BEFORE UPDATE OF project_id, title, start_date, end_date, priority, status, group_id, release_id ON gantt_tasks
BEGIN
    SELECT RAISE(ABORT, 'gantt_tasks title cannot be empty')
    WHERE length(trim(NEW.title)) = 0;

    SELECT RAISE(ABORT, 'gantt_tasks end_date precedes start_date')
    WHERE NEW.start_date IS NOT NULL
      AND NEW.end_date IS NOT NULL
      AND NEW.end_date < NEW.start_date;

    SELECT RAISE(ABORT, 'gantt_tasks invalid priority')
    WHERE NEW.priority NOT IN ('P0', 'P1', 'P2');

    SELECT RAISE(ABORT, 'gantt_tasks invalid status')
    WHERE NEW.status NOT IN ('pending', 'in_progress', 'testing', 'uat', 'done');

    SELECT RAISE(ABORT, 'gantt_tasks group_id does not belong to project')
    WHERE NEW.group_id IS NOT NULL
      AND NOT EXISTS (
          SELECT 1 FROM task_groups g
          WHERE g.id = NEW.group_id AND g.project_id = NEW.project_id
      );

    SELECT RAISE(ABORT, 'gantt_tasks release_id does not belong to project')
    WHERE NEW.release_id IS NOT NULL
      AND NOT EXISTS (
          SELECT 1 FROM project_releases r
          WHERE r.id = NEW.release_id AND r.project_id = NEW.project_id
      );
END;
