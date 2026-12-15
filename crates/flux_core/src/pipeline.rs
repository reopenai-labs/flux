use std::time::{SystemTime, UNIX_EPOCH};

use crate::{GanttTask, SimpleDate};

/// Strongly typed identifier for a `TaskStage`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StageId(pub i64);

impl StageId {
    /// Returns the underlying integer value.
    pub const fn as_i64(self) -> i64 {
        self.0
    }
}

/// Delivery pipeline stage in canonical lifecycle order:
/// `方案设计 → 开发 → 联调 → 测试 → UAT → 上线`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StageKey {
    Design,
    #[default]
    Dev,
    Integration,
    Test,
    Uat,
    Release,
}

impl StageKey {
    /// All pipeline stages in lifecycle order.
    pub const ALL: [Self; 6] = [
        Self::Design,
        Self::Dev,
        Self::Integration,
        Self::Test,
        Self::Uat,
        Self::Release,
    ];

    /// Canonical storage identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Design => "design",
            Self::Dev => "dev",
            Self::Integration => "integration",
            Self::Test => "test",
            Self::Uat => "uat",
            Self::Release => "release",
        }
    }

    /// Parses a stored stage key.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "design" => Some(Self::Design),
            "dev" => Some(Self::Dev),
            "integration" => Some(Self::Integration),
            "test" => Some(Self::Test),
            "uat" => Some(Self::Uat),
            "release" => Some(Self::Release),
            _ => None,
        }
    }

    /// Human-readable Chinese label for UI display.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Design => "方案设计",
            Self::Dev => "开发",
            Self::Integration => "联调",
            Self::Test => "测试",
            Self::Uat => "UAT",
            Self::Release => "上线",
        }
    }

    /// Stable semantic accent color (RGB hex) unique to this stage.
    ///
    /// Tones are deep enough to pair with white labels while remaining vivid
    /// when placed inside the pastel task bar capsule.
    pub const fn color_hex(self) -> u32 {
        match self {
            Self::Design => 0x000F_766E,      // Teal 700
            Self::Dev => 0x0025_63EB,         // Blue 600
            Self::Integration => 0x000E_7490, // Cyan 700
            Self::Test => 0x007C_3AED,        // Violet 600
            Self::Uat => 0x00C2_410C,         // Orange 700
            Self::Release => 0x0004_7857,     // Emerald 700
        }
    }

    /// Position in the default pipeline (`0..6`).
    pub const fn sort_index(self) -> usize {
        match self {
            Self::Design => 0,
            Self::Dev => 1,
            Self::Integration => 2,
            Self::Test => 3,
            Self::Uat => 4,
            Self::Release => 5,
        }
    }

    /// Milestone reached when this stage completes, if any.
    pub const fn milestone(self) -> Option<MilestoneKey> {
        match self {
            Self::Dev => Some(MilestoneKey::TestSubmit),
            Self::Test => Some(MilestoneKey::UatDelivery),
            Self::Release => Some(MilestoneKey::Release),
            Self::Design | Self::Integration | Self::Uat => None,
        }
    }
}

/// Derived lifecycle state of a `TaskStage`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StageState {
    NotStarted,
    Waiting,
    InProgress,
    Done,
    Skipped,
}

impl StageState {
    /// Human-readable Chinese label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::NotStarted => "未开始",
            Self::Waiting => "等待中",
            Self::InProgress => "进行中",
            Self::Done => "已完成",
            Self::Skipped => "已跳过",
        }
    }
}

/// Reason a stage is ready but waiting for an external condition before starting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WaitReason {
    PartnerNotReady,
    Environment,
    TestResource,
    ReleaseWindow,
    Other,
}

impl WaitReason {
    /// All preset wait reasons in display order.
    pub const ALL: [Self; 5] = [
        Self::PartnerNotReady,
        Self::Environment,
        Self::TestResource,
        Self::ReleaseWindow,
        Self::Other,
    ];

