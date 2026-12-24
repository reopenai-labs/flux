use std::cell::Cell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::Arc;

use flux_config::{AppConfig, AppState};
use flux_core::{
    AppPaths, CivilDate, NewTask, Project, ProjectId, ProjectMember, ProjectRelease,
    ProjectReleaseId, ProjectTaskSummary, StageAction, StageId, StageKey, Task, TaskGroup,
    TaskGroupId, TaskId, TaskPriority, TaskStatus, UpdateStage, UpdateStagePlan, UpdateStageWait,
    WorkCalendar, WorkdayOverride,
};
use flux_storage::{CalendarRepository, CalendarSyncState, ProjectRepository, TaskRepository};
use gpui::{
    App, Context, Entity, FocusHandle, Pixels, Point, ScrollHandle, SharedString, Subscription,
    Window,
};

use crate::gantt::HoverCardView;
use crate::gantt::ProgressBucket;
use crate::multiline_input::MultilineInput;
use crate::settings::SettingsTab;
use crate::settings::SettingsView;
use crate::sidebar::SidebarView;
use crate::text_input::TextInput;

/// Default widths (in logical px) for the 8 Gantt table columns:
/// `[任务名称, 优先级, 负责人, 当前阶段, 预计上线, 开始日期, 结束日期, 备注]`.
pub(crate) const DEFAULT_COL_WIDTHS: [f32; 8] =
    [120.0, 72.0, 120.0, 124.0, 112.0, 108.0, 108.0, 120.0];

/// Minimum allowed width (in logical px) for each column when dragging dividers.
pub(crate) const MIN_COL_WIDTHS: [f32; 8] = [96.0, 56.0, 76.0, 112.0, 96.0, 96.0, 96.0, 76.0];

/// Default visibility for the 8 Gantt table columns (`备注` hidden by default).
pub(crate) const DEFAULT_COL_VISIBLE: [bool; 8] = [true, true, true, true, true, true, true, false];

/// Default display order for the 8 Gantt table columns.
pub(crate) const DEFAULT_COL_ORDER: [usize; 8] = [0, 1, 2, 3, 4, 5, 6, 7];

/// Index of the retired `备注` column slot kept only for `state.json`
/// array-length backwards compatibility; always hidden in the table.
pub(crate) const REMARKS_COL_INDEX: usize = 7;

fn sanitize_col_order(raw: Option<[usize; 8]>) -> [usize; 8] {
    let Some(order) = raw else {
        return DEFAULT_COL_ORDER;
    };
    let mut seen = [false; 8];
    for &idx in &order {
        if idx >= 8 || seen[idx] {
            return DEFAULT_COL_ORDER;
        }
        seen[idx] = true;
    }
    order
}

/// Feature switch controlling whether the left project sidebar can be resized by dragging.
pub(crate) const SIDEBAR_RESIZABLE: bool = true;

/// Maximum allowed width (in logical px) for table columns.
pub(crate) const MAX_COL_WIDTH: f32 = 420.0;

/// Maximum allowed width (in logical px) for the task title column (index 0).
pub(crate) const MAX_TITLE_COL_WIDTH: f32 = 480.0;

const DEFAULT_SIDEBAR_WIDTH: f32 = 256.0;
const MIN_SIDEBAR_WIDTH: f32 = DEFAULT_SIDEBAR_WIDTH;
const MAX_SIDEBAR_WIDTH: f32 = 440.0;

const MIN_TABLE_PANE_WIDTH: f32 = 220.0;
const MAX_TABLE_PANE_WIDTH: f32 = 2400.0;

pub(crate) const DAY_COLUMN_WIDTH: f32 = 52.0;

/// Time-scale density for the timeline axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum TimelineScale {
    #[default]
    Day,
    Week,
    Month,
}

impl TimelineScale {
    pub(crate) const fn day_width(self) -> f32 {
        match self {
            Self::Day => DAY_COLUMN_WIDTH,
            Self::Week => 22.0,
            Self::Month => 8.0,
        }
    }

    pub(crate) const fn min_span_days(self) -> i64 {
        match self {
            Self::Day => 31,
            Self::Week => 112,
            Self::Month => 240,
        }
    }

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
        }
    }

    pub(crate) fn parse(value: &str) -> Self {
        match value {
            "week" => Self::Week,
            "month" => Self::Month,
            _ => Self::Day,
        }
    }
}

pub(crate) struct ProjectFormState {
    pub name_input: Entity<TextInput>,
    pub desc_input: Entity<TextInput>,
    pub color_hex: u32,
    pub error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

/// Filter selection for the "所属版本" filter in the top filter popover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReleaseFilter {
    Unassigned,
    Release(ProjectReleaseId),
}

/// Active right-hand inspector tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InspectorTab {
    Task,
    Releases,
    Project,
}

impl InspectorTab {
    pub(crate) const DEFAULT_ORDER: [Self; 3] = [Self::Task, Self::Releases, Self::Project];

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Task => "task",
            Self::Releases => "releases",
            Self::Project => "project",
        }
    }

    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "task" => Some(Self::Task),
            "releases" => Some(Self::Releases),
            "project" => Some(Self::Project),
            _ => None,
        }
    }

    pub(crate) fn sanitize_order(saved: Option<&[String]>) -> [Self; 3] {
        let mut out = Vec::with_capacity(3);
        if let Some(items) = saved {
            for item in items {
                if let Some(tab) = Self::parse(item)
                    && !out.contains(&tab)
                {
                    out.push(tab);
                }
            }
        }
        for fallback in Self::DEFAULT_ORDER {
            if !out.contains(&fallback) {
                out.push(fallback);
            }
        }
        [out[0], out[1], out[2]]
    }
}

