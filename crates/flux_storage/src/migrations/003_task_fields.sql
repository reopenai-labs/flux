ALTER TABLE gantt_tasks ADD COLUMN priority TEXT NOT NULL DEFAULT 'P1';
ALTER TABLE gantt_tasks ADD COLUMN assignees_json TEXT NOT NULL DEFAULT '[]';
ALTER TABLE gantt_tasks ADD COLUMN expected_launch_date TEXT;
ALTER TABLE gantt_tasks ADD COLUMN status TEXT NOT NULL DEFAULT 'pending';