    /// Canonical storage identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PartnerNotReady => "partner_not_ready",
            Self::Environment => "environment",
            Self::TestResource => "test_resource",
            Self::ReleaseWindow => "release_window",
            Self::Other => "other",
        }
    }

    /// Parses a stored wait reason.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "partner_not_ready" => Some(Self::PartnerNotReady),
            "environment" => Some(Self::Environment),
            "test_resource" => Some(Self::TestResource),
            "release_window" => Some(Self::ReleaseWindow),
            "other" => Some(Self::Other),
            _ => None,
        }
    }

    /// Human-readable Chinese label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::PartnerNotReady => "等待对方就绪",
            Self::Environment => "等待环境就绪",
            Self::TestResource => "等待测试资源",
            Self::ReleaseWindow => "等待发布窗口",
            Self::Other => "其他原因",
        }
    }
}

/// Key milestones along the delivery pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MilestoneKey {
    TestSubmit,
    UatDelivery,
    Release,
}

impl MilestoneKey {
    /// All milestones in lifecycle order.
    pub const ALL: [Self; 3] = [Self::TestSubmit, Self::UatDelivery, Self::Release];

    /// Canonical storage identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TestSubmit => "test_submit",
            Self::UatDelivery => "uat_delivery",
            Self::Release => "release",
        }
    }

    /// Parses a stored milestone key.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "test_submit" => Some(Self::TestSubmit),
            "uat_delivery" => Some(Self::UatDelivery),
            "release" => Some(Self::Release),
            _ => None,
        }
    }

    /// Human-readable Chinese label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::TestSubmit => "提测",
            Self::UatDelivery => "交付UAT",
            Self::Release => "上线",
        }
    }
}

/// One stage instance belonging to a task (one row per stage per round).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskStage {
    pub id: StageId,
    pub task_id: crate::TaskId,
    pub stage_key: StageKey,
    pub round: i64,
    pub sort_order: i64,
    pub planned_start: Option<SimpleDate>,
    pub planned_end: Option<SimpleDate>,
    pub ready_at: Option<i64>,
    pub started_at: Option<i64>,
    pub completed_at: Option<i64>,
    pub skipped: bool,
    pub wait_reason: Option<WaitReason>,
    pub wait_counterparty: Option<String>,
    pub wait_expected_at: Option<i64>,
    pub wait_note: Option<String>,
    pub note: Option<String>,
}

impl TaskStage {
    /// Derives the stage lifecycle state from its timestamps.
    pub const fn state(&self) -> StageState {
        if self.skipped {
            StageState::Skipped
        } else if self.completed_at.is_some() {
            StageState::Done
        } else if self.started_at.is_some() {
            StageState::InProgress
        } else if self.ready_at.is_some() {
            StageState::Waiting
        } else {
            StageState::NotStarted
        }
    }

    /// Calendar date when the stage became ready to start.
    pub fn ready_date(&self) -> Option<SimpleDate> {
        self.ready_at.map(date_from_unix)
    }

    /// Calendar date when the stage actually started.
    pub fn started_date(&self) -> Option<SimpleDate> {
        self.started_at.map(date_from_unix)
    }

    /// Calendar date when the stage completed.
    pub fn completed_date(&self) -> Option<SimpleDate> {
        self.completed_at.map(date_from_unix)
    }

    /// Number of calendar days spent waiting before this stage started (or up to `today` while waiting).
    pub fn wait_days(&self, today: SimpleDate) -> i64 {
        let Some(ready) = self.ready_date() else {
            return 0;
        };
        match self.started_date() {
            Some(started) => ready.days_between(started).max(0),
            None if self.state() == StageState::Waiting => ready.days_between(today).max(0),
            None => 0,
        }
    }

