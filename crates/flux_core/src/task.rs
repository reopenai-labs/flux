use crate::{
    CivilDate, ProjectId, ProjectRelease, ProjectReleaseId, StageId, TaskMilestone, TaskStage,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Strongly typed identifier for a `TaskGroup`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TaskGroupId(pub i64);

impl TaskGroupId {
    /// Returns the underlying integer value.
    pub const fn as_i64(self) -> i64 {
        self.0
    }
}

/// Curated harmonious palette for task groups (RGB hex values).
pub const GROUP_COLORS: [u32; 8] = [
    0x0063_66F1, // Indigo
    0x000D_9488, // Teal
    0x00D9_7706, // Amber
    0x00E1_1D48, // Rose
    0x007C_3AED, // Violet
    0x0002_84C7, // Sky
    0x0005_9669, // Emerald
    0x00EA_580C, // Orange
];

/// A visual grouping of related Gantt tasks (e.g., Web/App/Backend tasks for one feature).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskGroup {
    pub id: TaskGroupId,
    pub project_id: ProjectId,
    pub name: String,
    pub color_hex: u32,
}

/// Strongly typed identifier for a `Task`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TaskId(pub i64);

impl TaskId {
    /// Returns the underlying integer value.
    pub const fn as_i64(self) -> i64 {
        self.0
    }
}

/// Task priority level (`P0` highest .. `P2` normal).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TaskPriority {
    P0,
    #[default]
    P1,
    P2,
}

impl TaskPriority {
    /// All priorities in display order.
    pub const ALL: [Self; 3] = [Self::P0, Self::P1, Self::P2];

    /// Canonical storage and display code.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::P0 => "P0",
            Self::P1 => "P1",
            Self::P2 => "P2",
        }
    }

    /// Parses a stored priority string.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "P0" | "p0" => Some(Self::P0),
            "P1" | "p1" => Some(Self::P1),
            "P2" | "p2" => Some(Self::P2),
            _ => None,
        }
    }

    /// Semantic badge color (RGB hex).
    pub const fn color_hex(self) -> u32 {
        match self {
            Self::P0 => 0x00DC_2626, // Red
            Self::P1 => 0x00D9_7706, // Amber
            Self::P2 => 0x0064_748B, // Slate
        }
    }
}

/// Workflow status of a Gantt task.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TaskStatus {
    #[default]
    Pending,
    InProgress,
    Testing,
    Uat,
    Done,
}

impl TaskStatus {
    /// All workflow statuses in lifecycle order.
    pub const ALL: [Self; 5] = [
        Self::Pending,
        Self::InProgress,
        Self::Testing,
        Self::Uat,
        Self::Done,
    ];

    /// Canonical storage identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::InProgress => "in_progress",
            Self::Testing => "testing",
            Self::Uat => "uat",
            Self::Done => "done",
        }
    }

    /// Parses a stored status string.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "pending" => Some(Self::Pending),
            "in_progress" => Some(Self::InProgress),
            "testing" => Some(Self::Testing),
            "uat" => Some(Self::Uat),
            "done" => Some(Self::Done),
            _ => None,
        }
    }

    /// Human-readable Chinese label for UI display.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Pending => "未开始",
            Self::InProgress => "开发中",
            Self::Testing => "测试中",
            Self::Uat => "UAT",
            Self::Done => "已完成",
        }
    }

    /// Semantic accent color (RGB hex).
    pub const fn color_hex(self) -> u32 {
        match self {
            Self::Pending => 0x0064_748B,    // Slate
            Self::InProgress => 0x0025_63EB, // Blue
            Self::Testing => 0x007C_3AED,    // Violet
            Self::Uat => 0x00D9_7706,        // Amber
            Self::Done => 0x0005_9669,       // Emerald
        }
    }

    /// Visual progress fill percentage corresponding to the workflow stage.
    pub const fn progress_percent(self) -> u8 {
        match self {
            Self::Pending => 0,
            Self::InProgress => 40,
            Self::Testing => 70,
            Self::Uat => 90,
            Self::Done => 100,
        }
    }
}