/// Which entity is being edited in the Markdown editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MarkdownTarget {
    Project(ProjectId),
    Task(TaskId),
}

pub(crate) struct MarkdownEditState {
    pub target: MarkdownTarget,
    pub input: Entity<MultilineInput>,
    pub discarding: bool,
    pub _blur_subscription: Subscription,
    pub _input_subscription: Subscription,
}

pub(crate) struct MemberRenameState {
    pub member_id: i64,
    pub input: Entity<TextInput>,
    pub _subscription: Subscription,
}

/// Inline version rename state inside the Releases inspector drawer.
pub(crate) struct ReleaseRenameState {
    pub release_id: ProjectReleaseId,
    pub input: Entity<TextInput>,
    pub _subscription: Subscription,
}

/// Inline release notes edit state inside the Releases inspector drawer.
pub(crate) struct ReleaseNotesEditState {
    pub release_id: ProjectReleaseId,
    pub input: Entity<TextInput>,
    pub _subscription: Subscription,
}

/// Floating release picker shared by the table "里程碑" column and task inspector.
pub(crate) struct ReleasePickerState {
    pub task_id: TaskId,
    pub anchor: Point<Pixels>,
    pub filter_input: Entity<TextInput>,
    pub active_index: usize,
    pub last_query: String,
    pub show_all: bool,
    pub creating: bool,
    pub new_version_input: Entity<TextInput>,
    pub new_release_date: Option<CivilDate>,
    pub error: Option<String>,
    pub submitting: bool,
    pub _subscriptions: Vec<Subscription>,
}

/// Right-click context menu anchored on the timeline header / release track.
#[derive(Debug, Clone)]
pub(crate) struct TimelineReleaseMenu {
    pub position: Point<Pixels>,
    pub date: CivilDate,
    pub release_ids: Vec<ProjectReleaseId>,
}

/// How unfinished tasks are handled inside the "Publish Release" modal dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PublishUnfinishedChoice {
    MoveToExisting(ProjectReleaseId),
    MoveToNew,
    Unbind,
}

/// Modal dialog for confirming release publication and handling unfinished tasks.
pub(crate) struct PublishReleaseDialogState {
    pub project_id: ProjectId,
    pub release_id: ProjectReleaseId,
    pub version: String,
    pub done_count: usize,
    pub unfinished_titles: Vec<String>,
    pub choice: PublishUnfinishedChoice,
    pub last_selected_existing_id: Option<ProjectReleaseId>,
    pub new_version_input: Entity<TextInput>,
    pub new_release_date: Option<CivilDate>,
    pub error: Option<String>,
    pub submitting: bool,
    pub _subscriptions: Vec<Subscription>,
}

/// Compact inline popover for creating or editing a release from the timeline header.
pub(crate) struct TimelineReleaseEditor {
    pub position: Point<Pixels>,
    pub editing_release_id: Option<ProjectReleaseId>,
    pub version_input: Entity<TextInput>,
    pub notes_input: Entity<TextInput>,
    pub release_date: Option<CivilDate>,
    pub released: bool,
    pub error: Option<String>,
    pub submitting: bool,
    pub _subscriptions: Vec<Subscription>,
}

/// Text columns edited inline with a `TextInput`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EditableField {
    Title,
}

/// Target cell for inline text editing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CellEditTarget {
    Existing(TaskId, EditableField),
    NewRowTitle(usize),
    NewBacklogRowTitle(usize),
}

pub(crate) struct ActiveCellEdit {
    pub target: CellEditTarget,
    pub input: Entity<TextInput>,
    _subscription: Subscription,
}

/// Dropdown selector columns (`优先级` / `当前阶段`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DropdownKind {
    Priority,
    Stage,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ActiveDropdown {
    pub task_id: TaskId,
    pub kind: DropdownKind,
    pub position: Point<Pixels>,
}

/// Which date picker inside the stage editor modal is currently open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StageEditorDateField {
    Start,
    End,
}

/// Focusable text fields inside the stage editor modal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StageEditorField {
    Assignees,
    Note,
    Wait,
}

