use std::time::{SystemTime, UNIX_EPOCH};

use crate::{CivilDate, ProjectId, Task, WorkCalendar, WorkScope};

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

impl MilestoneKey {
    /// Pipeline stage whose completion reaches this milestone.
    pub const fn stage_key(self) -> StageKey {
        match self {
            Self::TestSubmit => StageKey::Dev,
            Self::UatDelivery => StageKey::Test,
            Self::Release => StageKey::Release,
        }
    }
}

/// Derived lifecycle state of a `TaskStage`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StageState {
    NotStarted,
    Waiting,
    Blocked,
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
            Self::Blocked => "阻塞中",
            Self::InProgress => "进行中",
            Self::Done => "已完成",
            Self::Skipped => "已跳过",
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

/// One stage instance belonging to a task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskStage {
    pub id: StageId,
    pub task_id: crate::TaskId,
    pub stage_key: StageKey,
    pub sort_order: i64,
    pub planned_end: Option<CivilDate>,
    pub ready_at: Option<i64>,
    pub started_at: Option<i64>,
    pub completed_at: Option<i64>,
    pub skipped: bool,
    /// Whether this stage is explicitly marked as blocked (while waiting or in progress).
    pub blocked: bool,
    /// Free-form text describing why this stage waited or is blocked.
    pub wait_reason: Option<String>,
    pub note: Option<String>,
    /// Optional stage-specific assignees (empty means inherited from the task).
    pub assignees: Vec<String>,
}

/// Delivery status of a stage compared against its expected delivery date.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExpectedDeliveryStatus {
    /// No expected delivery date is set.
    NotSet,
    /// Expected date is in the future outside the near-due window.
    Pending,
    /// Expected date is within `near_days` (including today).
    NearDue,
    /// Expected date has passed and the stage is not completed yet.
    Overdue,
    /// Stage completed on or before the expected date.
    DoneOnTime,
    /// Stage completed after the expected date.
    DoneLate,
    /// Stage was skipped/deleted.
    Skipped,
}

impl TaskStage {
    /// Stable ordering key combining `sort_order` with the stage id tie-breaker.
    pub const fn order_key(&self) -> (i64, i64) {
        (self.sort_order, self.id.as_i64())
    }

    /// Derives the stage lifecycle state from its timestamps.
    pub const fn state(&self) -> StageState {
        if self.skipped {
            StageState::Skipped
        } else if self.completed_at.is_some() {
            StageState::Done
        } else if self.blocked {
            StageState::Blocked
        } else if self.started_at.is_some() {
            StageState::InProgress
        } else if self.ready_at.is_some() {
            StageState::Waiting
        } else {
            StageState::NotStarted
        }
    }

    /// Calendar date when the stage became ready to start.
    ///
    /// This is normally the previous stage's completion day; waiting therefore
    /// starts on the following calendar day.
    pub fn ready_date(&self) -> Option<CivilDate> {
        self.ready_at.map(date_from_unix)
    }

    /// Calendar date when the stage actually started. This day is counted as active.
    pub fn started_date(&self) -> Option<CivilDate> {
        self.started_at.map(date_from_unix)
    }

    /// Calendar date when the stage completed. This day is counted as active (inclusive).
    pub fn completed_date(&self) -> Option<CivilDate> {
        self.completed_at.map(date_from_unix)
    }

    /// Calendar-day span spent waiting, matching the Gantt wait block width.
    ///
    /// The ready day itself is excluded: it belongs to the previous stage's
    /// completion day, so starting the next day means zero waiting days.
    pub fn wait_calendar_days(&self, today: CivilDate) -> i64 {
        if self.skipped || self.stage_key == StageKey::Release {
            return 0;
        }
        let Some(ready) = self.ready_date() else {
            return 0;
        };
        match self.started_date() {
            Some(started) => ready.days_between(started).saturating_sub(1).max(0),
            None if self.state() == StageState::Waiting => ready.days_between(today).max(0),
            None => 0,
        }
    }

    /// Number of workdays spent waiting before this stage started (or up to
    /// `today` while waiting), resolved through the shared [`WorkCalendar`].
    ///
    /// Weekends and holidays are excluded from the statistic, while the Gantt
    /// wait block still spans every calendar day for visual continuity.
    pub fn wait_workdays(
        &self,
        today: CivilDate,
        calendar: &WorkCalendar,
        project_id: ProjectId,
    ) -> i64 {
        if self.skipped || self.stage_key == StageKey::Release {
            return 0;
        }
        let Some(ready) = self.ready_date() else {
            return 0;
        };
        let scope = WorkScope::task(project_id, self.task_id);
        let wait_start = ready.add_days(1);
        match self.started_date() {
            Some(started) => calendar.workdays_inclusive(wait_start, started.add_days(-1), scope),
            None if self.state() == StageState::Waiting => {
                calendar.workdays_inclusive(wait_start, today, scope)
            }
            None => 0,
        }
    }