/// Unicode case-insensitive member name comparison after trimming surrounding whitespace.
pub fn member_name_eq(left: &str, right: &str) -> bool {
    let left = left.trim();
    let right = right.trim();
    if left.is_ascii() && right.is_ascii() {
        left.eq_ignore_ascii_case(right)
    } else {
        left.to_lowercase() == right.to_lowercase()
    }
}

/// Parses a comma/ideographic-comma/semicolon-separated assignee string into a clean, deduplicated list.
pub fn parse_assignees(raw: &str) -> Vec<String> {
    let mut result: Vec<String> = Vec::new();
    for part in raw.split([',', '，', '、', ';', '；']) {
        let trimmed = part.trim();
        if !trimmed.is_empty()
            && !result
                .iter()
                .any(|existing| member_name_eq(existing, trimmed))
        {
            result.push(trimmed.to_string());
        }
    }
    result
}

/// Formats a list of assignees for compact display.
pub fn format_assignees(assignees: &[String]) -> String {
    assignees.join("、")
}

/// Trims and case-insensitively deduplicates an assignee list while preserving order.
pub fn normalize_assignees(items: &[String]) -> Vec<String> {
    let mut result: Vec<String> = Vec::new();
    for item in items {
        let trimmed = item.trim();
        if !trimmed.is_empty()
            && !result
                .iter()
                .any(|existing| member_name_eq(existing, trimmed))
        {
            result.push(trimmed.to_string());
        }
    }
    result
}

/// Maximum number of external links attached to one task.
pub const MAX_TASK_LINKS: usize = 20;

/// Maximum accepted length (in bytes) of one external URL.
pub const MAX_EXTERNAL_URL_LEN: usize = 2048;

/// Validation failure for an externally opened URL.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum UrlError {
    /// The URL is empty after trimming.
    #[error("链接不能为空")]
    Empty,
    /// The scheme is not `http` or `https`.
    #[error("仅支持 http:// 或 https:// 链接")]
    InvalidScheme,
    /// The URL has no usable host.
    #[error("链接缺少有效域名")]
    MissingHost,
    /// The URL contains whitespace or control characters.
    #[error("链接包含非法空白或控制字符")]
    IllegalCharacter,
    /// The URL exceeds the maximum accepted length.
    #[error("链接长度超出上限")]
    TooLong,
}

/// Validates and trims an external URL that may be opened in the system browser.
pub fn validate_external_url(raw: &str) -> Result<String, UrlError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(UrlError::Empty);
    }
    if trimmed.len() > MAX_EXTERNAL_URL_LEN {
        return Err(UrlError::TooLong);
    }
    if trimmed
        .chars()
        .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return Err(UrlError::IllegalCharacter);
    }
    let lower = trimmed.to_ascii_lowercase();
    let rest = if lower.starts_with("http://") {
        &trimmed[7..]
    } else if lower.starts_with("https://") {
        &trimmed[8..]
    } else {
        return Err(UrlError::InvalidScheme);
    };
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() {
        return Err(UrlError::MissingHost);
    }
    let host_port = authority.rsplit('@').next().unwrap_or("");
    if let Some(stripped) = host_port.strip_prefix('[') {
        let Some((ipv6, trailing)) = stripped.split_once(']') else {
            return Err(UrlError::MissingHost);
        };
        if ipv6.is_empty()
            || !ipv6
                .chars()
                .all(|ch| ch.is_ascii_hexdigit() || ch == ':' || ch == '.')
            || !ipv6.contains(':')
        {
            return Err(UrlError::MissingHost);
        }
        if !trailing.is_empty() {
            let Some(port) = trailing.strip_prefix(':') else {
                return Err(UrlError::MissingHost);
            };
            validate_url_port(port)?;
        }
    } else {
        let (host_name, port) = match host_port.split_once(':') {
            Some((name, port)) => (name, Some(port)),
            None => (host_port, None),
        };
        if !is_valid_url_host(host_name) {
            return Err(UrlError::MissingHost);
        }
        if let Some(port) = port {
            validate_url_port(port)?;
        }
    }
    Ok(trimmed.to_string())
}