/// Modal editor for a single stage's editable attributes (type is immutable).
pub(crate) struct StageEditState {
    pub task_id: TaskId,
    pub stage_id: StageId,
    pub stage_label: &'static str,
    pub start_date: Option<CivilDate>,
    pub end_date: Option<CivilDate>,
    pub ready_date: Option<CivilDate>,
    pub wait_input: Entity<TextInput>,
    pub initial_wait_text: String,
    pub active_date_field: Option<StageEditorDateField>,
    pub picker_month: CivilDate,
    pub assignees_input: Entity<TextInput>,
    pub task_assignees: Vec<String>,
    pub note_input: Entity<TextInput>,
    pub error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

/// Modal editor for the wait reason text of a stage that has a wait record.
///
/// This works for both a stage that is currently waiting and one whose wait has
/// already ended (in progress / done).
pub(crate) struct StageWaitEditState {
    pub task_id: TaskId,
    pub stage_id: StageId,
    pub stage_label: String,
    pub ready_date: CivilDate,
    pub started_date: Option<CivilDate>,
    pub wait_days: i64,
    pub input: Entity<TextInput>,
    _subscription: Subscription,
}

/// Date columns edited via the visual calendar picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DateField {
    StartDate,
    EndDate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DatePickerTarget {
    TaskField {
        task_id: TaskId,
        field: DateField,
    },
    ProjectRelease {
        project_id: ProjectId,
        release_id: ProjectReleaseId,
    },
    ProjectReleaseDraft {
        project_id: ProjectId,
    },
    ReleasePickerDraft,
    TimelineReleaseEditorDraft,
    PublishDialogDraft,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ActiveDatePicker {
    pub target: DatePickerTarget,
    /// First day of the month currently shown in the calendar grid.
    pub view_month: CivilDate,
    pub position: Point<Pixels>,
}

/// Right-click context menu anchored at cursor position for a task row or timeline bar.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TaskContextMenu {
    pub task_id: TaskId,
    pub date: CivilDate,
    pub position: Point<Pixels>,
    pub from_timeline: bool,
    pub clicked_stage_id: Option<StageId>,
    pub clicked_wait_stage_id: Option<StageId>,
}

/// Right-click menu anchored at a timeline day cell for setting expected delivery dates.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DateCellMenu {
    pub task_id: TaskId,
    pub date: CivilDate,
    pub position: Point<Pixels>,
}

/// Horizontal drag state for moving a stage's expected-delivery marker.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ExpectedMarkerDrag {
    pub task_id: TaskId,
    pub stage_id: StageId,
    pub original_date: CivilDate,
    pub current_date: CivilDate,
    pub start_x: f32,
    pub timeline_start: CivilDate,
    pub max_date: CivilDate,
}

/// Payload carried during a GPUI task row drag-and-drop reorder operation.
/// Carries one or multiple task IDs when dragging from a multi-selection.
#[derive(Debug, Clone)]
pub(crate) struct DraggedTask {
    pub task_ids: Arc<[TaskId]>,
    pub title: SharedString,
}

/// Payload carried during a GPUI task group drag-and-drop reorder operation.
#[derive(Debug, Clone)]
pub(crate) struct DraggedGroup {
    pub group_id: TaskGroupId,
    pub name: SharedString,
    pub color_hex: u32,
}

/// Inline text edit state for renaming a task group's top-left label.
pub(crate) struct GroupNameEditState {
    pub group_id: TaskGroupId,
    pub input: Entity<TextInput>,
    _subscription: Subscription,
}

/// Context menu opened by right-clicking a task group's header pill or border.
#[derive(Debug, Clone, Copy)]
pub(crate) struct GroupContextMenu {
    pub group_id: TaskGroupId,
    pub position: Point<Pixels>,
}

/// Payload carried during a GPUI table column header drag-and-drop reorder operation.
#[derive(Debug, Clone)]
pub(crate) struct DraggedColumn {
    pub col_index: usize,
    pub label: SharedString,
}

/// Context menu opened by right-clicking a data-table column header.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ColumnHeaderContextMenu {
    pub col_index: usize,
    pub position: Point<Pixels>,
}

/// Payload carried during a GPUI project card drag-and-drop reorder operation.
#[derive(Debug, Clone)]
pub(crate) struct DraggedProject {
    pub project_id: ProjectId,
    pub name: SharedString,
    pub color_hex: u32,
}

/// Confirmation state shown when creating a task whose title duplicates an existing task.
#[derive(Debug, Clone)]
pub(crate) struct DuplicateTaskPrompt {
    pub project_id: ProjectId,
    pub payload: NewTask,
    pub existing_task_id: TaskId,
    pub existing_title: String,
}

#[derive(Clone, Copy)]
pub(crate) struct TaskLinksPopover {
    pub(crate) task_id: TaskId,
    pub(crate) position: Point<Pixels>,
}

/// Mutually exclusive modal/popover overlay currently shown by the workspace.
pub(crate) enum ActiveOverlay {
    GroupContextMenu(GroupContextMenu),
    HeaderContextMenu(ColumnHeaderContextMenu),
    Dropdown(ActiveDropdown),
    StageEditor(StageEditState),
    StageWaitEditor(StageWaitEditState),
    DatePicker(ActiveDatePicker),
    TaskContextMenu(TaskContextMenu),
    DateCellMenu(DateCellMenu),
    TimelineReleaseMenu(TimelineReleaseMenu),
    TaskLinksPopover(TaskLinksPopover),
    DuplicatePrompt(DuplicateTaskPrompt),
    FilterMenu(Point<Pixels>),
}

/// Cheap identity wrapper for the shared calendar used in child-view refresh keys.
///
/// Holding the `Arc` keeps the previous calendar allocation alive until the key is
/// replaced, preventing pointer-reuse (ABA) false matches while comparing with
/// `Arc::ptr_eq` stays O(1).
pub(crate) struct CalendarIdentity(Arc<WorkCalendar>);

impl CalendarIdentity {
    pub(super) fn new(calendar: &Arc<WorkCalendar>) -> Self {
        Self(Arc::clone(calendar))
    }
}