    /// Number of non-working calendar days covered by the wait interval
    /// (weekends, holidays, manually declared rest days).
    pub fn wait_rest_days(
        &self,
        today: CivilDate,
        calendar: &WorkCalendar,
        project_id: ProjectId,
    ) -> i64 {
        self.wait_calendar_days(today)
            .saturating_sub(self.wait_workdays(today, calendar, project_id))
    }

    /// Compares `planned_end` (the expected delivery date) against actual
    /// completion or `today`.
    ///
    /// Remaining and overdue windows are measured in effective workdays so
    /// weekends, holidays and declared overtime days flow into the status.
    pub fn expected_delivery_status(
        &self,
        today: CivilDate,
        near_days: i64,
        calendar: &WorkCalendar,
        project_id: ProjectId,
    ) -> ExpectedDeliveryStatus {
        if self.skipped {
            return ExpectedDeliveryStatus::Skipped;
        }
        let Some(planned) = self.planned_end else {
            return ExpectedDeliveryStatus::NotSet;
        };
        let scope = WorkScope::task(project_id, self.task_id);
        if let Some(completed) = self.completed_date() {
            return if calendar.workdays_after(planned, completed, scope) > 0 {
                ExpectedDeliveryStatus::DoneLate
            } else {
                ExpectedDeliveryStatus::DoneOnTime
            };
        }
        if calendar.workdays_after(planned, today, scope) > 0 {
            ExpectedDeliveryStatus::Overdue
        } else if calendar.workdays_after(today, planned, scope) <= near_days.max(0) {
            ExpectedDeliveryStatus::NearDue
        } else {
            ExpectedDeliveryStatus::Pending
        }
    }

    /// Effective workdays remaining from `today` until `planned_end`
    /// (workdays in `(today, planned_end]`). Returns `0` when overdue or unset.
    pub fn delivery_remaining_workdays(
        &self,
        today: CivilDate,
        calendar: &WorkCalendar,
        project_id: ProjectId,
    ) -> i64 {
        if self.skipped {
            return 0;
        }
        let Some(planned) = self.planned_end else {
            return 0;
        };
        if planned < today {
            return 0;
        }
        let scope = WorkScope::task(project_id, self.task_id);
        calendar.workdays_after(today, planned, scope)
    }

    /// Effective workdays elapsed after `planned_end` through `today`.
    pub fn delivery_overdue_workdays(
        &self,
        today: CivilDate,
        calendar: &WorkCalendar,
        project_id: ProjectId,
    ) -> i64 {
        if self.skipped {
            return 0;
        }
        let Some(planned) = self.planned_end else {
            return 0;
        };
        if today <= planned {
            return 0;
        }
        let scope = WorkScope::task(project_id, self.task_id);
        calendar.workdays_after(planned, today, scope)
    }

    /// Signed effective workday delta between completion and `planned_end`.
    ///
    /// Positive means completed early (N workdays before the planned date);
    /// negative means completed late. Returns `None` unless both dates exist.
    pub fn delivery_completion_delta_workdays(
        &self,
        calendar: &WorkCalendar,
        project_id: ProjectId,
    ) -> Option<i64> {
        if self.skipped {
            return None;
        }
        let planned = self.planned_end?;
        let completed = self.completed_date()?;
        let scope = WorkScope::task(project_id, self.task_id);
        if completed <= planned {
            Some(calendar.workdays_after(completed, planned, scope))
        } else {
            Some(-calendar.workdays_after(planned, completed, scope))
        }
    }

    /// Calendar-day span of active work, matching the Gantt block width.
    ///
    /// Completed stages include their completion day (`[started, completed]`),
    /// with a minimum of one day; in-progress stages include today's cell.
    pub fn active_calendar_days(&self, today: CivilDate) -> i64 {
        if self.skipped {
            return 0;
        }
        let Some(started) = self.started_date() else {
            return 0;
        };
        let min_end = started.add_days(1);
        let end = match self.completed_date() {
            Some(completed) => completed.add_days(1).max(min_end),
            None => today.add_days(1).max(min_end),
        };
        started.days_between(end).max(1)
    }

