-- Simplify wait info to a single free-form text field stored in wait_reason.
-- Convert preset enum codes (and optional counterparty) from older versions
-- into readable Chinese text before dropping the unused columns.
UPDATE task_stages
SET wait_reason = CASE
    WHEN wait_reason IS NOT NULL
         AND wait_counterparty IS NOT NULL
         AND TRIM(wait_counterparty) <> ''
        THEN CASE wait_reason
            WHEN 'partner_not_ready' THEN '等待对方就绪'
            WHEN 'environment' THEN '等待环境就绪'
            WHEN 'test_resource' THEN '等待测试资源'
            WHEN 'release_window' THEN '等待发布窗口'
            WHEN 'other' THEN '其他原因'
            ELSE wait_reason
        END || ' · ' || TRIM(wait_counterparty)
    WHEN wait_reason IS NOT NULL
        THEN CASE wait_reason
            WHEN 'partner_not_ready' THEN '等待对方就绪'
            WHEN 'environment' THEN '等待环境就绪'
            WHEN 'test_resource' THEN '等待测试资源'
            WHEN 'release_window' THEN '等待发布窗口'
            WHEN 'other' THEN '其他原因'
            ELSE wait_reason
        END
    ELSE TRIM(wait_counterparty)
END
WHERE wait_reason IS NOT NULL
   OR (wait_counterparty IS NOT NULL AND TRIM(wait_counterparty) <> '');

ALTER TABLE task_stages DROP COLUMN wait_counterparty;
ALTER TABLE task_stages DROP COLUMN wait_expected_at;
ALTER TABLE task_stages DROP COLUMN wait_note;