impl PartialEq for CalendarIdentity {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// Mutually exclusive pointer drag/resize gesture currently in progress.
#[derive(Clone, Copy)]
pub(crate) enum ActiveDrag {
    SidebarResize { start_x: f32, orig_width: f32 },
    SplitResize { start_x: f32, orig_width: f32 },
    InspectorResize { start_x: f32, orig_width: f32 },
    InspectorDescHeightResize { start_y: f32, orig_height: f32 },
    ColumnResize(ColumnResizeState),
    TransparencySlider,
    TableScrollbar { start_x: f32, start_scroll: f32 },
    TimelineScrollbar { start_x: f32, start_scroll: f32 },
    TimelinePan { start_x: f32, start_scroll: f32 },
    TaskBar(BarDragState),
    StageSegment(StageDragState),
    ExpectedMarker(ExpectedMarkerDrag),
}

/// Cached derived Gantt data keyed by the inputs that can change it.
pub(crate) struct DerivedGanttCache {
    pub(crate) tasks_version: u64,
    pub(crate) filter_version: u64,
    pub(crate) timeline_scale: TimelineScale,
    pub(crate) selected_project_id: Option<ProjectId>,
    pub(crate) project_meta_version: u64,
    pub(crate) today: CivilDate,
    pub(crate) calendar: Arc<WorkCalendar>,
    pub(crate) timeline_start: CivilDate,
    pub(crate) total_days: usize,
    pub(crate) visible_task_indices: Vec<usize>,
    pub(crate) task_override_indices: HashMap<TaskId, Vec<usize>>,
    pub(crate) status_bar_stats: crate::gantt::StatusBarStats,
    pub(crate) bar_labels: HashMap<TaskId, SharedString>,
}

/// Cached per-timeline-window calendar classifications and spans.
pub(crate) struct CalendarRenderCache {
    pub(crate) calendar: Arc<WorkCalendar>,
    pub(crate) project_id: ProjectId,
    pub(crate) timeline_start: CivilDate,
    pub(crate) total_days: usize,
    pub(crate) day_kinds: Vec<flux_core::DayKind>,
    pub(crate) spans: Vec<flux_core::CalendarSpan>,
}

/// Drag mode for directly moving or resizing a task bar on the timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BarDragMode {
    Move,
    ResizeStart,
    ResizeEnd,
}

/// Active drag state for a task bar move/resize gesture.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BarDragState {
    pub task_id: TaskId,
    pub mode: BarDragMode,
    pub start_x: f32,
    pub original_start: CivilDate,
    pub original_end: CivilDate,
    pub original_workdays: i64,
    pub original_calendar_days: i64,
    pub current_start: CivilDate,
    pub current_end: CivilDate,
    pub last_delta_days: i64,
}

/// Horizontal drag state for adjusting an in-progress stage's start date.
#[derive(Debug, Clone, Copy)]
pub(crate) struct StageDragState {
    pub task_id: TaskId,
    pub stage_id: StageId,
    pub start_x: f32,
    pub original_start: CivilDate,
    pub current_start: CivilDate,
    pub min_start: Option<CivilDate>,
    pub max_start: CivilDate,
}

/// Destructive action awaiting confirmation.
#[derive(Debug, Clone)]
#[allow(clippy::enum_variant_names)]
pub(crate) enum ConfirmAction {
    DeleteProject(ProjectId),
    DeleteTask(TaskId),
    DeleteTasks(Vec<TaskId>),
    DeleteStage {
        task_id: TaskId,
        stage_id: StageId,
    },
    DeleteRelease {
        project_id: ProjectId,
        release_id: ProjectReleaseId,
    },
}

/// Modal confirmation dialog shown before irreversible or branching operations.
#[derive(Debug, Clone)]
pub(crate) struct ConfirmDialog {
    pub title: String,
    pub message: String,
    pub confirm_label: String,
    pub destructive: bool,
    pub action: ConfirmAction,
}

/// Focusable button inside a confirmation dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConfirmButton {
    Cancel,
    Confirm,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ColumnResizeState {
    pub col_index: usize,
    pub start_x: f32,
    pub start_width: f32,
}

/// Focusable action inside the single-layer stage popover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StagePopoverAction {
    Initialize,
    BindRelease,
    Start {
        stage_id: StageId,
    },
    MarkWaiting {
        stage_id: StageId,
    },
    MarkBlocked {
        stage_id: StageId,
    },
    ClearBlocked {
        stage_id: StageId,
    },
    Complete {
        stage_id: StageId,
    },
    CompleteAndStart {
        stage_id: StageId,
        next_stage_id: StageId,
    },
    CompleteWithReason {
        stage_id: StageId,
    },
    JumpTo {
        target_stage_id: StageId,
        start_immediately: bool,
    },
    RollbackTo {
        target_stage_id: StageId,
    },
    ResetStage {
        stage_id: StageId,
    },
    ClearWaiting {
        stage_id: StageId,
    },
    EditWaitInfo {
        stage_id: StageId,
    },
}

impl StagePopoverAction {
    pub(crate) const fn is_top_action(self) -> bool {
        matches!(
            self,
            Self::Initialize
                | Self::BindRelease
                | Self::Start { .. }
                | Self::MarkWaiting { .. }
                | Self::MarkBlocked { .. }
                | Self::ClearBlocked { .. }
                | Self::EditWaitInfo { .. }
                | Self::Complete { .. }
                | Self::CompleteAndStart { .. }
                | Self::CompleteWithReason { .. }
        )
    }
}