    /// Number of workdays actively worked on this stage, resolved through the
    /// shared [`WorkCalendar`].
    ///
    /// Completed stages include their completion day (`[started, completed]`);
    /// in-progress stages include today. Non-working days are excluded from the
    /// statistic, while the Gantt block itself stays calendar-continuous.
    pub fn active_workdays(
        &self,
        today: CivilDate,
        calendar: &WorkCalendar,
        project_id: ProjectId,
    ) -> i64 {
        if self.skipped {
            return 0;
        }
        let Some(started) = self.started_date() else {
            return 0;
        };
        let end = match self.completed_date() {
            Some(completed) => completed.max(started),
            None => today.max(started),
        };
        let scope = WorkScope::task(project_id, self.task_id);
        calendar.workdays_inclusive(started, end, scope)
    }
}

/// Milestone record with its planned date and actual achievement timestamp.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskMilestone {
    pub task_id: crate::TaskId,
    pub key: MilestoneKey,
    pub planned_date: Option<CivilDate>,
    pub actual_at: Option<i64>,
}

impl TaskMilestone {
    /// Calendar date when the milestone was actually reached.
    pub fn actual_date(&self) -> Option<CivilDate> {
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
    /// Optional stage-specific assignees (empty clears stage-level override).
    pub assignees: Vec<String>,
}

/// Editable wait metadata attached to a stage that has a wait record.
///
/// Updating wait info never changes `ready_at`, `started_at`, `completed_at`,
/// or the stage lifecycle state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateStageWait {
    /// Free-form wait reason text; `None` clears it.
    pub reason: Option<String>,
}

/// Editable expected delivery date attached to any non-skipped stage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateStagePlan {
    /// Expected delivery date (`None` clears it). This is the inclusive day
    /// by which the stage is expected to be completed.
    pub planned_end: Option<CivilDate>,
}

/// User-initiated pipeline transition applied atomically by the storage layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StageAction {
    /// Starts the current stage from `NotStarted` or `Waiting`, preserving its
    /// wait anchor so elapsed waiting days are locked.
    Start { stage_id: StageId },
    /// Explicitly marks the current `NotStarted` stage (non-`Release`) as
    /// `Waiting` starting at `now` (`ready_at = now`).
    MarkWaiting { stage_id: StageId },
    /// Clears an explicit wait on the current `Waiting` stage when no preceding
    /// stage is completed, returning it to `NotStarted`.
    ClearWaiting { stage_id: StageId },
    /// Marks the current `Waiting` or `InProgress` stage (non-`Release`) as `Blocked`
    /// with an optional reason.
    MarkBlocked {
        stage_id: StageId,
        reason: Option<String>,
    },
    /// Clears the `Blocked` flag on the current stage, returning it to `InProgress`
    /// (if started) or `Waiting` / `NotStarted`.
    ClearBlocked { stage_id: StageId },
    /// Completes the current in-progress stage. The next unstarted unskipped
    /// stage becomes `Waiting` on this completion day; an optional reason is
    /// stored on that next stage.
    Complete {
        stage_id: StageId,
        next_wait_reason: Option<String>,
    },
    /// Completes the current in-progress stage and immediately starts the
    /// adjacent next unskipped stage (zero waiting days).
    CompleteAndStart {
        stage_id: StageId,
        next_stage_id: StageId,
    },
    /// Skips every stage through the target. The current in-progress stage is
    /// completed instead of skipped. When `start_immediately` is true the target
    /// starts right away; otherwise a non-`Release` target enters `Waiting`
    /// (`ready_at = COALESCE(ready_at, effective_start)`) and `Release` enters
    /// `ReadyToShip`.
    JumpTo {
        target_stage_id: StageId,
        start_immediately: bool,
    },
    /// Resets the current in-progress stage (clearing `started_at` only); the
    /// stage returns to `Waiting` when a preceding stage is done, otherwise
    /// `NotStarted`.
    ResetStage { stage_id: StageId },
    /// Rolls the task back to an earlier stage: reopens the target stage (completed
    /// stages reopen as in-progress, skipped stages are restored) and clears every
    /// later stage plus milestone actuals that are no longer valid.
    RollbackTo { target_stage_id: StageId },
    /// Deletes (skips) a stage regardless of its current state.
    Delete { stage_id: StageId },
}

/// Converts a Unix timestamp (seconds) to its local calendar date.
pub fn date_from_unix(seconds: i64) -> CivilDate {
    crate::date::local_date_from_timestamp(seconds)
}

/// Returns the Unix timestamp (seconds) for the start of `date` in the local timezone.
pub fn unix_day_start(date: CivilDate) -> i64 {
    crate::date::local_day_start_timestamp(date)
}

