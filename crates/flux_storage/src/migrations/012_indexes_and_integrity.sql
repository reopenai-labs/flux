-- Recalibrate wait anchors while ignoring skipped predecessor stages.
UPDATE task_stages AS stage
SET ready_at = (
    SELECT prev.completed_at
    FROM task_stages AS prev
    WHERE prev.task_id = stage.task_id
      AND prev.skipped = 0
      AND (
          prev.sort_order < stage.sort_order
          OR (prev.sort_order = stage.sort_order AND prev.id < stage.id)
      )
    ORDER BY prev.sort_order DESC, prev.id DESC
    LIMIT 1
)
WHERE stage.ready_at IS NOT NULL
  AND (
    SELECT prev.completed_at
    FROM task_stages AS prev
    WHERE prev.task_id = stage.task_id
      AND prev.skipped = 0
      AND (
          prev.sort_order < stage.sort_order
          OR (prev.sort_order = stage.sort_order AND prev.id < stage.id)
      )
    ORDER BY prev.sort_order DESC, prev.id DESC
    LIMIT 1
  ) IS NOT NULL;

-- Normalize skipped stages so reopening cannot revive a stale start time.
UPDATE task_stages SET started_at = NULL WHERE skipped = 1 AND started_at IS NOT NULL;

-- Drop the unread audit event table.
DROP TABLE IF EXISTS task_stage_events;

-- Rebuild task_stages without the dead `round` and `planned_start` columns.
CREATE TABLE task_stages_new (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id INTEGER NOT NULL REFERENCES gantt_tasks(id) ON DELETE CASCADE,
    stage_key TEXT NOT NULL,
    sort_order INTEGER NOT NULL,
    planned_end TEXT,
    ready_at INTEGER,
    started_at INTEGER,
    completed_at INTEGER,
    skipped INTEGER NOT NULL DEFAULT 0 CHECK (skipped IN (0, 1)),
    wait_reason TEXT,
    note TEXT,
    assignees_json TEXT NOT NULL DEFAULT '[]',
    UNIQUE(task_id, stage_key)
) STRICT;

INSERT INTO task_stages_new
    (id, task_id, stage_key, sort_order, planned_end, ready_at, started_at,
     completed_at, skipped, wait_reason, note, assignees_json)
SELECT id, task_id, stage_key, sort_order, planned_end, ready_at, started_at,
       completed_at, skipped, wait_reason, note, assignees_json
FROM task_stages
WHERE id IN (SELECT MIN(id) FROM task_stages GROUP BY task_id, stage_key)
ORDER BY id;

DROP TABLE task_stages;
ALTER TABLE task_stages_new RENAME TO task_stages;
CREATE INDEX idx_task_stages_task ON task_stages(task_id, sort_order, id);

-- Drop dead / write-only columns from gantt_tasks.
ALTER TABLE gantt_tasks DROP COLUMN color_hex;
ALTER TABLE gantt_tasks DROP COLUMN progress;
ALTER TABLE gantt_tasks DROP COLUMN test_submit_date;

-- Rebuild task_groups with STRICT while preserving gantt_tasks.group_id.
CREATE TABLE _task_group_members AS
SELECT id AS task_id, group_id FROM gantt_tasks WHERE group_id IS NOT NULL;

CREATE TABLE task_groups_new (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name TEXT NOT NULL DEFAULT '',
    color_hex INTEGER NOT NULL DEFAULT 6513142,
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    updated_at INTEGER NOT NULL DEFAULT (unixepoch())
) STRICT;

INSERT INTO task_groups_new (id, project_id, name, color_hex, created_at, updated_at)
SELECT id, project_id, name, color_hex, created_at, updated_at FROM task_groups;

DROP TABLE task_groups;
ALTER TABLE task_groups_new RENAME TO task_groups;

UPDATE gantt_tasks
SET group_id = (SELECT group_id FROM _task_group_members WHERE task_id = gantt_tasks.id)
WHERE id IN (SELECT task_id FROM _task_group_members);
DROP TABLE _task_group_members;

CREATE INDEX idx_task_groups_project ON task_groups(project_id, id);

-- Rebuild workday_overrides with cascading foreign keys and a strict scope CHECK.
CREATE TABLE workday_overrides_new (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    scope TEXT NOT NULL CHECK (scope IN ('global', 'project', 'task')),
    scope_id INTEGER REFERENCES projects(id) ON DELETE CASCADE,
    task_id INTEGER REFERENCES gantt_tasks(id) ON DELETE CASCADE,
    start_date TEXT NOT NULL,
    end_date TEXT NOT NULL,
    effect TEXT NOT NULL CHECK (effect IN ('work', 'rest')),
    note TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    CHECK (
        (scope = 'global' AND scope_id IS NULL AND task_id IS NULL)
        OR (scope = 'project' AND scope_id IS NOT NULL AND task_id IS NULL)
        OR (scope = 'task' AND scope_id IS NOT NULL AND task_id IS NOT NULL)
    )
) STRICT;

INSERT INTO workday_overrides_new
    (id, scope, scope_id, task_id, start_date, end_date, effect, note, created_at)
SELECT id, scope, scope_id, task_id, start_date, end_date, effect, note, created_at
FROM workday_overrides
WHERE (scope = 'global' AND scope_id IS NULL AND task_id IS NULL)
   OR (scope = 'project' AND scope_id IS NOT NULL AND task_id IS NULL
       AND scope_id IN (SELECT id FROM projects))
   OR (scope = 'task' AND scope_id IS NOT NULL AND task_id IS NOT NULL
       AND scope_id IN (SELECT id FROM projects)
       AND task_id IN (SELECT id FROM gantt_tasks));

DROP TABLE workday_overrides;
ALTER TABLE workday_overrides_new RENAME TO workday_overrides;
CREATE INDEX idx_workday_overrides_scope
    ON workday_overrides(scope, scope_id, start_date, end_date);

-- Index for subscription-scoped calendar queries.
CREATE INDEX IF NOT EXISTS idx_calendar_events_subscription
    ON calendar_events(subscription_id, start_date, id);

-- Drop the unused metadata table (was only touched by a database test).
DROP TABLE IF EXISTS app_metadata;
