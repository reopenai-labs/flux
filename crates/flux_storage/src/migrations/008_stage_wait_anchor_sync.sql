-- Reconcile persisted wait anchors with the previous stage's completion day.
-- A stage becomes ready on the previous stage's inclusive completion day.
-- Older builds did not update ready_at when the previous stage's completion
-- date was edited in the stage editor, so repair those stale anchors here.
UPDATE task_stages AS stage
SET ready_at = (
    SELECT prev.completed_at
    FROM task_stages AS prev
    WHERE prev.task_id = stage.task_id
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
      AND (
          prev.sort_order < stage.sort_order
          OR (prev.sort_order = stage.sort_order AND prev.id < stage.id)
      )
    ORDER BY prev.sort_order DESC, prev.id DESC
    LIMIT 1
  ) IS NOT NULL;