/// Returns the current Unix timestamp in seconds.
pub fn now_unix_seconds() -> i64 {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    i64::try_from(secs).unwrap_or(i64::MAX)
}

/// Derives a task's completion date from its non-skipped stages.
///
/// Returns `Some(date)` corresponding to the latest `completed_at` timestamp
/// across all non-skipped stages, or `None` if no non-skipped stage has a
/// completion timestamp.
pub fn derive_completed_date(stages: &[TaskStage]) -> Option<CivilDate> {
    stages
        .iter()
        .filter(|stage| !stage.skipped)
        .filter_map(|stage| stage.completed_at)
        .max()
        .map(date_from_unix)
}

/// Validates a manual stage timeline update against domain invariants:
///
/// 1. Skipped stages cannot be edited.
/// 2. A completed stage must also have a start timestamp.
/// 3. `completed_at >= started_at` when both are present.
/// 4. No unfinished non-skipped predecessor exists when setting timestamps.
/// 5. A completed stage cannot be reopened while later stages have progress.
/// 6. Cross-stage monotonicity: `started_at >= prev_completed_at` and
///    `completed_at <= next_started_at`.
pub fn validate_stage_timeline(
    stages: &[TaskStage],
    stage: &TaskStage,
    input: &UpdateStage,
) -> Result<(), String> {
    if stage.skipped {
        return Err(format!("stage {} is skipped", stage.id.as_i64()));
    }
    if stage.stage_key == StageKey::Release
        && (input.started_at != stage.started_at || input.completed_at != stage.completed_at)
    {
        return Err("上线阶段时间仅可由里程碑上线或取消上线更新".into());
    }
    if input.completed_at.is_some() && input.started_at.is_none() {
        return Err("a completed stage requires a start time".into());
    }
    if let (Some(start), Some(end)) = (input.started_at, input.completed_at)
        && end < start
    {
        return Err("completion time cannot be earlier than start time".into());
    }
    let stage_key = stage.order_key();
    if input.started_at.is_some() || input.completed_at.is_some() {
        let has_unfinished_predecessor = stages.iter().any(|candidate| {
            candidate.order_key() < stage_key
                && !candidate.skipped
                && candidate.completed_at.is_none()
        });
        if has_unfinished_predecessor {
            return Err(format!(
                "stage {} has unfinished preceding stages",
                stage.id.as_i64()
            ));
        }
    }
    if stage.completed_at.is_some() && input.completed_at.is_none() {
        let has_later_progress = stages.iter().any(|candidate| {
            candidate.order_key() > stage_key
                && !candidate.skipped
                && (candidate.started_at.is_some() || candidate.completed_at.is_some())
        });
        if has_later_progress {
            return Err(format!(
                "stage {} cannot be reopened while later stages have progress; use rollback",
                stage.id.as_i64()
            ));
        }
    }
    if let Some(start) = input.started_at
        && let Some(prev_completed) = stages
            .iter()
            .filter(|candidate| candidate.order_key() < stage_key && !candidate.skipped)
            .filter_map(|candidate| candidate.completed_at)
            .max()
        && start < prev_completed
    {
        return Err("stage start time cannot precede previous stage completion".into());
    }
    if let Some(end) = input.completed_at
        && let Some(next_started) = stages
            .iter()
            .filter(|candidate| candidate.order_key() > stage_key && !candidate.skipped)
            .filter_map(|candidate| candidate.started_at)
            .min()
        && end > next_started
    {
        return Err("stage completion time cannot follow next stage start".into());
    }
    Ok(())
}

/// Unified high-level task lifecycle projection derived from pipeline stages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskLifecycle {
    /// No non-skipped stage has started yet.
    NotStarted,
    /// Actively executing a pre-release delivery stage (`Design`..`Uat`).
    ActiveStage(StageKey),
    /// Waiting in handoff gap before the next pre-release stage begins.
    WaitingForStage(StageKey),
    /// Explicitly blocked in a pre-release stage (`Design`..`Uat`).
    Blocked(StageKey),
    /// All pre-release stages are finished/skipped; waiting for milestone release.
    ReadyToShip,
    /// Terminal shipped/completed state.
    Shipped { completed_at: Option<CivilDate> },
}

impl Task {
    /// Returns the current stage: the first stage not yet completed or skipped.
    pub fn current_stage(&self) -> Option<&TaskStage> {
        self.stages
            .iter()
            .filter(|stage| !matches!(stage.state(), StageState::Done | StageState::Skipped))
            .min_by_key(|stage| stage.order_key())
    }

