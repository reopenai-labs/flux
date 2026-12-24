use crate::CivilDate;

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
    pub task_space_url: String,
    pub sort_order: i64,
}

/// Payload for creating a new project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewProject {
    pub name: String,
    pub description: String,
    pub color_hex: u32,
    pub current_version: String,
}

/// Payload for updating an existing project's metadata.
///
/// `current_version` is a read-only derived field managed exclusively by
/// `project_releases` and is intentionally excluded from manual edits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateProject {
    pub name: String,
    pub description: String,
    pub color_hex: u32,
    pub task_space_url: String,
}

/// Active or archived state of a project member.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberStatus {
    Active,
    Departed,
}

impl MemberStatus {
    /// Canonical storage identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Departed => "departed",
        }
    }

    /// Parses a stored member status string.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "active" => Some(Self::Active),
            "departed" => Some(Self::Departed),
            _ => None,
        }
    }

    /// Human-readable Chinese label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Active => "在职",
            Self::Departed => "已离职",
        }
    }
}

/// A member in a project's assignee directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectMember {
    pub id: i64,
    pub project_id: ProjectId,
    pub name: String,
    pub status: MemberStatus,
}

/// Strongly typed identifier for a project release milestone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ProjectReleaseId(pub i64);

impl ProjectReleaseId {
    /// Returns the underlying integer value.
    pub const fn as_i64(self) -> i64 {
        self.0
    }
}

/// Maximum recommended character length of a release's optional notes.
pub const MAX_RELEASE_NOTES_CHARS: usize = 500;

/// A planned or released project version milestone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectRelease {
    pub id: ProjectReleaseId,
    pub project_id: ProjectId,
    pub version: String,
    pub release_date: Option<CivilDate>,
    pub released: bool,
    pub notes: String,
    /// Structured external links attached to this milestone.
    pub links: Vec<crate::TaskLink>,
    /// Preserved raw `links_json` when an existing row failed JSON parsing.
    pub links_raw_corrupted: Option<String>,
}

/// Selects the nearest unreleased version for sidebar/toolbar display.
///
/// Ordering: upcoming dated versions first (earliest date), then overdue dated
/// versions (earliest date), then undated versions by id.
pub fn upcoming_release(releases: &[ProjectRelease], today: CivilDate) -> Option<&ProjectRelease> {
    releases
        .iter()
        .filter(|release| {
            !release.released && release.release_date.is_some_and(|date| date >= today)
        })
        .min_by_key(|release| (release.release_date, release.id))
        .or_else(|| {
            releases
                .iter()
                .filter(|release| !release.released && release.release_date.is_some())
                .min_by_key(|release| (release.release_date, release.id))
        })
        .or_else(|| {
            releases
                .iter()
                .filter(|release| !release.released && release.release_date.is_none())
                .min_by_key(|release| release.id)
        })
}