fn is_valid_url_host(host: &str) -> bool {
    if host.is_empty() || host.starts_with('.') || host.ends_with('.') || host.contains("..") {
        return false;
    }
    host.split('.').all(|label| {
        !label.is_empty()
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    })
}

fn validate_url_port(port: &str) -> Result<(), UrlError> {
    if port.is_empty() || !port.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(UrlError::MissingHost);
    }
    let parsed = port.parse::<u16>().map_err(|_| UrlError::MissingHost)?;
    if parsed == 0 {
        return Err(UrlError::MissingHost);
    }
    Ok(())
}

/// Initial offset basis for streaming 64-bit FNV-1a hashing.
pub const FNV1A_64_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;

/// Feeds additional bytes into an in-progress 64-bit FNV-1a hash.
pub fn fnv1a_64_feed(mut hash: u64, bytes: &[u8]) -> u64 {
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Deterministic 64-bit FNV-1a hash used for optimistic checklist CAS checks.
pub fn fnv1a_64(bytes: &[u8]) -> u64 {
    fnv1a_64_feed(FNV1A_64_OFFSET_BASIS, bytes)
}

/// An external document link attached to a task (Jira, PRD, etc.).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskLink {
    pub title: String,
    pub url: String,
}

impl TaskLink {
    /// Returns the display title, falling back to a URL-derived short name.
    pub fn display_title(&self) -> String {
        let trimmed = self.title.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
        derive_link_title(&self.url)
    }
}

/// Derives a compact title from a URL (last non-empty path segment or host).
pub fn derive_link_title(raw: &str) -> String {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    let rest = if lower.starts_with("https://") {
        &trimmed[8..]
    } else if lower.starts_with("http://") {
        &trimmed[7..]
    } else {
        trimmed
    };
    let without_fragment = rest.split(['?', '#']).next().unwrap_or(rest);
    let (host, path) = without_fragment
        .split_once('/')
        .map_or((without_fragment, ""), |(h, p)| (h, p));
    if let Some(segment) = path
        .trim_end_matches('/')
        .rsplit('/')
        .find(|segment| !segment.is_empty())
    {
        return segment.to_string();
    }
    host.rsplit('@')
        .next()
        .unwrap_or(host)
        .split(':')
        .next()
        .unwrap_or(host)
        .to_string()
}

/// Scheduling state of a task: either unscheduled in the Backlog (需求池)
/// or scheduled with an inclusive `[start_date, end_date]` range on the Gantt chart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TaskSchedule {
    /// Unscheduled task residing in the project's Backlog (需求池).
    Backlog,
    /// Scheduled task placed on the Gantt timeline.
    Scheduled {
        start_date: CivilDate,
        end_date: CivilDate,
    },
}

impl TaskSchedule {
    /// Returns `true` when the task is in the Backlog (no start/end dates).
    pub const fn is_backlog(self) -> bool {
        matches!(self, Self::Backlog)
    }

    /// Returns `true` when the task has scheduled start/end dates.
    pub const fn is_scheduled(self) -> bool {
        matches!(self, Self::Scheduled { .. })
    }

    /// Returns the inclusive `(start_date, end_date)` pair when scheduled.
    pub const fn dates(self) -> Option<(CivilDate, CivilDate)> {
        match self {
            Self::Backlog => None,
            Self::Scheduled {
                start_date,
                end_date,
            } => Some((start_date, end_date)),
        }
    }

    /// Returns the scheduled start date, if any.
    pub const fn start_date(self) -> Option<CivilDate> {
        match self {
            Self::Backlog => None,
            Self::Scheduled { start_date, .. } => Some(start_date),
        }
    }