/// Inline "complete with wait reason" input state owned by the stage popover.
pub(crate) struct StageReasonInput {
    pub task_id: TaskId,
    pub stage_id: StageId,
    pub input: Entity<TextInput>,
    _subscriptions: Vec<Subscription>,
}

/// Compact in-popover confirmation for destructive stage actions.
#[derive(Debug, Clone)]
pub(crate) struct StagePopoverConfirm {
    pub task_id: TaskId,
    pub title: String,
    pub message: String,
    pub confirm_label: String,
    pub action: StagePopoverConfirmAction,
    /// Defaults to `false`, focusing "取消" to guard against accidental Enter.
    pub confirm_focused: bool,
}

/// Destructive action confirmed inside the stage popover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StagePopoverConfirmAction {
    RollbackTo { target_stage_id: StageId },
    ResetStage { stage_id: StageId },
}

/// Transient state of the single-layer stage popover.
pub(crate) struct StagePopoverState {
    pub focus_index: usize,
    pub inline_reason: Option<StageReasonInput>,
    pub confirm: Option<StagePopoverConfirm>,
    /// Keyboard sub-mode while focused on a `JumpTo` row; `true` means start immediately.
    pub keyboard_jump_start: bool,
    /// Stage row currently hovered by the pointer for progressive action disclosure.
    pub hovered_stage_id: Option<StageId>,
    /// Whether the user has actively navigated with keyboard arrows/Tab in this popover session.
    pub keyboard_nav_active: bool,
}

impl Default for StagePopoverState {
    fn default() -> Self {
        Self {
            focus_index: 0,
            inline_reason: None,
            confirm: None,
            keyboard_jump_start: true,
            hovered_stage_id: None,
            keyboard_nav_active: false,
        }
    }
}

impl StagePopoverState {
    pub(crate) fn reset(&mut self) {
        self.focus_index = 0;
        self.inline_reason = None;
        self.confirm = None;
        self.keyboard_jump_start = true;
        self.hovered_stage_id = None;
        self.keyboard_nav_active = false;
    }
}

/// One serialized stage write job executed by the workspace write queue.
pub(crate) struct StageWriteJob {
    pub project_id: ProjectId,
    pub task_id: TaskId,
    pub kind: StageWriteKind,
    pub now: i64,
    pub before: Option<Task>,
}

pub(crate) enum StageWriteKind {
    Initialize,
    Action(StageAction),
    Update {
        stage_id: StageId,
        payload: UpdateStage,
        wait_update: Option<UpdateStageWait>,
    },
    UpdateWait {
        stage_id: StageId,
        payload: UpdateStageWait,
    },
    UpdatePlan {
        stage_id: StageId,
        payload: UpdateStagePlan,
    },
}

impl StageWriteJob {
    pub(crate) const fn error_message(&self) -> &'static str {
        match self.kind {
            StageWriteKind::Initialize => "初始化交付阶段失败，请重试",
            StageWriteKind::UpdateWait { .. } => "更新等待信息失败，请重试",
            StageWriteKind::UpdatePlan { .. } => "更新期望交付失败，请重试",
            StageWriteKind::Action(_) | StageWriteKind::Update { .. } => "更新阶段失败，请重试",
        }
    }

    pub(crate) const fn undo_label(&self) -> &'static str {
        match self.kind {
            StageWriteKind::Initialize => "初始化交付阶段",
            StageWriteKind::Action(_) => "流转阶段",
            StageWriteKind::Update { .. } => "编辑阶段",
            StageWriteKind::UpdateWait { .. } => "编辑等待信息",
            StageWriteKind::UpdatePlan { .. } => "修改期望交付",
        }
    }
}

/// Root workspace view combining the left project sidebar and right spreadsheet-Gantt chart.
pub(crate) struct ReleaseLinkEditState {
    pub release_id: ProjectReleaseId,
    pub edit_index: Option<usize>,
    pub title_input: Entity<TextInput>,
    pub url_input: Entity<TextInput>,
    pub error: Option<String>,
    pub _subscriptions: Vec<Subscription>,
}

