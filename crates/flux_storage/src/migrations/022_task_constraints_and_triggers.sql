-- Enforce non-empty title, schedule ordering, valid enums, and same-project
-- group_id / release_id integrity on gantt_tasks via BEFORE INSERT / UPDATE triggers.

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
    WHERE NEW.priority NOT IN ('P0', 'P1', 'P2', 'P3');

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
    WHERE NEW.priority NOT IN ('P0', 'P1', 'P2', 'P3');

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