    /// Returns the scheduled end date, if any.
    pub const fn end_date(self) -> Option<CivilDate> {
        match self {
            Self::Backlog => None,
            Self::Scheduled { end_date, .. } => Some(end_date),
        }
    }
}

/// Field-level patch for an existing task, used by the serialized task write queue.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct TaskPatch {
    pub title: Option<String>,
    pub priority: Option<TaskPriority>,
    pub assignees: Option<Vec<String>>,
    pub release_id: Option<Option<ProjectReleaseId>>,
    /// Atomic transition between `Backlog` and `Scheduled { start_date, end_date }`.
    pub schedule: Option<TaskSchedule>,
    pub start_date: Option<CivilDate>,
    pub end_date: Option<CivilDate>,
    pub description: Option<String>,
    pub links: Option<Vec<TaskLink>>,
}

/// Compact snapshot of task fields affected by batch edits and schedule shifts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskFieldSlice {
    pub task_id: TaskId,
    pub priority: TaskPriority,
    pub assignees: Vec<String>,
    pub schedule: TaskSchedule,
    pub release_id: Option<ProjectReleaseId>,
    pub stage_planned_ends: Vec<(StageId, Option<CivilDate>)>,
}

impl TaskFieldSlice {
    /// Captures the batch-undoable fields of `task`.
    pub fn from_task(task: &Task) -> Self {
        Self {
            task_id: task.id,
            priority: task.priority,
            assignees: task.assignees.clone(),
            schedule: task.schedule,
            release_id: task.release_id,
            stage_planned_ends: task
                .stages
                .iter()
                .filter(|stage| !stage.skipped)
                .map(|stage| (stage.id, stage.planned_end))
                .collect(),
        }
    }
}

/// A task belonging to a project (either scheduled on the Gantt chart or in the Backlog).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub id: TaskId,
    pub project_id: ProjectId,
    pub title: String,
    pub priority: TaskPriority,
    pub assignees: Vec<String>,
    /// Assigned project release version (`None` means unassigned).
    pub release_id: Option<ProjectReleaseId>,
    /// Calendar date when the task entered `TaskStatus::Done` (cleared if reopened).
    pub completed_at: Option<CivilDate>,
    /// Scheduling state (`Backlog` or `Scheduled { start_date, end_date }`).
    pub schedule: TaskSchedule,
    pub status: TaskStatus,
    pub sort_order: i64,
    pub group_id: Option<TaskGroupId>,
    /// Delivery pipeline stages ordered by `sort_order`.
    pub stages: Vec<TaskStage>,
    /// Planned/actual milestone dates for this task.
    pub milestones: Vec<TaskMilestone>,
    /// Markdown description/notes for the task.
    pub description: String,
    /// External document links attached to the task.
    pub links: Vec<TaskLink>,
    /// Preserves malformed raw `links_json` so the UI can show a read-only error state.
    pub links_raw_corrupted: Option<String>,
}

impl Task {
    /// Returns `true` when this task has unscheduled (`Backlog`) dates.
    pub const fn is_backlog(&self) -> bool {
        self.schedule.is_backlog()
    }

    /// Returns `true` when this task belongs to the Planning Backlog (规划事项).
    ///
    /// Single source of truth: delegates directly to [`Self::is_backlog`] (`schedule.is_backlog()`).
    pub const fn is_in_backlog(&self) -> bool {
        self.is_backlog()
    }

    /// Returns `true` when this task is scheduled on the Gantt chart.
    pub const fn is_scheduled(&self) -> bool {
        self.schedule.is_scheduled()
    }

    /// Returns `(start_date, end_date)` if this task is scheduled.
    pub const fn scheduled_dates(&self) -> Option<(CivilDate, CivilDate)> {
        self.schedule.dates()
    }

    /// Returns the scheduled start date, if any.
    pub const fn start_date(&self) -> Option<CivilDate> {
        self.schedule.start_date()
    }

