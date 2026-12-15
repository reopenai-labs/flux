CREATE TABLE IF NOT EXISTS task_stages (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id INTEGER NOT NULL REFERENCES gantt_tasks(id) ON DELETE CASCADE,
    stage_key TEXT NOT NULL,
    round INTEGER NOT NULL DEFAULT 1,
    sort_order INTEGER NOT NULL,
    planned_start TEXT,
    planned_end TEXT,
    ready_at INTEGER,
    started_at INTEGER,
    completed_at INTEGER,
    skipped INTEGER NOT NULL DEFAULT 0 CHECK (skipped IN (0, 1)),
    wait_reason TEXT,
    wait_counterparty TEXT,
    wait_expected_at INTEGER,
    wait_note TEXT,
    note TEXT,
    UNIQUE(task_id, stage_key, round)
) STRICT;

CREATE INDEX IF NOT EXISTS idx_task_stages_task
    ON task_stages(task_id, sort_order, id);

CREATE TABLE IF NOT EXISTS task_stage_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id INTEGER NOT NULL REFERENCES gantt_tasks(id) ON DELETE CASCADE,
    stage_id INTEGER REFERENCES task_stages(id) ON DELETE SET NULL,
    kind TEXT NOT NULL,
    occurred_at INTEGER NOT NULL,
    actor TEXT NOT NULL DEFAULT '',
    note TEXT NOT NULL DEFAULT '',
    payload_json TEXT NOT NULL DEFAULT '{}'
) STRICT;

CREATE INDEX IF NOT EXISTS idx_task_stage_events_task
    ON task_stage_events(task_id, occurred_at, id);

CREATE TABLE IF NOT EXISTS task_milestones (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id INTEGER NOT NULL REFERENCES gantt_tasks(id) ON DELETE CASCADE,
    key TEXT NOT NULL,
    planned_date TEXT,
    actual_at INTEGER,
    UNIQUE(task_id, key)
) STRICT;
