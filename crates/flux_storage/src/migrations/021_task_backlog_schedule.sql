-- Allow unscheduled Backlog tasks by making gantt_tasks.start_date and
-- gantt_tasks.end_date nullable, enforced by CHECK((start_date IS NULL) = (end_date IS NULL)).
-- Snapshot dependent child tables before dropping gantt_tasks so ON DELETE CASCADE
-- does not discard existing pipeline stages, milestones, stage events, or overrides.

CREATE TABLE _bak_task_stages AS SELECT * FROM task_stages;
CREATE TABLE _bak_task_milestones AS SELECT * FROM task_milestones;
CREATE TABLE _bak_task_workday_overrides AS
SELECT * FROM workday_overrides WHERE task_id IS NOT NULL;

CREATE TABLE gantt_tasks_new (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    start_date TEXT,
    end_date TEXT,
    sort_order INTEGER NOT NULL,
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    updated_at INTEGER NOT NULL DEFAULT (unixepoch()),
    priority TEXT NOT NULL DEFAULT 'P1',
    assignees_json TEXT NOT NULL DEFAULT '[]',
    expected_launch_date TEXT,
    status TEXT NOT NULL DEFAULT 'pending',
    remarks_json TEXT NOT NULL DEFAULT '[]',
    group_id INTEGER REFERENCES task_groups(id) ON DELETE SET NULL,
    links_json TEXT NOT NULL DEFAULT '[]',
    description TEXT NOT NULL DEFAULT '',
    release_id INTEGER REFERENCES project_releases(id) ON DELETE SET NULL,
    completed_at TEXT CHECK (
        completed_at IS NULL
        OR (length(completed_at) = 10 AND date(completed_at) IS NOT NULL)
    ),
    CHECK ((start_date IS NULL) = (end_date IS NULL))
) STRICT;

INSERT INTO gantt_tasks_new (
    id, project_id, title, start_date, end_date, sort_order,
    created_at, updated_at, priority, assignees_json, expected_launch_date,
    status, remarks_json, group_id, links_json, description,
    release_id, completed_at
)
SELECT
    id, project_id, title, start_date, end_date, sort_order,
    created_at, updated_at, priority, assignees_json, expected_launch_date,
    status, remarks_json, group_id, links_json, description,
    release_id, completed_at
FROM gantt_tasks;

DROP TRIGGER IF EXISTS trg_workday_overrides_task_project_insert;
DROP TRIGGER IF EXISTS trg_workday_overrides_task_project_update;

DROP TABLE gantt_tasks;
ALTER TABLE gantt_tasks_new RENAME TO gantt_tasks;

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

CREATE INDEX idx_gantt_tasks_project_order
    ON gantt_tasks(project_id, sort_order, id);
CREATE INDEX idx_gantt_tasks_group
    ON gantt_tasks(group_id);
CREATE INDEX idx_gantt_tasks_project_release
    ON gantt_tasks(project_id, release_id);
CREATE INDEX idx_gantt_tasks_release_id
    ON gantt_tasks(release_id)
    WHERE release_id IS NOT NULL;

INSERT INTO task_stages SELECT * FROM _bak_task_stages;
INSERT INTO task_milestones SELECT * FROM _bak_task_milestones;
INSERT INTO workday_overrides SELECT * FROM _bak_task_workday_overrides;

DROP TABLE _bak_task_stages;
DROP TABLE _bak_task_milestones;
DROP TABLE _bak_task_workday_overrides;