    /// Returns the scheduled end date, if any.
    pub const fn end_date(&self) -> Option<CivilDate> {
        self.schedule.end_date()
    }

    /// Inclusive duration in effective workdays, resolved through the shared
    /// [`crate::WorkCalendar`] (weekends, holidays and declared overtime days).
    ///
    /// Returns `0` for unscheduled backlog tasks.
    pub fn duration_workdays(&self, calendar: &crate::WorkCalendar) -> i64 {
        let Some((start, end)) = self.schedule.dates() else {
            return 0;
        };
        let end = end.max(start);
        let scope = crate::WorkScope::task(self.project_id, self.id);
        calendar.workdays_inclusive(start, end, scope)
    }

    /// Returns the number of calendar days by which an unfinished scheduled task's
    /// schedule exceeds its assigned release date, or `None` when on time / done / undated / backlog.
    pub fn release_overdue_days(&self, release_date: Option<CivilDate>) -> Option<i64> {
        if self.status == TaskStatus::Done {
            return None;
        }
        let (_, end_date) = self.schedule.dates()?;
        let date = release_date?;
        let overdue = date.days_between(end_date);
        (overdue > 0).then_some(overdue)
    }

    /// Returns `true` when an unfinished task's scheduled end exceeds its release date.
    pub fn is_release_overdue(&self, release_date: Option<CivilDate>) -> bool {
        self.release_overdue_days(release_date).is_some()
    }

    /// Classifies this task into `Active`, `CoolingOff` (7 days), or `Historical`.
    pub fn lifecycle_tier(
        &self,
        releases: &[ProjectRelease],
        today: CivilDate,
    ) -> TaskLifecycleTier {
        if self.status != TaskStatus::Done {
            return TaskLifecycleTier::Active;
        }
        if self.release_id.is_some_and(|rid| {
            releases
                .iter()
                .any(|release| release.id == rid && release.released)
        }) {
            return TaskLifecycleTier::Historical;
        }
        let Some(completed) = self.completed_at.or_else(|| self.schedule.end_date()) else {
            return TaskLifecycleTier::Historical;
        };
        if completed.days_between(today) >= COOLING_OFF_DAYS {
            TaskLifecycleTier::Historical
        } else {
            TaskLifecycleTier::CoolingOff
        }
    }
}

/// Number of calendar days a completed task stays in the active workspace
/// (cooling off) before settling into the historical layer.
pub const COOLING_OFF_DAYS: i64 = 7;

/// Three-tier task lifecycle layer driving viewport-based timeline history evolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskLifecycleTier {
    /// Unfinished task (always stays in the active workspace).
    Active,
    /// Completed within the last 7 days and not bound to a published release.
    CoolingOff,
    /// Completed at least 7 days ago or bound to a published release.
    Historical,
}

/// Computes the collective lifecycle tier of a [`TaskGroup`] from its member tasks:
/// - Any `Active` member keeps the whole group in `Active`.
/// - Otherwise any `CoolingOff` member keeps the whole group in `CoolingOff`.
/// - Only when all members are `Historical` does the group settle into `Historical`.
pub fn group_lifecycle_tier(
    tasks: &[&Task],
    releases: &[ProjectRelease],
    today: CivilDate,
) -> TaskLifecycleTier {
    let mut has_cooling_off = false;
    for task in tasks {
        match task.lifecycle_tier(releases, today) {
            TaskLifecycleTier::Active => return TaskLifecycleTier::Active,
            TaskLifecycleTier::CoolingOff => has_cooling_off = true,
            TaskLifecycleTier::Historical => {}
        }
    }
    if has_cooling_off {
        TaskLifecycleTier::CoolingOff
    } else {
        TaskLifecycleTier::Historical
    }
}

/// Payload for creating a new scheduled Gantt task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTask {
    pub project_id: ProjectId,
    pub title: String,
    pub priority: TaskPriority,
    pub assignees: Vec<String>,
    pub release_id: Option<ProjectReleaseId>,
    pub start_date: CivilDate,
    pub end_date: CivilDate,
    pub status: TaskStatus,
}