#[allow(clippy::struct_excessive_bools)]
pub struct WorkspaceView {
    pub(crate) project_repo: ProjectRepository,
    pub(crate) task_repo: TaskRepository,
    paths: AppPaths,
    state: AppState,
    pub(crate) projects: Vec<Project>,
    pub(crate) project_summaries: HashMap<ProjectId, ProjectTaskSummary>,
    pub(crate) selected_project_id: Option<ProjectId>,
    pub(crate) tasks: Vec<Task>,
    pub(crate) task_groups: Vec<TaskGroup>,
    pub(crate) selected_task_id: Option<TaskId>,
    pub(crate) selected_task_ids: Vec<TaskId>,
    pub(crate) selected_group_id: Option<TaskGroupId>,
    pub(crate) inspector_tab: Option<InspectorTab>,
    pub(crate) inspector_tab_order: [InspectorTab; 3],
    pub(crate) inspector_width: f32,
    pub(crate) inspector_desc_height: f32,
    pub(crate) inspector_desc_resized: bool,
    pub(crate) inspector_notes_bounds: (f32, f32),
    pub(crate) project_members: Vec<ProjectMember>,
    pub(crate) project_releases: Vec<ProjectRelease>,
    pub(crate) releases_by_project: HashMap<ProjectId, Vec<ProjectRelease>>,
    pub(crate) project_meta_version: u64,
    pub(crate) pending_timeline_scroll_clamp: bool,
    pub(crate) sidebar_visible: bool,
    pub(crate) sidebar_width: f32,
    pub(crate) transparency_slider_bounds: Rc<Cell<Option<(f32, f32)>>>,
    pub(crate) table_pane_width: f32,
    pub(crate) table_h_scroll: ScrollHandle,
    pub(crate) last_table_h_scroll_x: Cell<f32>,
    pub(crate) task_v_scroll: ScrollHandle,
    pub(crate) timeline_h_scroll: ScrollHandle,
    pub(crate) inspector_releases_scroll: ScrollHandle,
    pub(crate) hovered_timeline_task: Option<TaskId>,
    pub(crate) bar_hovered_task: Option<TaskId>,
    pub(crate) hovered_stage: Option<(TaskId, StageId)>,
    pub(crate) hovered_wait_stage: Option<(TaskId, StageId)>,
    pub(crate) hovered_expected_stage: Option<(TaskId, StageId)>,
    pub(crate) hovered_release_ids: Vec<ProjectReleaseId>,
    pub(crate) hovered_release_date: Option<CivilDate>,
    pub(crate) col_widths: [f32; 8],
    pub(crate) col_visible: [bool; 8],
    pub(crate) col_order: [usize; 8],
    pub(crate) timeline_origin_x: Rc<Cell<f32>>,
    #[allow(dead_code)]
    pub(crate) status_message: Option<String>,
    pub(crate) timeline_scale: TimelineScale,
    pub(crate) backlog_expanded: bool,
    pub(crate) calendar_only: bool,
    pub(crate) search_input: Entity<TextInput>,
    pub(crate) search_query: String,
    pub(crate) filter_version: u64,
    pub(crate) filter_priority: Option<TaskPriority>,
    pub(crate) filter_stage: Option<StageKey>,
    pub(crate) filter_assignee: Option<String>,
    pub(crate) filter_release: Option<ReleaseFilter>,
    pub(crate) filter_risky_only: bool,
    pub(crate) filter_progress: Option<ProgressBucket>,
    calendar_repo: CalendarRepository,
    pub(crate) calendar: Arc<WorkCalendar>,
    pub(crate) calendar_overrides: Vec<WorkdayOverride>,
    pub(crate) calendar_sync_states: HashMap<String, CalendarSyncState>,
    pub(crate) calendar_name_input: Entity<TextInput>,
    pub(crate) calendar_url_input: Entity<TextInput>,
    pub(crate) calendar_editing_id: Option<String>,
    pub(crate) calendar_adding: bool,
    pub(crate) calendar_form_error: Option<String>,
    pub(crate) calendar_syncing: bool,
    pub(crate) calendar_resync_pending: Option<bool>,
    pub(crate) calendar_sync_epoch: u64,
    pub(crate) config: AppConfig,
    pub(crate) settings_open: bool,
    pub(crate) settings_tab: SettingsTab,
    pub(crate) recording_shortcut_id: Option<&'static str>,
    pub(crate) settings_error: Option<String>,
    pub(crate) hover_anchor: Point<Pixels>,
    pub(crate) hover_pending_task: Option<TaskId>,
    pub(crate) hover_task_timer: Option<gpui::Task<()>>,
    pub(crate) focus_handle: FocusHandle,
    _search_subscriptions: Vec<Subscription>,
    appearance_subscription: Option<Subscription>,
    window_bounds_subscription: Option<Subscription>,
    persist_task: Option<gpui::Task<()>>,
    persist_config_task: Option<gpui::Task<()>>,
    state_dirty: bool,
    config_dirty: bool,
    state_save_gen: u64,
    pub(crate) config_save_gen: u64,
    state_persist_lock: Arc<std::sync::Mutex<()>>,
    config_persist_lock: Arc<std::sync::Mutex<()>>,
    state_latest_gen: Arc<std::sync::atomic::AtomicU64>,
    config_latest_gen: Arc<std::sync::atomic::AtomicU64>,
    pub(crate) calendar_sync_version: u64,
    pub(crate) calendar_render_cache: Option<CalendarRenderCache>,
    pub(crate) derived_gantt_cache: Option<DerivedGanttCache>,
    pub(crate) active_overlay: Option<ActiveOverlay>,
    pub(crate) active_drag: Option<ActiveDrag>,
    pub(crate) last_rendered_blank_rows: std::cell::Cell<usize>,
    confirm_dialog: Option<ConfirmDialog>,
    pub(crate) confirm_focus: ConfirmButton,
    project_form: Option<ProjectFormState>,
    active_cell_edit: Option<ActiveCellEdit>,
    group_name_edit: Option<GroupNameEditState>,
    tasks_epoch: u64,
    pub(crate) project_switch_epoch: u64,
    pub(crate) projects_epoch: u64,
    calendar_epoch: u64,
    pub(crate) members_epoch: u64,
    releases_epoch: u64,
    pub(crate) member_draft_token: u64,
    pub(crate) tasks_version: u64,
    pub(crate) sidebar_version: u64,
    pub(crate) stage_popover_state: StagePopoverState,
    pub(crate) pending_stage_tasks: HashSet<TaskId>,
    pub(crate) deleting_task_ids: HashSet<TaskId>,
    pub(crate) task_write_queue: VecDeque<task_queue::TaskWriteOp>,
    pub(crate) task_write_in_flight: bool,
    pub(crate) task_write_in_flight_project: Option<ProjectId>,
    pub(crate) write_in_flight_signal: Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
    undo_stack: undo::UndoStack,
    pub(crate) markdown_cache: crate::markdown::MarkdownCache,
    pub(crate) markdown_edit: Option<MarkdownEditState>,
    pub(crate) assignee_picker: Option<crate::assignee_picker::AssigneePickerState>,
    pub(crate) release_picker: Option<ReleasePickerState>,
    pub(crate) timeline_release_editor: Option<TimelineReleaseEditor>,
    pub(crate) publish_release_dialog: Option<PublishReleaseDialogState>,
    /// Historical tasks currently kept mounted during horizontal scrolling (evicted at ±3d, pruned after 150ms idle).
    pub(crate) retained_history_tasks: HashSet<TaskId>,
    pub(crate) retained_history_revision: u64,
    /// Last integer day window `(view_start, view_end)` used to compute historical visibility.
    pub(crate) cached_history_view_range: Option<(CivilDate, CivilDate)>,
    /// History expansion lock `(floor_date, zoom_view_start)` set on zoom-scale changes
    /// so widening the viewport (Day -> Week/Month) does not auto-expand historical tasks
    /// until the user actively scrolls left past `zoom_view_start`.
    pub(crate) history_zoom_lock: Option<(CivilDate, CivilDate)>,
    /// Cached release-grouped viewport partition to avoid per-frame sorting during 120Hz scrolling.
    pub(crate) history_partition_cache:
        std::cell::RefCell<Option<crate::gantt::CachedViewportPartition>>,
    /// Per-task fade-in start instant (115ms ease-out) when a historical row enters the viewport.
    pub(crate) history_fade_in: HashMap<TaskId, std::time::Instant>,
    pub(crate) history_fade_task: Option<gpui::Task<()>>,
    pub(crate) last_history_scroll_x: std::cell::Cell<f32>,
    pub(crate) last_body_scroll_y: std::cell::Cell<f32>,
    pub(crate) history_prune_task: Option<gpui::Task<()>>,
    pub(crate) history_anchor_row: std::cell::Cell<Option<(TaskId, f32)>>,
    pub(crate) history_mode_active: std::cell::Cell<bool>,
    /// Set when `scroll_timeline_to_default` runs before the timeline container has laid out (`max_offset.x == 0`).
    pub(crate) pending_default_scroll: std::cell::Cell<bool>,
    pub(crate) inspector_project_name_input: Entity<TextInput>,
    pub(crate) inspector_project_version_input: Entity<TextInput>,
    pub(crate) inspector_project_task_space_input: Entity<TextInput>,
    pub(crate) inspector_task_title_input: Entity<TextInput>,
    pub(crate) inspector_new_member_input: Entity<TextInput>,
    pub(crate) inspector_member_search_input: Entity<TextInput>,
    pub(crate) inspector_new_release_version_input: Entity<TextInput>,
    pub(crate) inspector_new_release_notes_input: Entity<TextInput>,
    pub(crate) inspector_new_release_date: Option<CivilDate>,
    pub(crate) inspector_release_rename: Option<ReleaseRenameState>,
    pub(crate) inspector_release_notes_edit: Option<ReleaseNotesEditState>,
    pub(crate) inspector_released_expanded: bool,
    pub(crate) inspector_release_search_input: Entity<TextInput>,
    pub(crate) inspector_released_toggled_months: HashSet<String>,
    pub(crate) inspector_release_link_edit: Option<ReleaseLinkEditState>,
    pub(crate) inspector_highlighted_release_id: Option<ProjectReleaseId>,
    pub(crate) inspector_group_name_input: Entity<TextInput>,
    pub(crate) inspector_link_title_input: Entity<TextInput>,
    pub(crate) inspector_link_url_input: Entity<TextInput>,
    pub(crate) inspector_link_url_manual: bool,
    pub(crate) inspector_link_edit_index: Option<usize>,
    pub(crate) inspector_link_error: Option<String>,
    pub(crate) inspector_member_rename: Option<MemberRenameState>,
    pub(crate) inspector_batch_assignee_input: Entity<TextInput>,
    pub(crate) inspector_batch_shift_input: Entity<TextInput>,
    pub(crate) inspector_error: Option<String>,
    pub(crate) inspector_project_name_error: Option<String>,
    pub(crate) inspector_task_space_error: Option<String>,
    pub(crate) inspector_shift_workdays: bool,
    pub(crate) last_synced_task_id: Option<TaskId>,
    pub(crate) last_synced_group_id: Option<TaskGroupId>,
    pub(crate) last_synced_project_id: Option<ProjectId>,
    pub(crate) project_update_in_flight: bool,
    pub(crate) pending_project_updates:
        VecDeque<(ProjectId, flux_core::UpdateProject, Option<Project>)>,
    pub(crate) inspector_adding_release: bool,
    pub(crate) inspector_adding_member: bool,
    pub(crate) inspector_save_feedback_seq: u64,
    pub(crate) inspector_save_feedback_visible: bool,
    pub(crate) inspector_adding_link: bool,
    pub(crate) inspector_link_custom_mode: bool,
    pub(crate) inspector_departed_expanded: bool,
    pub(crate) inspector_color_picker_open: bool,
    pub(crate) inspector_group_picker_open: bool,
    pub(crate) popover_gen: u64,
    pub(crate) show_inspector_rail_labels: bool,
    pub(crate) hovered_rail_tab: Option<InspectorTab>,
    _inspector_subscriptions: Vec<Subscription>,
    last_synced_theme_mode: Option<flux_config::ThemeMode>,
    pub(crate) sidebar_view: Entity<SidebarView>,
    pub(crate) settings_view: Entity<SettingsView>,
    pub(crate) hover_card_view: Entity<HoverCardView>,
}