    /// Projects this task's stages into the unified [`TaskLifecycle`] state machine.
    pub fn lifecycle(&self) -> TaskLifecycle {
        if self.stages.is_empty() {
            return if self.status == crate::TaskStatus::Done {
                TaskLifecycle::Shipped {
                    completed_at: self.completed_at,
                }
            } else {
                TaskLifecycle::NotStarted
            };
        }
        if self.status == crate::TaskStatus::Done {
            return TaskLifecycle::Shipped {
                completed_at: self
                    .completed_at
                    .or_else(|| derive_completed_date(&self.stages)),
            };
        }
        let Some(stage) = self.current_stage() else {
            let any_completed = self
                .stages
                .iter()
                .any(|s| !s.skipped && s.completed_at.is_some());
            return if any_completed {
                TaskLifecycle::Shipped {
                    completed_at: self
                        .completed_at
                        .or_else(|| derive_completed_date(&self.stages)),
                }
            } else {
                TaskLifecycle::NotStarted
            };
        };
        if stage.stage_key == StageKey::Release {
            return TaskLifecycle::ReadyToShip;
        }
        match stage.state() {
            StageState::InProgress => TaskLifecycle::ActiveStage(stage.stage_key),
            StageState::Blocked => TaskLifecycle::Blocked(stage.stage_key),
            StageState::Waiting => TaskLifecycle::WaitingForStage(stage.stage_key),
            StageState::NotStarted => {
                if self.has_previous_done(stage) {
                    TaskLifecycle::WaitingForStage(stage.stage_key)
                } else {
                    TaskLifecycle::NotStarted
                }
            }
            StageState::Done | StageState::Skipped => TaskLifecycle::Shipped {
                completed_at: self
                    .completed_at
                    .or_else(|| derive_completed_date(&self.stages)),
            },
        }
    }

    /// Returns the next non-skipped stage after `current` in pipeline order.
    pub fn next_unskipped_stage(&self, current: &TaskStage) -> Option<&TaskStage> {
        let current_key = current.order_key();
        self.stages
            .iter()
            .filter(|candidate| candidate.order_key() > current_key && !candidate.skipped)
            .min_by_key(|candidate| candidate.order_key())
    }

    /// Returns the next stage after `stage` in pipeline order, skipping skipped stages.
    pub fn next_stage_after(&self, stage: &TaskStage) -> Option<&TaskStage> {
        self.next_unskipped_stage(stage)
    }

    /// Returns whether any earlier stage before `stage` is completed.
    pub fn has_previous_done(&self, stage: &TaskStage) -> bool {
        let key = stage.order_key();
        self.stages
            .iter()
            .any(|candidate| candidate.order_key() < key && candidate.state() == StageState::Done)
    }

    /// Returns `true` when all pre-release stages are finished/skipped and the task
    /// is sitting at the final `Release` stage waiting for its version to ship.
    pub fn is_ready_for_release(&self) -> bool {
        if self.status == crate::TaskStatus::Done || self.stages.is_empty() {
            return false;
        }
        self.current_stage()
            .is_some_and(|stage| stage.stage_key == StageKey::Release)
    }

    /// Returns `true` when the task is not yet `Done` and still has incomplete
    /// pre-release stages (or has no stage rows yet), matching the SQL
    /// `UNFINISHED_PRE_RELEASE_FILTER` in `flux_storage::project_repo`.
    pub fn has_unfinished_pre_release_stages(&self) -> bool {
        if self.status == crate::TaskStatus::Done {
            return false;
        }
        if self.stages.is_empty() {
            return true;
        }
        self.stages.iter().any(|stage| {
            stage.stage_key != StageKey::Release && !stage.skipped && stage.completed_at.is_none()
        })
    }

