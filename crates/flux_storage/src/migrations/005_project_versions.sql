ALTER TABLE projects ADD COLUMN current_version TEXT NOT NULL DEFAULT '';
ALTER TABLE projects ADD COLUMN next_version TEXT NOT NULL DEFAULT '';
ALTER TABLE projects ADD COLUMN next_release_date TEXT;
