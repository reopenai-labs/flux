use crate::SimpleDate;

/// Curated macOS-friendly accent palette for projects (RGB hex values).
pub const PROJECT_COLORS: [u32; 6] = [
    0x0025_63EB, // Blue
    0x0005_9669, // Emerald
    0x00D9_7706, // Amber
    0x00E1_1D48, // Rose
    0x007C_3AED, // Violet
    0x000D_9488, // Teal
];

/// Strongly typed identifier for a `Project`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ProjectId(pub i64);

impl ProjectId {
    /// Returns the underlying integer value.
    pub const fn as_i64(self) -> i64 {
        self.0
    }
}

/// Aggregated task statistics for a project displayed in the sidebar.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ProjectTaskSummary {
    pub total_tasks: usize,
    pub done_tasks: usize,
    pub open_p0_tasks: usize,
}

/// A user-managed project shown in the left sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    pub id: ProjectId,
    pub name: String,
    pub description: String,
    pub color_hex: u32,
    pub current_version: String,
    pub next_version: String,
    pub next_release_date: Option<SimpleDate>,
    pub sort_order: i64,
}

/// Payload for creating a new project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewProject {
    pub name: String,
    pub description: String,
    pub color_hex: u32,
    pub current_version: String,
    pub next_version: String,
    pub next_release_date: Option<SimpleDate>,
}

/// Payload for updating an existing project's metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateProject {
    pub name: String,
    pub description: String,
    pub color_hex: u32,
    pub current_version: String,
    pub next_version: String,
    pub next_release_date: Option<SimpleDate>,
}
