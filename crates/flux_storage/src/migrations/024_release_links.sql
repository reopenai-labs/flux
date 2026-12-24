-- Persist structured external links on project milestones (same schema as gantt_tasks.links_json).
ALTER TABLE project_releases ADD COLUMN links_json TEXT NOT NULL DEFAULT '[]';