    /// Calendar-day span of active work, matching the Gantt block width.
    ///
    /// Completed stages occupy `[started, completed)` with a minimum of one day;
    /// in-progress stages include today's cell.
    pub fn active_span_days(&self, today: SimpleDate) -> i64 {
        let Some(started) = self.started_date() else {
            return 0;
        };
        let min_end = started.add_days(1);
        let end = match self.completed_date() {
            Some(completed) => completed.max(min_end),
            None => today.add_days(1).max(min_end),
        };
        started.days_between(end).max(1)
    }
}

/// Milestone record with its planned date and actual achievement timestamp.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskMilestone {
    pub task_id: crate::TaskId,
    pub key: MilestoneKey,
    pub planned_date: Option<SimpleDate>,
    pub actual_at: Option<i64>,
}

impl TaskMilestone {
    /// Calendar date when the milestone was actually reached.
    pub fn actual_date(&self) -> Option<SimpleDate> {
        self.actual_at.map(date_from_unix)
    }
}

/// Editable attributes of an existing stage (its type/`stage_key` is immutable).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateStage {
    /// Actual start timestamp (seconds since Unix epoch).
    pub started_at: Option<i64>,
    /// Actual completion timestamp; `None` means the stage is still in progress.
    pub completed_at: Option<i64>,
    /// Free-form note.
    pub note: Option<String>,
}

/// User-initiated pipeline transition applied atomically by the storage layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StageAction {
    /// Starts a stage that was not started yet (closes any preceding wait).
    Start { stage_id: StageId },
    /// Completes the current stage and immediately starts the next one.
    CompleteAndStart {
        stage_id: StageId,
        next_stage_id: StageId,
    },
    /// Completes the current stage and leaves the next stage ready-but-waiting.
    CompleteAndWait {
        stage_id: StageId,
        next_stage_id: StageId,
        reason: WaitReason,
        counterparty: Option<String>,
    },
    /// Completes the final stage (`release`).
    CompleteFinal { stage_id: StageId },
    /// Marks the current stage as skipped (not applicable / abandoned) without completing it.
    Skip { stage_id: StageId },
    /// Advances to any later stage: completes the current stage when in progress
    /// (otherwise skips it), skips all intervening stages, and starts `target_stage_id`.
    JumpTo {
        stage_id: StageId,
        target_stage_id: StageId,
    },
    /// Rolls the task back to an earlier stage: reopens the target stage (completed
    /// stages reopen as in-progress, skipped stages are restored) and clears every
    /// later stage plus milestone actuals that are no longer valid.
    RollbackTo { target_stage_id: StageId },
    /// Resets the current stage (started/waiting) back to not-started.
    ResetStage { stage_id: StageId },
    /// Deletes (skips) a stage regardless of its current state.
    Delete { stage_id: StageId },
}

/// Converts a Unix timestamp (seconds) to its UTC calendar date.
pub fn date_from_unix(seconds: i64) -> SimpleDate {
    SimpleDate::from_epoch_days(seconds.div_euclid(86_400))
}

/// Returns the Unix timestamp (seconds) for 00:00 UTC of `date`.
pub fn unix_day_start(date: SimpleDate) -> i64 {
    date.to_epoch_days().saturating_mul(86_400)
}

/// Returns the current Unix timestamp in seconds.
pub fn now_unix_seconds() -> i64 {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    i64::try_from(secs).unwrap_or(i64::MAX)
}

impl GanttTask {
    /// Returns the current stage: the first stage not yet completed or skipped.
    pub fn current_stage(&self) -> Option<&TaskStage> {
        self.stages
            .iter()
            .filter(|stage| !matches!(stage.state(), StageState::Done | StageState::Skipped))
            .min_by_key(|stage| (stage.sort_order, stage.id.as_i64()))
    }

    /// Returns the next stage after `stage` in pipeline order, skipping skipped stages.
    pub fn next_stage_after(&self, stage: &TaskStage) -> Option<&TaskStage> {
        self.stages
            .iter()
            .filter(|candidate| {
                candidate.sort_order > stage.sort_order
                    && !matches!(candidate.state(), StageState::Skipped)
            })
            .min_by_key(|candidate| (candidate.sort_order, candidate.id.as_i64()))
    }