/// Payload for creating an unscheduled Backlog (需求池) task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewBacklogTask {
    pub project_id: ProjectId,
    pub title: String,
    pub priority: TaskPriority,
    pub assignees: Vec<String>,
    pub release_id: Option<ProjectReleaseId>,
}

#[cfg(test)]
mod tests {
    use super::{
        TaskPriority, TaskStatus, UrlError, derive_link_title, fnv1a_64, format_assignees,
        normalize_assignees, parse_assignees, validate_external_url,
    };

    #[test]
    fn parse_and_format_multiple_assignees() {
        let parsed = parse_assignees("张三, 李四、王五，张三 ; Alice, alice ");
        assert_eq!(parsed, vec!["张三", "李四", "王五", "Alice"]);
        assert_eq!(format_assignees(&parsed), "张三、李四、王五、Alice");
    }

    #[test]
    fn normalize_assignees_trims_and_dedupes() {
        let names = vec![
            " 张三 ".to_string(),
            "Alice".to_string(),
            "alice".to_string(),
            String::new(),
            "李四".to_string(),
        ];
        assert_eq!(normalize_assignees(&names), vec!["张三", "Alice", "李四"]);
    }

    #[test]
    fn external_url_validation_rejects_unsafe_inputs() {
        assert_eq!(
            validate_external_url("  https://example.com/browse/PROJ-1  "),
            Ok("https://example.com/browse/PROJ-1".to_string())
        );
        assert_eq!(
            validate_external_url("HTTP://Example.com"),
            Ok("HTTP://Example.com".to_string())
        );
        assert_eq!(validate_external_url(""), Err(UrlError::Empty));
        assert_eq!(
            validate_external_url("javascript:alert(1)"),
            Err(UrlError::InvalidScheme)
        );
        assert_eq!(
            validate_external_url("file:///etc/passwd"),
            Err(UrlError::InvalidScheme)
        );
        assert_eq!(
            validate_external_url("https://"),
            Err(UrlError::MissingHost)
        );
        assert_eq!(
            validate_external_url("https://exa mple.com"),
            Err(UrlError::IllegalCharacter)
        );
        assert_eq!(
            validate_external_url("https://exa\nmple.com"),
            Err(UrlError::IllegalCharacter)
        );
        assert_eq!(
            validate_external_url("https://example.com/\n"),
            Ok("https://example.com/".to_string())
        );
        assert_eq!(
            validate_external_url(&format!("https://example.com/{}", "a".repeat(2048))),
            Err(UrlError::TooLong)
        );
        assert_eq!(
            validate_external_url("https://example.com:8443/browse/PROJ-1"),
            Ok("https://example.com:8443/browse/PROJ-1".to_string())
        );
        assert_eq!(
            validate_external_url("http://127.0.0.1:8080/issues"),
            Ok("http://127.0.0.1:8080/issues".to_string())
        );
        assert_eq!(
            validate_external_url("http://[::1]:3000/test"),
            Ok("http://[::1]:3000/test".to_string())
        );
        assert_eq!(
            validate_external_url("https://..."),
            Err(UrlError::MissingHost)
        );
        assert_eq!(
            validate_external_url("https://.example.com"),
            Err(UrlError::MissingHost)
        );
        assert_eq!(
            validate_external_url("https://example..com"),
            Err(UrlError::MissingHost)
        );
        assert_eq!(
            validate_external_url("https://example.com:notaport"),
            Err(UrlError::MissingHost)
        );
        assert_eq!(
            validate_external_url("https://example.com:0"),
            Err(UrlError::MissingHost)
        );
        assert_eq!(
            validate_external_url("https://example.com:70000"),
            Err(UrlError::MissingHost)
        );
        assert_eq!(
            validate_external_url("https://a<script>b"),
            Err(UrlError::MissingHost)
        );
        assert_eq!(
            validate_external_url("http://[::1"),
            Err(UrlError::MissingHost)
        );
        assert_eq!(
            derive_link_title("https://jira.example.com/browse/PROJ-1234?filter=1"),
            "PROJ-1234"
        );
        assert_eq!(
            derive_link_title("https://jira.example.com/"),
            "jira.example.com"
        );
    }

