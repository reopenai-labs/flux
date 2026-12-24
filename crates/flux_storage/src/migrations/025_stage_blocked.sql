-- Add explicit blocked flag to task_stages so in-progress or waiting stages can be marked Blocked.
ALTER TABLE task_stages ADD COLUMN blocked INTEGER NOT NULL DEFAULT 0 CHECK (blocked IN (0, 1));