    /// Looks up a milestone record by key.
    pub fn milestone(&self, key: MilestoneKey) -> Option<&TaskMilestone> {
        self.milestones
            .iter()
            .find(|milestone| milestone.key == key)
    }

    /// Compact label describing the current stage/state for table cells.
    pub fn stage_display_label(&self) -> String {
        if self.stages.is_empty() {
            return self.status.label().to_string();
        }
        let Some(stage) = self.current_stage() else {
            let release_completed = self.stages.iter().any(|candidate| {
                candidate.stage_key == StageKey::Release && candidate.state() == StageState::Done
            });
            return if release_completed {
                "已上线".to_string()
            } else {
                "已完成".to_string()
            };
        };
        match stage.state() {
            StageState::Waiting => format!("等待{}", stage.stage_key.label()),
            StageState::InProgress => format!("{}中", stage.stage_key.label()),
            StageState::NotStarted => format!("待{}", stage.stage_key.label()),
            StageState::Done | StageState::Skipped => stage.stage_key.label().to_string(),
        }
    }

    /// Semantic accent color for the current stage (or release emerald when complete).
    pub fn stage_display_color_hex(&self) -> u32 {
        if self.stages.is_empty() {
            return self.status.color_hex();
        }
        self.current_stage()
            .map_or(StageKey::Release.color_hex(), |stage| {
                stage.stage_key.color_hex()
            })
    }

    /// Returns `true` when every pipeline stage is done or skipped.
    pub fn is_pipeline_done(&self) -> bool {
        !self.stages.is_empty()
            && self
                .stages
                .iter()
                .all(|stage| matches!(stage.state(), StageState::Done | StageState::Skipped))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        StageAction, StageId, StageKey, StageState, TaskMilestone, TaskStage, WaitReason,
        date_from_unix, unix_day_start,
    };
    use crate::{GanttTask, SimpleDate, TaskId, TaskPriority, TaskStatus};

    fn stage(id: i64, key: StageKey, sort_order: i64) -> TaskStage {
        TaskStage {
            id: StageId(id),
            task_id: TaskId(1),
            stage_key: key,
            round: 1,
            sort_order,
            planned_start: None,
            planned_end: None,
            ready_at: None,
            started_at: None,
            completed_at: None,
            skipped: false,
            wait_reason: None,
            wait_counterparty: None,
            wait_expected_at: None,
            wait_note: None,
            note: None,
        }
    }

    fn base_task(stages: Vec<TaskStage>, milestones: Vec<TaskMilestone>) -> GanttTask {
        GanttTask {
            id: TaskId(1),
            project_id: crate::ProjectId(1),
            title: "Task".into(),
            priority: TaskPriority::P1,
            assignees: Vec::new(),
            dependencies: Vec::new(),
            expected_launch_date: None,
            start_date: SimpleDate::from_epoch_days(0),
            test_submit_date: None,
            end_date: SimpleDate::from_epoch_days(5),
            status: TaskStatus::Pending,
            sort_order: 0,
            stages,
            milestones,
        }
    }

    #[test]
    fn stage_round_trip_and_order() {
        for key in StageKey::ALL {
            assert_eq!(StageKey::parse(key.as_str()), Some(key));
        }
        for reason in WaitReason::ALL {
            assert_eq!(WaitReason::parse(reason.as_str()), Some(reason));
        }
        assert_eq!(StageKey::ALL[0], StageKey::Design);
        assert_eq!(StageKey::ALL[5], StageKey::Release);
    }

