-- Partial index on gantt_tasks(release_id) to avoid full-table scans when
-- deleting or querying tasks bound to a release milestone.
CREATE INDEX IF NOT EXISTS idx_gantt_tasks_release_id
    ON gantt_tasks(release_id)
    WHERE release_id IS NOT NULL;
