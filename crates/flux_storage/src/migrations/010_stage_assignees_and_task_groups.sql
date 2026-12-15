ALTER TABLE task_stages ADD COLUMN assignees_json TEXT NOT NULL DEFAULT '[]';

CREATE TABLE IF NOT EXISTS task_groups (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name TEXT NOT NULL DEFAULT '',
    color_hex INTEGER NOT NULL DEFAULT 6513142,
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    updated_at INTEGER NOT NULL DEFAULT (unixepoch())
);

CREATE INDEX IF NOT EXISTS idx_task_groups_project ON task_groups(project_id, id);

ALTER TABLE gantt_tasks ADD COLUMN group_id INTEGER REFERENCES task_groups(id) ON DELETE SET NULL;

CREATE INDEX IF NOT EXISTS idx_gantt_tasks_group ON gantt_tasks(group_id);