    /// Compact label describing the current stage/state for table cells,
    /// hover cards, and inspector headers (unified via [`TaskLifecycle`]).
    pub fn stage_display_label(&self) -> String {
        if self.stages.is_empty() {
            return self.status.label().to_string();
        }
        match self.lifecycle() {
            TaskLifecycle::NotStarted => "未开始".to_string(),
            TaskLifecycle::ActiveStage(key) => format!("{}中", key.label()),
            TaskLifecycle::WaitingForStage(key) => format!("等待{}", key.label()),
            TaskLifecycle::Blocked(key) => format!("阻塞 · {}", key.label()),
            TaskLifecycle::ReadyToShip => "待上线".to_string(),
            TaskLifecycle::Shipped { .. } => {
                let release_completed = self.stages.iter().any(|candidate| {
                    candidate.stage_key == StageKey::Release
                        && candidate.state() == StageState::Done
                });
                if release_completed {
                    "已上线".to_string()
                } else {
                    "已完成".to_string()
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ExpectedDeliveryStatus, StageId, StageKey, StageState, TaskMilestone, TaskStage,
        date_from_unix, unix_day_start,
    };
    use crate::{CivilDate, ProjectId, Task, TaskId, TaskPriority, TaskStatus, WorkCalendar};

    fn calendar() -> WorkCalendar {
        WorkCalendar::weekday_only()
    }

    fn project() -> ProjectId {
        ProjectId(1)
    }

    fn stage(id: i64, key: StageKey, sort_order: i64) -> TaskStage {
        TaskStage {
            id: StageId(id),
            task_id: TaskId(1),
            stage_key: key,
            sort_order,
            planned_end: None,
            ready_at: None,
            started_at: None,
            completed_at: None,
            skipped: false,
            blocked: false,
            wait_reason: None,
            note: None,
            assignees: Vec::new(),
        }
    }

    fn base_task(stages: Vec<TaskStage>, milestones: Vec<TaskMilestone>) -> Task {
        Task {
            id: TaskId(1),
            project_id: crate::ProjectId(1),
            title: "Task".into(),
            priority: TaskPriority::P1,
            assignees: Vec::new(),
            release_id: None,
            completed_at: None,
            schedule: crate::TaskSchedule::Scheduled {
                start_date: CivilDate::from_epoch_days(0),
                end_date: CivilDate::from_epoch_days(5),
            },
            status: TaskStatus::Pending,
            sort_order: 0,
            group_id: None,
            stages,
            milestones,
            description: String::new(),
            links: Vec::new(),
            links_raw_corrupted: None,
        }
    }

    #[test]
    fn stage_round_trip_and_order() {
        for key in StageKey::ALL {
            assert_eq!(StageKey::parse(key.as_str()), Some(key));
        }
        assert_eq!(StageKey::ALL[0], StageKey::Design);
        assert_eq!(StageKey::ALL[5], StageKey::Release);
    }

    #[test]
    fn stage_state_and_wait_days_derivation() {
        let cal = calendar();
        let pid = project();
        let mut s = stage(1, StageKey::Integration, 2);
        assert_eq!(s.state(), StageState::NotStarted);
        assert_eq!(
            s.wait_workdays(CivilDate::from_epoch_days(10), &cal, pid),
            0
        );

        s.ready_at = Some(unix_day_start(CivilDate::from_epoch_days(10)));
        assert_eq!(s.state(), StageState::Waiting);
        assert_eq!(
            s.wait_workdays(CivilDate::from_epoch_days(13), &cal, pid),
            3
        );

        s.started_at = Some(unix_day_start(CivilDate::from_epoch_days(12)));
        assert_eq!(s.state(), StageState::InProgress);
        // Ready on day 10, started on day 12: only day 11 was a waiting day.
        assert_eq!(
            s.wait_workdays(CivilDate::from_epoch_days(14), &cal, pid),
            1
        );
        assert_eq!(s.active_calendar_days(CivilDate::from_epoch_days(14)), 3);
        assert_eq!(
            s.active_workdays(CivilDate::from_epoch_days(14), &cal, pid),
            3
        );

        s.completed_at = Some(unix_day_start(CivilDate::from_epoch_days(15)));
        assert_eq!(s.state(), StageState::Done);
        // Completion day itself is included: days 12, 13, 14, 15.
        assert_eq!(s.active_calendar_days(CivilDate::from_epoch_days(20)), 4);
        assert_eq!(
            s.active_workdays(CivilDate::from_epoch_days(20), &cal, pid),
            4
        );

        // Starting on the day after ready means there was no waiting day at all.
        let mut adjacent = stage(2, StageKey::Integration, 3);
        adjacent.ready_at = Some(unix_day_start(CivilDate::from_epoch_days(10)));
        adjacent.started_at = Some(unix_day_start(CivilDate::from_epoch_days(11)));
        assert_eq!(
            adjacent.wait_workdays(CivilDate::from_epoch_days(14), &cal, pid),
            0
        );

        // 20_000 is Friday: spanning a weekend keeps the calendar span for
        // Gantt geometry while statistics exclude Saturday and Sunday.
        let friday = CivilDate::from_epoch_days(20_000);
        let monday = CivilDate::from_epoch_days(20_003);
        let mut weekend_work = stage(3, StageKey::Dev, 4);
        weekend_work.started_at = Some(unix_day_start(friday));
        weekend_work.completed_at = Some(unix_day_start(monday));
        assert_eq!(weekend_work.active_calendar_days(monday), 4);
        assert_eq!(weekend_work.active_workdays(monday, &cal, pid), 2);

        let mut weekend_wait = stage(4, StageKey::Integration, 5);
        weekend_wait.ready_at = Some(unix_day_start(friday));
        weekend_wait.started_at = Some(unix_day_start(monday));
        assert_eq!(weekend_wait.wait_calendar_days(monday), 2);
        assert_eq!(weekend_wait.wait_workdays(monday, &cal, pid), 0);
        assert_eq!(weekend_wait.wait_rest_days(monday, &cal, pid), 2);

        s.skipped = true;
        assert_eq!(s.state(), StageState::Skipped);
    }

    #[test]
    fn expected_delivery_status_handles_pending_near_overdue_and_completed() {
        let cal = calendar();
        let pid = project();
        let date = |offset: i64| CivilDate::from_epoch_days(20_000 + offset);
        let mut s = stage(1, StageKey::Dev, 1);
        assert_eq!(
            s.expected_delivery_status(date(0), 3, &cal, pid),
            ExpectedDeliveryStatus::NotSet
        );

        // 20_000 is Friday; date(10) is the Monday two weeks later.
        s.planned_end = Some(date(10));
        // date(0) Friday -> remaining workdays (Mon-Fri, Mon) = 6 > 3.
        assert_eq!(
            s.expected_delivery_status(date(0), 3, &cal, pid),
            ExpectedDeliveryStatus::Pending
        );
        // date(7) Friday -> remaining workdays (Mon) = 1 <= 3.
        assert_eq!(
            s.expected_delivery_status(date(7), 3, &cal, pid),
            ExpectedDeliveryStatus::NearDue
        );
        assert_eq!(
            s.expected_delivery_status(date(10), 3, &cal, pid),
            ExpectedDeliveryStatus::NearDue
        );
        assert_eq!(
            s.expected_delivery_status(date(11), 3, &cal, pid),
            ExpectedDeliveryStatus::Overdue
        );
        assert_eq!(s.delivery_remaining_workdays(date(7), &cal, pid), 1);
        assert_eq!(s.delivery_overdue_workdays(date(12), &cal, pid), 2);

        s.completed_at = Some(unix_day_start(date(10)));
        assert_eq!(
            s.expected_delivery_status(date(11), 3, &cal, pid),
            ExpectedDeliveryStatus::DoneOnTime
        );
        assert_eq!(s.delivery_completion_delta_workdays(&cal, pid), Some(0));
        s.completed_at = Some(unix_day_start(date(12)));
        assert_eq!(
            s.expected_delivery_status(date(12), 3, &cal, pid),
            ExpectedDeliveryStatus::DoneLate
        );
        assert_eq!(s.delivery_completion_delta_workdays(&cal, pid), Some(-2));

        s.skipped = true;
        assert_eq!(
            s.expected_delivery_status(date(12), 3, &cal, pid),
            ExpectedDeliveryStatus::Skipped
        );
    }

    #[test]
    fn calendar_holidays_and_overtime_flow_into_stage_statistics() {
        use crate::{CalendarEventRange, CalendarEventRole, OverrideEffect, WorkdayOverride};
        let calendar = WorkCalendar::new(
            vec![CalendarEventRange {
                subscription_id: "cn".into(),
                summary: "假期".into(),
                start: CivilDate::parse_iso("2026-12-21").unwrap_or(CivilDate::from_epoch_days(0)),
                end: CivilDate::parse_iso("2026-12-22").unwrap_or(CivilDate::from_epoch_days(0)),
                role: CalendarEventRole::Rest,
            }],
            vec![WorkdayOverride {
                id: 1,
                project_id: Some(ProjectId(1)),
                task_id: None,
                start: CivilDate::parse_iso("2026-12-26").unwrap_or(CivilDate::from_epoch_days(0)),
                end: CivilDate::parse_iso("2026-12-26").unwrap_or(CivilDate::from_epoch_days(0)),
                effect: OverrideEffect::Work,
                note: "周末加班".into(),
            }],
        );
        let pid = ProjectId(1);
        let mut s = stage(1, StageKey::Integration, 2);
        s.ready_at = Some(unix_day_start(
            CivilDate::parse_iso("2026-12-18").unwrap_or(CivilDate::from_epoch_days(0)),
        ));
        s.started_at = Some(unix_day_start(
            CivilDate::parse_iso("2026-12-23").unwrap_or(CivilDate::from_epoch_days(0)),
        ));
        s.completed_at = Some(unix_day_start(
            CivilDate::parse_iso("2026-12-26").unwrap_or(CivilDate::from_epoch_days(0)),
        ));
        let today = CivilDate::parse_iso("2026-12-18").unwrap_or(CivilDate::from_epoch_days(0));
        // Waiting: weekend (19-20) + holiday (21-22) = 4 calendar days, 0 workdays.
        assert_eq!(s.wait_calendar_days(today), 4);
        assert_eq!(s.wait_workdays(today, &calendar, pid), 0);
        assert_eq!(s.wait_rest_days(today, &calendar, pid), 4);
        // Active: 12-23, 12-24, 12-25 plus the declared Saturday overtime day.
        assert_eq!(s.active_workdays(today, &calendar, pid), 4);
        s.planned_end =
            Some(CivilDate::parse_iso("2026-12-24").unwrap_or(CivilDate::from_epoch_days(0)));
        assert_eq!(s.delivery_remaining_workdays(today, &calendar, pid), 2);
    }

    #[test]
    fn date_unix_helpers_round_trip() {
        let date = CivilDate::from_epoch_days(20_000);
        let ts = unix_day_start(date);
        assert_eq!(date_from_unix(ts), date);
        assert_eq!(date_from_unix(ts + 43_200), date);
    }

    #[test]
    fn current_stage_label_and_next_stage() {
        let mut design = stage(1, StageKey::Design, 0);
        design.completed_at = Some(unix_day_start(CivilDate::from_epoch_days(1)));
        let mut dev = stage(2, StageKey::Dev, 1);
        dev.started_at = Some(unix_day_start(CivilDate::from_epoch_days(1)));
        let integration = stage(3, StageKey::Integration, 2);
        let mut task = base_task(vec![design, dev.clone(), integration], Vec::new());

        assert_eq!(task.stage_display_label(), "开发中");
        assert_eq!(
            task.next_stage_after(&dev).map(|s| s.stage_key),
            Some(StageKey::Integration)
        );

        dev.completed_at = Some(unix_day_start(CivilDate::from_epoch_days(3)));
        let mut stages = task.stages.clone();
        stages[1] = dev;
        stages[2].ready_at = Some(unix_day_start(CivilDate::from_epoch_days(3)));
        task.stages = stages;
        assert_eq!(task.stage_display_label(), "等待联调");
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
        assert_eq!(task.stage_display_label(), "未开始");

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
        assert!(
            done.milestones
                .iter()
                .any(|milestone| milestone.key == super::MilestoneKey::Release)
        );
        done.stages.clear();
        assert_eq!(done.stage_display_label(), "未开始");
    }

    #[test]
    fn skipped_stage_statistics_are_zero_and_weekend_is_not_overdue() {
        let cal = calendar();
        let pid = project();
        let friday = CivilDate::from_epoch_days(20_000);
        let saturday = friday.add_days(1);
        let monday = friday.add_days(3);

        let mut skipped = stage(1, StageKey::Dev, 1);
        skipped.ready_at = Some(unix_day_start(friday));
        skipped.started_at = Some(unix_day_start(friday));
        skipped.completed_at = Some(unix_day_start(monday));
        skipped.skipped = true;
        assert_eq!(skipped.wait_calendar_days(monday), 0);
        assert_eq!(skipped.wait_workdays(monday, &cal, pid), 0);
        assert_eq!(skipped.active_calendar_days(monday), 0);
        assert_eq!(skipped.active_workdays(monday, &cal, pid), 0);

        let mut due = stage(2, StageKey::Integration, 2);
        due.planned_end = Some(friday);
        assert_eq!(
            due.expected_delivery_status(saturday, 3, &cal, pid),
            ExpectedDeliveryStatus::NearDue
        );
        assert_eq!(
            due.expected_delivery_status(monday, 3, &cal, pid),
            ExpectedDeliveryStatus::Overdue
        );
    }

    #[test]
    fn release_stage_never_counts_waiting_days() {
        let cal = calendar();
        let pid = project();
        let day1 = CivilDate::from_epoch_days(20_000);
        let day5 = day1.add_days(4);

        let mut release = stage(6, StageKey::Release, 5);
        release.ready_at = Some(unix_day_start(day1));
        assert_eq!(release.wait_calendar_days(day5), 0);
        assert_eq!(release.wait_workdays(day5, &cal, pid), 0);
        assert_eq!(release.wait_rest_days(day5, &cal, pid), 0);

        release.started_at = Some(unix_day_start(day5));
        release.completed_at = Some(unix_day_start(day5));
        assert_eq!(release.wait_calendar_days(day5), 0);
        assert_eq!(release.wait_workdays(day5, &cal, pid), 0);
        assert_eq!(release.wait_rest_days(day5, &cal, pid), 0);
    }
}