/// Dispatches UI callbacks from child entities back to the root workspace entity.
#[derive(Clone)]
pub(crate) struct ViewActions {
    weak: gpui::WeakEntity<WorkspaceView>,
}

impl ViewActions {
    pub(crate) const fn new(weak: gpui::WeakEntity<WorkspaceView>) -> Self {
        Self { weak }
    }

    pub(crate) fn listener<E: ?Sized + 'static>(
        &self,
        listener: impl Fn(&mut WorkspaceView, &E, &mut Window, &mut Context<'_, WorkspaceView>)
        + 'static,
    ) -> impl Fn(&E, &mut Window, &mut App) + 'static {
        let weak = self.weak.clone();
        move |event, window, cx| {
            if let Some(workspace) = weak.upgrade() {
                workspace.update(cx, |this, cx| {
                    listener(this, event, window, cx);
                });
            }
        }
    }
}

mod calendar;
mod dialogs;
mod groups;
pub(crate) use groups::DropGroupPolicy;
mod keyboard;
mod lifecycle;
mod overlay_state;
mod pointer;
mod preferences;
mod projects;
mod render;
mod stages;
mod table;
mod task_queue;
pub(crate) use task_queue::TaskWriteOp;
mod tasks;
mod undo;
pub(crate) use undo::UndoOp;

