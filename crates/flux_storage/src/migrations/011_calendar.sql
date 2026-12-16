CREATE TABLE IF NOT EXISTS calendar_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    subscription_id TEXT NOT NULL,
    summary TEXT NOT NULL,
    start_date TEXT NOT NULL,
    end_date TEXT NOT NULL,
    role TEXT NOT NULL CHECK (role IN ('rest', 'work', 'display'))
) STRICT;

CREATE INDEX IF NOT EXISTS idx_calendar_events_range
    ON calendar_events(start_date, end_date);

CREATE TABLE IF NOT EXISTS calendar_sync_states (
    subscription_id TEXT PRIMARY KEY,
    last_synced_at INTEGER NOT NULL DEFAULT 0,
    last_error TEXT NOT NULL DEFAULT ''
) STRICT;

CREATE TABLE IF NOT EXISTS workday_overrides (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    scope TEXT NOT NULL CHECK (scope IN ('global', 'project', 'task')),
    scope_id INTEGER,
    task_id INTEGER,
    start_date TEXT NOT NULL,
    end_date TEXT NOT NULL,
    effect TEXT NOT NULL CHECK (effect IN ('work', 'rest')),
    note TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL DEFAULT (unixepoch())
) STRICT;

CREATE INDEX IF NOT EXISTS idx_workday_overrides_scope
    ON workday_overrides(scope, scope_id, start_date, end_date);
