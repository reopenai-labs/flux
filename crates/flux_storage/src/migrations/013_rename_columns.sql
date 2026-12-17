-- Align legacy column names with their domain meaning.
ALTER TABLE gantt_tasks RENAME COLUMN dependencies_json TO remarks_json;
ALTER TABLE workday_overrides RENAME COLUMN scope_id TO project_id;
