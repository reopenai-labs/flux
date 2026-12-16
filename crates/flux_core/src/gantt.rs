use crate::{ProjectId, SimpleDate, TaskMilestone, TaskStage};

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

/// Strongly typed identifier for a `GanttTask`.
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
            Self::Pending => "待处理",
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

/// Parses a comma/ideographic-comma/semicolon-separated assignee string into a clean, deduplicated list.
pub fn parse_assignees(raw: &str) -> Vec<String> {
    let mut result: Vec<String> = Vec::new();
    for part in raw.split([',', '，', '、', ';', '；']) {
        let trimmed = part.trim();
        if !trimmed.is_empty()
            && !result
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(trimmed))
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

/// A scheduled task bar displayed on a project's Gantt chart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GanttTask {
    pub id: TaskId,
    pub project_id: ProjectId,
    pub title: String,
    pub priority: TaskPriority,
    pub assignees: Vec<String>,
    pub dependencies: Vec<String>,
    pub expected_launch_date: Option<SimpleDate>,
    pub start_date: SimpleDate,
    pub test_submit_date: Option<SimpleDate>,
    pub end_date: SimpleDate,
    pub status: TaskStatus,
    pub sort_order: i64,
    pub group_id: Option<TaskGroupId>,
    /// Delivery pipeline stages ordered by `sort_order`.
    pub stages: Vec<TaskStage>,
    /// Planned/actual milestone dates for this task.
    pub milestones: Vec<TaskMilestone>,
}

impl GanttTask {
    /// Inclusive duration in effective workdays, resolved through the shared
    /// [`crate::WorkCalendar`] (weekends, holidays and declared overtime days).
    ///
    /// Both `start_date` and `end_date` are included, so a task starting and
    /// ending on the same workday spans one workday.
    pub fn duration_workdays(&self, calendar: &crate::WorkCalendar) -> i64 {
        let end = self.end_date.max(self.start_date);
        let scope = crate::WorkScope::task(self.project_id, self.id);
        calendar.workdays_inclusive(self.start_date, end, scope)
    }

    /// Returns `true` when the scheduled end date exceeds the expected launch date.
    pub fn is_launch_at_risk(&self) -> bool {
        self.expected_launch_date
            .is_some_and(|launch| self.end_date > launch && self.status != TaskStatus::Done)
    }
}

/// Payload for creating a new Gantt task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTask {
    pub project_id: ProjectId,
    pub title: String,
    pub priority: TaskPriority,
    pub assignees: Vec<String>,
    pub dependencies: Vec<String>,
    pub expected_launch_date: Option<SimpleDate>,
    pub start_date: SimpleDate,
    pub test_submit_date: Option<SimpleDate>,
    pub end_date: SimpleDate,
    pub status: TaskStatus,
}

/// Payload for updating an existing Gantt task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateTask {
    pub title: String,
    pub priority: TaskPriority,
    pub assignees: Vec<String>,
    pub dependencies: Vec<String>,
    pub expected_launch_date: Option<SimpleDate>,
    pub start_date: SimpleDate,
    pub test_submit_date: Option<SimpleDate>,
    pub end_date: SimpleDate,
    pub status: TaskStatus,
}

#[cfg(test)]
mod tests {
    use super::{TaskPriority, TaskStatus, format_assignees, parse_assignees};

    #[test]
    fn parse_and_format_multiple_assignees() {
        let parsed = parse_assignees("张三, 李四、王五，张三 ; Alice, alice ");
        assert_eq!(parsed, vec!["张三", "李四", "王五", "Alice"]);
        assert_eq!(format_assignees(&parsed), "张三、李四、王五、Alice");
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
}
