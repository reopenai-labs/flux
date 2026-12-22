DROP INDEX IF EXISTS idx_project_releases_unique_date;

ALTER TABLE project_releases ADD COLUMN notes TEXT NOT NULL DEFAULT '';

ALTER TABLE gantt_tasks ADD COLUMN release_id INTEGER
    REFERENCES project_releases(id) ON DELETE SET NULL;

ALTER TABLE gantt_tasks ADD COLUMN completed_at TEXT CHECK (
    completed_at IS NULL
    OR (length(completed_at) = 10 AND date(completed_at) IS NOT NULL)
);

CREATE INDEX IF NOT EXISTS idx_gantt_tasks_project_release
    ON gantt_tasks(project_id, release_id);
