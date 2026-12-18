CREATE TABLE IF NOT EXISTS project_members (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    status TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'departed')),
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    updated_at INTEGER NOT NULL DEFAULT (unixepoch()),
    UNIQUE(project_id, name COLLATE NOCASE)
) STRICT;

CREATE INDEX IF NOT EXISTS idx_project_members_project
    ON project_members(project_id, status, name COLLATE NOCASE);

CREATE TABLE IF NOT EXISTS project_releases (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    version TEXT NOT NULL CHECK (length(trim(version)) > 0),
    release_date TEXT CHECK (
        release_date IS NULL
        OR (length(release_date) = 10 AND date(release_date) IS NOT NULL)
    ),
    released INTEGER NOT NULL DEFAULT 0 CHECK (released IN (0, 1)),
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    updated_at INTEGER NOT NULL DEFAULT (unixepoch()),
    UNIQUE(project_id, version COLLATE NOCASE)
) STRICT;

CREATE UNIQUE INDEX IF NOT EXISTS idx_project_releases_unique_date
    ON project_releases(project_id, release_date)
    WHERE release_date IS NOT NULL;

CREATE INDEX IF NOT EXISTS idx_project_releases_project
    ON project_releases(project_id, released, release_date);

ALTER TABLE gantt_tasks ADD COLUMN links_json TEXT NOT NULL DEFAULT '[]';
ALTER TABLE gantt_tasks ADD COLUMN description TEXT NOT NULL DEFAULT '';