fn compute_default_left_date(today: CivilDate, earliest_start: Option<CivilDate>) -> CivilDate {
    let Some(earliest) = earliest_start else {
        return today.add_days(-1);
    };
    if earliest > today {
        today.add_days(-1)
    } else if earliest.days_between(today) <= 4 {
        earliest.add_days(-1)
    } else {
        today.add_days(-4)
    }
}

pub(crate) fn summarize_tasks(tasks: &[Task]) -> ProjectTaskSummary {
    let total_tasks = tasks.len();
    let done_tasks = tasks
        .iter()
        .filter(|t| t.status == TaskStatus::Done)
        .count();
    let open_p0_tasks = tasks
        .iter()
        .filter(|t| t.priority == TaskPriority::P0 && t.status != TaskStatus::Done)
        .count();
    ProjectTaskSummary {
        total_tasks,
        done_tasks,
        open_p0_tasks,
    }
}

fn estimate_text_width(text: &str) -> f32 {
    let mut width = 0.0_f32;
    for ch in text.chars() {
        if !ch.is_ascii() {
            width += 14.0;
        } else if matches!(
            ch,
            'i' | 'l' | 't' | 'f' | 'j' | '1' | '.' | ',' | ':' | ';' | ' ' | '!' | '|' | '\''
        ) {
            width += 4.5;
        } else if ch.is_ascii_uppercase() || matches!(ch, 'm' | 'w' | '@' | '%' | '#' | '&') {
            width += 9.6;
        } else {
            width += 7.8;
        }
    }
    width
}

#[cfg(test)]
mod tests {
    use flux_core::CivilDate;

    use super::compute_default_left_date;

    #[test]
    fn default_left_date_rules() -> Result<(), Box<dyn std::error::Error>> {
        let today = CivilDate::parse_iso("2026-12-14").ok_or("valid today")?;

        // No tasks -> today - 1
        assert_eq!(
            compute_default_left_date(today, None).format_iso(),
            "2026-12-13"
        );
        // Earliest > today -> today - 1
        let future = CivilDate::parse_iso("2026-12-20").ok_or("valid future")?;
        assert_eq!(
            compute_default_left_date(today, Some(future)).format_iso(),
            "2026-12-13"
        );
        // Earliest <= today and diff <= 4 -> earliest - 1
        let recent = CivilDate::parse_iso("2026-12-12").ok_or("valid recent")?;
        assert_eq!(
            compute_default_left_date(today, Some(recent)).format_iso(),
            "2026-12-11"
        );
        // Earliest < today and diff > 4 -> today - 4
        let old = CivilDate::parse_iso("2026-12-01").ok_or("valid old")?;
        assert_eq!(
            compute_default_left_date(today, Some(old)).format_iso(),
            "2026-12-10"
        );
        Ok(())
    }

    #[test]
    fn v81_long_title_width_estimate_exceeds_legacy_260_cap() {
        let en = "Webhook transaction details enhancement";
        let mixed = "merchant portal新建用户没法登录排查";
        // With drag handle + padding + 1 link (24px) + 16px safety margin,
        // both long titles must exceed the old 260px cap and stay within 480px.
        let en_col = super::estimate_text_width(en) + 38.0 + 24.0 + 16.0;
        let mixed_col = super::estimate_text_width(mixed) + 38.0 + 24.0 + 16.0;
        assert!(en_col > 260.0, "expected en_col ({en_col}) > 260.0");
        assert!(
            mixed_col > 260.0,
            "expected mixed_col ({mixed_col}) > 260.0"
        );
        assert!(en_col <= super::MAX_TITLE_COL_WIDTH);
        assert!(mixed_col <= super::MAX_TITLE_COL_WIDTH);
    }
}
