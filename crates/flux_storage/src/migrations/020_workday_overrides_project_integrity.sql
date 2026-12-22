-- Remove any cross-project task-level workday overrides that slipped through migration 012.
DELETE FROM workday_overrides
WHERE scope = 'task'
  AND NOT EXISTS (
      SELECT 1
      FROM gantt_tasks t
      WHERE t.id = workday_overrides.task_id
        AND t.project_id = workday_overrides.project_id
  );

-- Enforce that task-level workday overrides always reference a task belonging to the same project.
CREATE TRIGGER trg_workday_overrides_task_project_insert
BEFORE INSERT ON workday_overrides
WHEN NEW.scope = 'task'
BEGIN
    SELECT RAISE(ABORT, 'workday_override task does not belong to project')
    WHERE NOT EXISTS (
        SELECT 1
        FROM gantt_tasks t
        WHERE t.id = NEW.task_id
          AND t.project_id = NEW.project_id
    );
END;

CREATE TRIGGER trg_workday_overrides_task_project_update
BEFORE UPDATE OF scope, project_id, task_id ON workday_overrides
WHEN NEW.scope = 'task'
BEGIN
    SELECT RAISE(ABORT, 'workday_override task does not belong to project')
    WHERE NOT EXISTS (
        SELECT 1
        FROM gantt_tasks t
        WHERE t.id = NEW.task_id
          AND t.project_id = NEW.project_id
    );
END;