    #[test]
    fn stage_state_and_wait_days_derivation() {
        let mut s = stage(1, StageKey::Integration, 2);
        assert_eq!(s.state(), StageState::NotStarted);
        assert_eq!(s.wait_days(SimpleDate::from_epoch_days(10)), 0);

        s.ready_at = Some(unix_day_start(SimpleDate::from_epoch_days(10)));
        assert_eq!(s.state(), StageState::Waiting);
        assert_eq!(s.wait_days(SimpleDate::from_epoch_days(13)), 3);

        s.started_at = Some(unix_day_start(SimpleDate::from_epoch_days(12)));
        assert_eq!(s.state(), StageState::InProgress);
        assert_eq!(s.wait_days(SimpleDate::from_epoch_days(14)), 2);
        assert_eq!(s.active_span_days(SimpleDate::from_epoch_days(14)), 3);

        s.completed_at = Some(unix_day_start(SimpleDate::from_epoch_days(15)));
        assert_eq!(s.state(), StageState::Done);
        assert_eq!(s.active_span_days(SimpleDate::from_epoch_days(20)), 3);

        s.skipped = true;
        assert_eq!(s.state(), StageState::Skipped);
    }

    #[test]
    fn date_unix_helpers_round_trip() {
        let date = SimpleDate::from_epoch_days(20_000);
        let ts = unix_day_start(date);
        assert_eq!(date_from_unix(ts), date);
        assert_eq!(date_from_unix(ts + 43_200), date);
    }

    #[test]
    fn current_stage_label_and_next_stage() {
        let mut design = stage(1, StageKey::Design, 0);
        design.completed_at = Some(unix_day_start(SimpleDate::from_epoch_days(1)));
        let mut dev = stage(2, StageKey::Dev, 1);
        dev.started_at = Some(unix_day_start(SimpleDate::from_epoch_days(1)));
        let integration = stage(3, StageKey::Integration, 2);
        let mut task = base_task(vec![design, dev.clone(), integration], Vec::new());

        assert_eq!(task.stage_display_label(), "开发中");
        assert_eq!(task.stage_display_color_hex(), StageKey::Dev.color_hex());
        assert_eq!(
            task.next_stage_after(&dev).map(|s| s.stage_key),
            Some(StageKey::Integration)
        );
        assert!(!task.is_pipeline_done());

        dev.completed_at = Some(unix_day_start(SimpleDate::from_epoch_days(3)));
        let mut stages = task.stages.clone();
        stages[1] = dev;
        stages[2].ready_at = Some(unix_day_start(SimpleDate::from_epoch_days(3)));
        task.stages = stages;
        assert_eq!(task.stage_display_label(), "等待联调");

        let action = StageAction::CompleteAndWait {
            stage_id: StageId(2),
            next_stage_id: StageId(3),
            reason: WaitReason::PartnerNotReady,
            counterparty: Some("支付网关组".into()),
        };
        assert!(matches!(action, StageAction::CompleteAndWait { .. }));
    }

    #[test]
    fn pending_and_complete_labels() {
        let stages: Vec<TaskStage> = StageKey::ALL
            .iter()
            .enumerate()
            .map(|(idx, key)| {
                stage(
                    i64::try_from(idx + 1).unwrap_or(1),
                    *key,
                    i64::try_from(idx).unwrap_or(0),
                )
            })
            .collect();
        let task = base_task(stages, Vec::new());
        assert_eq!(task.stage_display_label(), "待方案设计");

        let mut done = base_task(
            StageKey::ALL
                .iter()
                .enumerate()
                .map(|(idx, key)| {
                    let mut s = stage(
                        i64::try_from(idx + 1).unwrap_or(1),
                        *key,
                        i64::try_from(idx).unwrap_or(0),
                    );
                    s.completed_at = Some(0);
                    s
                })
                .collect(),
            vec![TaskMilestone {
                task_id: TaskId(1),
                key: super::MilestoneKey::Release,
                planned_date: None,
                actual_at: Some(0),
            }],
        );
        assert_eq!(done.stage_display_label(), "已上线");
        assert!(done.is_pipeline_done());
        assert!(done.milestone(super::MilestoneKey::Release).is_some());
        done.stages.clear();
        assert_eq!(done.stage_display_label(), "待处理");
    }
}