    #[test]
    fn fnv1a_64_is_stable() {
        assert_eq!(fnv1a_64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a_64(b"a"), 0xaf63_dc4c_8601_ec8c);
    }

    #[test]
    fn round_trip_priority_and_status() {
        for priority in TaskPriority::ALL {
            assert_eq!(TaskPriority::parse(priority.as_str()), Some(priority));
        }
        for status in TaskStatus::ALL {
            assert_eq!(TaskStatus::parse(status.as_str()), Some(status));
        }
    }

    #[test]
    fn lifecycle_tier_and_group_rules_match_prd_truth_table() {
        use super::{
            CivilDate, ProjectId, ProjectRelease, ProjectReleaseId, Task, TaskId,
            TaskLifecycleTier, group_lifecycle_tier,
        };

        let today = CivilDate::from_epoch_days(20_100);
        let make =
            |id: i64, status: TaskStatus, completed_at: Option<CivilDate>, rid: Option<i64>| Task {
                id: TaskId(id),
                project_id: ProjectId(1),
                title: format!("T{id}"),
                priority: TaskPriority::P1,
                assignees: Vec::new(),
                release_id: rid.map(ProjectReleaseId),
                completed_at,
                schedule: crate::TaskSchedule::Scheduled {
                    start_date: today.add_days(-10),
                    end_date: today.add_days(-2),
                },
                status,
                sort_order: id,
                group_id: None,
                stages: Vec::new(),
                milestones: Vec::new(),
                description: String::new(),
                links: Vec::new(),
                links_raw_corrupted: None,
            };
        let releases = vec![
            ProjectRelease {
                id: ProjectReleaseId(1),
                project_id: ProjectId(1),
                version: "v1.0".into(),
                release_date: Some(today.add_days(-1)),
                released: true,
                notes: String::new(),
                links: Vec::new(),
                links_raw_corrupted: None,
            },
            ProjectRelease {
                id: ProjectReleaseId(2),
                project_id: ProjectId(1),
                version: "v1.1".into(),
                release_date: Some(today.add_days(5)),
                released: false,
                notes: String::new(),
                links: Vec::new(),
                links_raw_corrupted: None,
            },
        ];

        let active = make(1, TaskStatus::InProgress, None, Some(2));
        let cooling = make(2, TaskStatus::Done, Some(today.add_days(-3)), Some(2));
        let old_done = make(3, TaskStatus::Done, Some(today.add_days(-7)), Some(2));
        let shipped = make(4, TaskStatus::Done, Some(today), Some(1));

        assert_eq!(
            active.lifecycle_tier(&releases, today),
            TaskLifecycleTier::Active
        );
        assert_eq!(
            cooling.lifecycle_tier(&releases, today),
            TaskLifecycleTier::CoolingOff
        );
        assert_eq!(
            old_done.lifecycle_tier(&releases, today),
            TaskLifecycleTier::Historical
        );
        assert_eq!(
            shipped.lifecycle_tier(&releases, today),
            TaskLifecycleTier::Historical
        );

        // Group rules: any Active -> Active; all Done + any CoolingOff -> CoolingOff; all Historical -> Historical.
        assert_eq!(
            group_lifecycle_tier(&[&active, &old_done], &releases, today),
            TaskLifecycleTier::Active
        );
        assert_eq!(
            group_lifecycle_tier(&[&cooling, &old_done], &releases, today),
            TaskLifecycleTier::CoolingOff
        );
        assert_eq!(
            group_lifecycle_tier(&[&old_done, &shipped], &releases, today),
            TaskLifecycleTier::Historical
        );
    }
}
