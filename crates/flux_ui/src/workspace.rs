use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use flux_calendar::sync_subscription;
use flux_config::{
    AppConfig, AppState, CalendarSubscription, CalendarSubscriptionRole, FontSizePreset, ThemeMode,
    WindowGeometry,
};
use flux_core::{
    AppPaths, GROUP_COLORS, GanttTask, NewProject, NewTask, OverrideEffect, PROJECT_COLORS,
    Project, ProjectId, ProjectTaskSummary, SimpleDate, StageAction, StageId, StageKey, StageState,
    TaskGroup, TaskGroupId, TaskId, TaskPriority, TaskStatus, UpdateProject, UpdateStage,
    UpdateStagePlan, UpdateStageWait, UpdateTask, WorkCalendar, WorkScope, WorkdayOverride,
    format_assignees, now_unix_seconds, parse_assignees, unix_day_start,
};
use flux_storage::{
    CalendarRepository, CalendarSyncState, Database, ProjectRepository, TaskRepository,
};
use gpui::{
    App, Context, Entity, FocusHandle, Focusable, IntoElement, KeyDownEvent, MouseButton,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, Render, ScrollHandle, SharedString, Subscription,
    Task, Window, div, point, prelude::*, px,
};
use tracing::error;

use crate::Theme;
use crate::actions::{
    AutoFitColumns, FocusSearch, JumpToToday, MinimizeWindow, NewProjectAction, NewTaskAction,
    OpenSettings, SHORTCUT_SPECS, TimelineDayAction, TimelineMonthAction, TimelineWeekAction,
    ToggleCalendarOnly, ToggleColAssignee, ToggleColDependencies, ToggleColEndDate,
    ToggleColExpectedLaunch, ToggleColPriority, ToggleColStage, ToggleColStartDate, ToggleSidebar,
    ZoomWindow, effective_key_for, keystroke_to_spec, register_app_menus, register_keybindings,
};
use crate::gantt::{render_confirm_dialog, render_gantt};
use crate::settings::{SettingsTab, render_settings_page};
use crate::sidebar::render_sidebar;
use crate::text_input::{TextInput, TextInputEvent};

/// Default widths (in logical px) for the 8 Gantt table columns:
/// `[任务名称, 优先级, 负责人, 当前阶段, 预计上线, 开始日期, 结束日期, 备注]`.
pub(crate) const DEFAULT_COL_WIDTHS: [f32; 8] =
    [180.0, 72.0, 120.0, 104.0, 112.0, 108.0, 108.0, 120.0];

/// Minimum allowed width (in logical px) for each column when dragging dividers.
pub(crate) const MIN_COL_WIDTHS: [f32; 8] = [96.0, 56.0, 76.0, 84.0, 96.0, 96.0, 96.0, 76.0];

/// Default visibility for the 8 Gantt table columns (`备注` hidden by default).
pub(crate) const DEFAULT_COL_VISIBLE: [bool; 8] = [true, true, true, true, true, true, true, false];

/// Default display order for the 8 Gantt table columns.
pub(crate) const DEFAULT_COL_ORDER: [usize; 8] = [0, 1, 2, 3, 4, 5, 6, 7];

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

/// Maximum allowed width (in logical px) for any column.
const MAX_COL_WIDTH: f32 = 420.0;

const DEFAULT_SIDEBAR_WIDTH: f32 = 256.0;
const MIN_SIDEBAR_WIDTH: f32 = DEFAULT_SIDEBAR_WIDTH;
const MAX_SIDEBAR_WIDTH: f32 = 440.0;

const MIN_TABLE_PANE_WIDTH: f32 = 220.0;
const MAX_TABLE_PANE_WIDTH: f32 = 1200.0;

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

pub(crate) enum ProjectFormMode {
    Create,
    Edit(ProjectId),
}

pub(crate) struct ProjectFormState {
    pub mode: ProjectFormMode,
    pub name_input: Entity<TextInput>,
    pub desc_input: Entity<TextInput>,
    pub current_version_input: Entity<TextInput>,
    pub next_version_input: Entity<TextInput>,
    pub next_release_date: Option<SimpleDate>,
    pub release_picker_month: Option<SimpleDate>,
    pub color_hex: u32,
    pub error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

/// Text/tag columns edited inline with a `TextInput`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EditableField {
    Title,
    Assignees,
    Dependencies,
}

impl EditableField {
    pub(crate) const fn is_multi_tag(self) -> bool {
        matches!(self, Self::Assignees | Self::Dependencies)
    }
}

/// Target cell for inline text editing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CellEditTarget {
    Existing(TaskId, EditableField),
    NewRowTitle(usize),
}

pub(crate) struct ActiveCellEdit {
    pub target: CellEditTarget,
    pub input: Entity<TextInput>,
    pub anchor_pos: Option<Point<Pixels>>,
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

/// Modal editor for a single stage's editable attributes (type is immutable).
pub(crate) struct StageEditState {
    pub task_id: TaskId,
    pub stage_id: StageId,
    pub stage_label: &'static str,
    pub start_date: Option<SimpleDate>,
    pub end_date: Option<SimpleDate>,
    pub ready_date: Option<SimpleDate>,
    pub wait_input: Entity<TextInput>,
    pub initial_wait_text: String,
    pub active_date_field: Option<StageEditorDateField>,
    pub picker_month: SimpleDate,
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
    pub ready_date: SimpleDate,
    pub started_date: Option<SimpleDate>,
    pub wait_days: i64,
    pub input: Entity<TextInput>,
    _subscription: Subscription,
}

/// Popover for manually adjusting/rolling back a task's current pipeline stage.
#[derive(Debug, Clone)]
pub(crate) struct StageAdjustPrompt {
    pub task_id: TaskId,
    pub position: Point<Pixels>,
}

/// Popover asking for the optional wait reason text before starting the next stage.
pub(crate) struct WaitReasonPrompt {
    pub task_id: TaskId,
    pub stage_id: StageId,
    pub next_stage_id: StageId,
    pub position: Point<Pixels>,
    pub input: Entity<TextInput>,
    _subscription: Subscription,
}

/// Date columns edited via the visual calendar picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DateField {
    ExpectedLaunch,
    StartDate,
    EndDate,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ActiveDatePicker {
    pub task_id: TaskId,
    pub field: DateField,
    /// First day of the month currently shown in the calendar grid.
    pub view_month: SimpleDate,
    pub position: Point<Pixels>,
}

/// Right-click context menu anchored at cursor position for a task row or timeline bar.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TaskContextMenu {
    pub task_id: TaskId,
    pub date: SimpleDate,
    pub position: Point<Pixels>,
    pub from_timeline: bool,
    pub clicked_stage_id: Option<StageId>,
    pub clicked_wait_stage_id: Option<StageId>,
}

/// Right-click menu anchored at a timeline day cell for setting expected delivery dates.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DateCellMenu {
    pub task_id: TaskId,
    pub date: SimpleDate,
    pub position: Point<Pixels>,
}

/// Horizontal drag state for moving a stage's expected-delivery marker.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ExpectedMarkerDrag {
    pub task_id: TaskId,
    pub stage_id: StageId,
    pub original_date: SimpleDate,
    pub current_date: SimpleDate,
    pub start_x: f32,
}

/// Payload carried during a GPUI task row drag-and-drop reorder operation.
/// Carries one or multiple task IDs when dragging from a multi-selection.
#[derive(Debug, Clone)]
pub(crate) struct DraggedTask {
    pub task_ids: Vec<TaskId>,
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
    pub original_start: SimpleDate,
    pub original_end: SimpleDate,
    pub current_start: SimpleDate,
    pub current_end: SimpleDate,
}

/// Horizontal drag state for adjusting an in-progress stage's start date.
#[derive(Debug, Clone, Copy)]
pub(crate) struct StageDragState {
    pub task_id: TaskId,
    pub stage_id: StageId,
    pub start_x: f32,
    pub original_start: SimpleDate,
    pub current_start: SimpleDate,
    pub min_start: Option<SimpleDate>,
    pub max_start: SimpleDate,
}

/// Destructive action awaiting confirmation.
#[derive(Debug, Clone, Copy)]
pub(crate) enum ConfirmAction {
    DeleteProject(ProjectId),
    DeleteTask(TaskId),
    DeleteStage {
        task_id: TaskId,
        stage_id: StageId,
    },
    RollbackStage {
        task_id: TaskId,
        target_stage_id: StageId,
    },
    ResetStage {
        task_id: TaskId,
        stage_id: StageId,
    },
}

/// Modal confirmation dialog shown before irreversible operations.
#[derive(Debug, Clone)]
pub(crate) struct ConfirmDialog {
    pub title: String,
    pub message: String,
    pub confirm_label: String,
    pub action: ConfirmAction,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ColumnResizeState {
    pub col_index: usize,
    pub start_x: f32,
    pub start_width: f32,
}

/// Root workspace view combining the left project sidebar and right spreadsheet-Gantt chart.
#[allow(clippy::struct_excessive_bools)]
pub struct WorkspaceView {
    project_repo: ProjectRepository,
    task_repo: TaskRepository,
    paths: AppPaths,
    state: AppState,
    pub(crate) projects: Vec<Project>,
    pub(crate) project_summaries: HashMap<ProjectId, ProjectTaskSummary>,
    pub(crate) selected_project_id: Option<ProjectId>,
    pub(crate) tasks: Vec<GanttTask>,
    pub(crate) task_groups: Vec<TaskGroup>,
    pub(crate) selected_task_id: Option<TaskId>,
    pub(crate) selected_task_ids: Vec<TaskId>,
    pub(crate) group_name_edit: Option<GroupNameEditState>,
    pub(crate) group_context_menu: Option<GroupContextMenu>,
    pub(crate) sidebar_visible: bool,
    pub(crate) sidebar_width: f32,
    pub(crate) resizing_sidebar: Option<(f32, f32)>,
    pub(crate) transparency_slider_bounds: Rc<Cell<Option<(f32, f32)>>>,
    pub(crate) dragging_transparency_slider: bool,
    pub(crate) table_pane_width: f32,
    pub(crate) resizing_split: Option<(f32, f32)>,
    pub(crate) table_h_scroll: ScrollHandle,
    pub(crate) task_v_scroll: ScrollHandle,
    pub(crate) dragging_table_scrollbar: Option<(f32, f32)>,
    pub(crate) timeline_h_scroll: ScrollHandle,
    pub(crate) panning_timeline: Option<(f32, f32)>,
    pub(crate) dragging_timeline_scrollbar: Option<(f32, f32)>,
    pub(crate) hovered_timeline_task: Option<TaskId>,
    pub(crate) bar_hovered_task: Option<TaskId>,
    pub(crate) hovered_stage: Option<(TaskId, StageId)>,
    pub(crate) hovered_wait_stage: Option<(TaskId, StageId)>,
    pub(crate) hovered_expected_stage: Option<(TaskId, StageId)>,
    pub(crate) last_mouse_pos: Point<Pixels>,
    pub(crate) col_widths: [f32; 8],
    pub(crate) col_visible: [bool; 8],
    pub(crate) col_order: [usize; 8],
    pub(crate) header_context_menu: Option<ColumnHeaderContextMenu>,
    pub(crate) resizing_col: Option<ColumnResizeState>,
    pub(crate) project_form: Option<ProjectFormState>,
    pub(crate) active_cell_edit: Option<ActiveCellEdit>,
    pub(crate) active_dropdown: Option<ActiveDropdown>,
    pub(crate) wait_reason_prompt: Option<WaitReasonPrompt>,
    pub(crate) stage_adjust_prompt: Option<StageAdjustPrompt>,
    pub(crate) stage_editor: Option<StageEditState>,
    pub(crate) stage_wait_editor: Option<StageWaitEditState>,
    pub(crate) active_date_picker: Option<ActiveDatePicker>,
    pub(crate) context_menu: Option<TaskContextMenu>,
    pub(crate) date_cell_menu: Option<DateCellMenu>,
    pub(crate) expected_marker_drag: Option<ExpectedMarkerDrag>,
    pub(crate) timeline_origin_x: Rc<Cell<f32>>,
    pub(crate) duplicate_prompt: Option<DuplicateTaskPrompt>,
    pub(crate) status_message: Option<String>,
    pub(crate) timeline_scale: TimelineScale,
    pub(crate) calendar_only: bool,
    pub(crate) search_input: Entity<TextInput>,
    pub(crate) search_query: String,
    pub(crate) filter_priority: Option<TaskPriority>,
    pub(crate) filter_stage: Option<StageKey>,
    pub(crate) filter_assignee: Option<String>,
    pub(crate) filter_risky_only: bool,
    pub(crate) filter_menu_open: Option<Point<Pixels>>,
    pub(crate) confirm_dialog: Option<ConfirmDialog>,
    calendar_repo: CalendarRepository,
    pub(crate) calendar: Arc<WorkCalendar>,
    pub(crate) calendar_overrides: Vec<WorkdayOverride>,
    pub(crate) calendar_sync_states: HashMap<String, CalendarSyncState>,
    pub(crate) calendar_name_input: Entity<TextInput>,
    pub(crate) calendar_url_input: Entity<TextInput>,
    pub(crate) calendar_form_error: Option<String>,
    pub(crate) calendar_syncing: bool,
    pub(crate) config: AppConfig,
    pub(crate) settings_open: bool,
    pub(crate) settings_tab: SettingsTab,
    pub(crate) recording_shortcut_id: Option<&'static str>,
    pub(crate) settings_error: Option<String>,
    pub(crate) bar_drag: Option<BarDragState>,
    pub(crate) stage_drag: Option<StageDragState>,
    pub(crate) hover_anchor: Point<Pixels>,
    pub(crate) hover_pending_task: Option<TaskId>,
    pub(crate) hover_task_timer: Option<Task<()>>,
    pub(crate) focus_handle: FocusHandle,
    _search_subscriptions: Vec<Subscription>,
    appearance_subscription: Option<Subscription>,
    window_bounds_subscription: Option<Subscription>,
    persist_task: Option<Task<()>>,
}

impl WorkspaceView {
    /// Creates the workspace view and triggers asynchronous initial loading from SQLite.
    pub fn new(
        db: Database,
        paths: AppPaths,
        config: AppConfig,
        state: AppState,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let sidebar_visible = state.sidebar_visible.unwrap_or(true);
        let sidebar_width = state
            .sidebar_width
            .unwrap_or(DEFAULT_SIDEBAR_WIDTH)
            .clamp(MIN_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH);
        let mut col_widths = state.col_widths.unwrap_or(DEFAULT_COL_WIDTHS);
        for (width, min) in col_widths.iter_mut().zip(MIN_COL_WIDTHS.iter()) {
            *width = width.clamp(*min, MAX_COL_WIDTH);
        }
        let mut col_visible = state.col_visible.unwrap_or(DEFAULT_COL_VISIBLE);
        col_visible[0] = true;
        let col_order = sanitize_col_order(state.col_order);
        let default_pane_width: f32 = col_widths
            .iter()
            .zip(col_visible.iter())
            .filter_map(|(&w, &visible)| visible.then_some(w))
            .sum();
        let table_pane_width = state
            .table_pane_width
            .unwrap_or(default_pane_width)
            .clamp(MIN_TABLE_PANE_WIDTH, MAX_TABLE_PANE_WIDTH);
        let timeline_scale = state
            .timeline_scale
            .as_deref()
            .map_or(TimelineScale::Day, TimelineScale::parse);
        let calendar_only = state.calendar_only.unwrap_or(false);
        let calendar_name_input = cx.new(|cx| TextInput::new("订阅名称（如：中国法定节假日）", cx));
        let calendar_url_input = cx.new(|cx| TextInput::new("https://… 或本地 .ics 文件路径", cx));
        let search_input = cx.new(|cx| TextInput::new("搜索任务…", cx));
        let mut search_subscriptions = Vec::new();
        search_subscriptions.push(cx.observe(&search_input, |this, input, cx| {
            let query = input.read(cx).value().to_string();
            if this.search_query != query {
                this.search_query = query;
                cx.notify();
            }
        }));
        search_subscriptions.push(cx.subscribe(&search_input, |this, input, event, cx| {
            if matches!(event, TextInputEvent::Cancel) {
                input.update(cx, |input, cx| input.set_value("", cx));
                if !this.search_query.is_empty() {
                    this.search_query.clear();
                    cx.notify();
                }
            }
        }));
        let calendar_repo = CalendarRepository::new(db.clone());
        let view = Self {
            project_repo: ProjectRepository::new(db.clone()),
            task_repo: TaskRepository::new(db),
            paths,
            state,
            projects: Vec::new(),
            project_summaries: HashMap::new(),
            selected_project_id: None,
            tasks: Vec::new(),
            task_groups: Vec::new(),
            selected_task_id: None,
            selected_task_ids: Vec::new(),
            group_name_edit: None,
            group_context_menu: None,
            sidebar_visible,
            sidebar_width,
            resizing_sidebar: None,
            transparency_slider_bounds: Rc::new(Cell::new(None)),
            dragging_transparency_slider: false,
            table_pane_width,
            resizing_split: None,
            table_h_scroll: ScrollHandle::new(),
            task_v_scroll: ScrollHandle::new(),
            dragging_table_scrollbar: None,
            timeline_h_scroll: ScrollHandle::new(),
            panning_timeline: None,
            dragging_timeline_scrollbar: None,
            hovered_timeline_task: None,
            bar_hovered_task: None,
            hovered_stage: None,
            hovered_wait_stage: None,
            hovered_expected_stage: None,
            last_mouse_pos: Point::default(),
            col_widths,
            col_visible,
            col_order,
            header_context_menu: None,
            resizing_col: None,
            project_form: None,
            active_cell_edit: None,
            active_dropdown: None,
            wait_reason_prompt: None,
            stage_adjust_prompt: None,
            stage_editor: None,
            stage_wait_editor: None,
            active_date_picker: None,
            context_menu: None,
            date_cell_menu: None,
            expected_marker_drag: None,
            timeline_origin_x: Rc::new(Cell::new(0.0)),
            duplicate_prompt: None,
            status_message: None,
            timeline_scale,
            calendar_only,
            search_input,
            search_query: String::new(),
            filter_priority: None,
            filter_stage: None,
            filter_assignee: None,
            filter_risky_only: false,
            filter_menu_open: None,
            confirm_dialog: None,
            calendar_repo,
            calendar: Arc::new(WorkCalendar::weekday_only()),
            calendar_overrides: Vec::new(),
            calendar_sync_states: HashMap::new(),
            calendar_name_input,
            calendar_url_input,
            calendar_form_error: None,
            calendar_syncing: false,
            config,
            settings_open: false,
            settings_tab: SettingsTab::Appearance,
            recording_shortcut_id: None,
            settings_error: None,
            bar_drag: None,
            stage_drag: None,
            hover_anchor: Point::default(),
            hover_pending_task: None,
            hover_task_timer: None,
            focus_handle: cx.focus_handle(),
            _search_subscriptions: search_subscriptions,
            appearance_subscription: None,
            window_bounds_subscription: None,
            persist_task: None,
        };
        view.bootstrap_data(cx);
        view
    }

    /// Stores the live system-appearance observer subscription owned by the workspace.
    pub fn set_appearance_subscription(&mut self, subscription: Subscription) {
        self.appearance_subscription = Some(subscription);
    }

    /// Current horizontal pixels per day based on the active timeline scale.
    pub(crate) fn day_width(&self) -> f32 {
        self.timeline_scale.day_width()
    }

    /// Returns tasks matching the active search query and filter controls.
    pub(crate) fn visible_tasks(&self) -> Vec<&GanttTask> {
        self.tasks
            .iter()
            .filter(|task| self.task_matches_filters(task))
            .collect()
    }

    /// Whether any search/filter control is narrowing the task list.
    pub(crate) fn filters_active(&self) -> bool {
        !self.search_query.trim().is_empty()
            || self.filter_priority.is_some()
            || self.filter_stage.is_some()
            || self.filter_assignee.is_some()
            || self.filter_risky_only
    }

    fn task_matches_filters(&self, task: &GanttTask) -> bool {
        let query = self.search_query.trim().to_lowercase();
        if !query.is_empty() {
            let stage_assignees: String = task
                .stages
                .iter()
                .filter(|stage| !stage.skipped && !stage.assignees.is_empty())
                .map(|stage| format_assignees(&stage.assignees))
                .collect::<Vec<_>>()
                .join(" ");
            let group_name = task
                .group_id
                .and_then(|gid| self.task_groups.iter().find(|g| g.id == gid))
                .map_or("", |g| g.name.as_str());
            let haystack = format!(
                "{} {} {} {}",
                task.title.to_lowercase(),
                format_assignees(&task.assignees).to_lowercase(),
                stage_assignees.to_lowercase(),
                group_name.to_lowercase(),
            );
            if !haystack.contains(&query) {
                return false;
            }
        }
        if let Some(priority) = self.filter_priority
            && task.priority != priority
        {
            return false;
        }
        if let Some(stage_key) = self.filter_stage {
            let current_key = task.current_stage().map(|stage| stage.stage_key);
            if current_key != Some(stage_key) {
                return false;
            }
        }
        if let Some(assignee) = &self.filter_assignee {
            let matches_task = task
                .assignees
                .iter()
                .any(|item| item.eq_ignore_ascii_case(assignee));
            let matches_stage = task.stages.iter().any(|stage| {
                !stage.skipped
                    && stage
                        .assignees
                        .iter()
                        .any(|item| item.eq_ignore_ascii_case(assignee))
            });
            if !matches_task && !matches_stage {
                return false;
            }
        }
        !self.filter_risky_only || task.is_launch_at_risk()
    }

    /// Persists the current workspace layout state to `state.json`.
    pub(crate) fn persist_ui_state(&mut self, cx: &mut Context<'_, Self>) {
        self.state.sidebar_visible = Some(self.sidebar_visible);
        self.state.sidebar_width = Some(self.sidebar_width);
        self.state.table_pane_width = Some(self.table_pane_width);
        self.state.col_widths = Some(self.col_widths);
        self.state.col_visible = Some(self.col_visible);
        self.state.col_order = Some(self.col_order);
        self.state.timeline_scale = Some(self.timeline_scale.as_str().to_string());
        self.state.calendar_only = Some(self.calendar_only);
        let state_snapshot = self.state.clone();
        let state_path = self.paths.state_file();
        let executor = cx.background_executor().clone();
        self.persist_task = Some(cx.background_executor().spawn(async move {
            executor.timer(Duration::from_millis(250)).await;
            if let Err(err) = state_snapshot.save(&state_path) {
                error!(error = %err, "failed to persist state.json");
            }
        }));
    }

    /// Returns the currently selected project, if any.
    pub(crate) fn active_project(&self) -> Option<&Project> {
        let id = self.selected_project_id?;
        self.projects.iter().find(|project| project.id == id)
    }

    fn bootstrap_data(&self, cx: &mut Context<'_, Self>) {
        let project_repo = self.project_repo.clone();
        let task_repo = self.task_repo.clone();
        let calendar_repo = self.calendar_repo.clone();
        let calendar_config = self.config.clone();
        let preferred_id = self.state.last_project_id.map(ProjectId);

        cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move {
                    let projects = project_repo.list()?;
                    let summaries = project_repo.list_task_summaries()?;
                    let selected_id = preferred_id
                        .filter(|id| projects.iter().any(|p| p.id == *id))
                        .or_else(|| projects.first().map(|p| p.id));
                    let (tasks, groups) = match selected_id {
                        Some(id) => (
                            task_repo.list_by_project(id)?,
                            task_repo.list_groups_by_project(id)?,
                        ),
                        None => (Vec::new(), Vec::new()),
                    };
                    let events = calendar_repo.load_events()?;
                    let overrides = calendar_repo.load_overrides()?;
                    let sync_states = calendar_repo.load_sync_states()?;
                    let filtered = filter_calendar_events(events, &calendar_config);
                    let calendar = WorkCalendar::new(filtered, overrides.clone());
                    Ok::<_, flux_storage::StorageError>((
                        projects,
                        summaries,
                        selected_id,
                        tasks,
                        groups,
                        calendar,
                        overrides,
                        sync_states,
                    ))
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                match loaded {
                    Ok((
                        projects,
                        summaries,
                        selected_id,
                        tasks,
                        groups,
                        calendar,
                        overrides,
                        sync_states,
                    )) => {
                        this.projects = projects;
                        this.project_summaries = summaries;
                        this.selected_project_id = selected_id;
                        this.tasks = tasks;
                        this.task_groups = groups;
                        this.calendar = Arc::new(calendar);
                        this.calendar_overrides = overrides;
                        this.calendar_sync_states = sync_states;
                        this.selected_task_ids.clear();
                        this.status_message = None;
                        this.scroll_timeline_to_default();
                        this.sync_calendars(false, cx);
                    }
                    Err(err) => {
                        error!(error = %err, "failed to load projects from sqlite");
                        this.status_message = Some("加载数据失败，请重试".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Returns the calendar scope used for a task (project + task overrides).
    pub(crate) fn scope_for_task(task: &GanttTask) -> WorkScope {
        WorkScope::task(task.project_id, task.id)
    }

    /// Returns the calendar scope for a task id, falling back to the selected project.
    pub(crate) fn scope_for_task_id(&self, task_id: TaskId) -> WorkScope {
        self.tasks
            .iter()
            .find(|task| task.id == task_id)
            .map_or_else(
                || WorkScope::project(self.selected_project_id.unwrap_or(ProjectId(0))),
                |task| WorkScope::task(task.project_id, task.id),
            )
    }

    /// Reloads cached calendar events, overrides, and sync states from SQLite.
    pub(crate) fn reload_calendar(&mut self, cx: &mut Context<'_, Self>) {
        let repo = self.calendar_repo.clone();
        let config = self.config.clone();
        cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move {
                    let events = repo.load_events()?;
                    let overrides = repo.load_overrides()?;
                    let sync_states = repo.load_sync_states()?;
                    let filtered = filter_calendar_events(events, &config);
                    let calendar = WorkCalendar::new(filtered, overrides.clone());
                    Ok::<_, flux_storage::StorageError>((calendar, overrides, sync_states))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match loaded {
                    Ok((calendar, overrides, sync_states)) => {
                        this.calendar = Arc::new(calendar);
                        this.calendar_overrides = overrides;
                        this.calendar_sync_states = sync_states;
                    }
                    Err(err) => {
                        error!(error = %err, "failed to reload calendar data");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn subscription_needs_sync(&self, subscription_id: &str, now: i64) -> bool {
        match self.calendar_sync_states.get(subscription_id) {
            None => true,
            Some(state) => {
                state.last_synced_at <= 0 || now.saturating_sub(state.last_synced_at) >= 86_400
            }
        }
    }

    /// Synchronizes enabled calendar subscriptions in the background.
    ///
    /// When `force` is `false`, only subscriptions that have never synced or
    /// whose cache is older than 24 hours are refreshed.
    pub(crate) fn sync_calendars(&mut self, force: bool, cx: &mut Context<'_, Self>) {
        if self.calendar_syncing || self.config.calendar_subscriptions.is_empty() {
            return;
        }
        let now = now_unix_seconds();
        let subscriptions: Vec<CalendarSubscription> = self
            .config
            .calendar_subscriptions
            .iter()
            .filter(|subscription| subscription.enabled)
            .filter(|subscription| force || self.subscription_needs_sync(&subscription.id, now))
            .cloned()
            .collect();
        if subscriptions.is_empty() {
            return;
        }
        self.calendar_syncing = true;
        cx.notify();
        let repo = self.calendar_repo.clone();
        let today = SimpleDate::today();
        let window_start =
            SimpleDate::new(today.year() - 1, 1, 1).unwrap_or_else(|| today.add_days(-366));
        let window_end =
            SimpleDate::new(today.year() + 2, 12, 31).unwrap_or_else(|| today.add_days(730));

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    for subscription in &subscriptions {
                        match sync_subscription(subscription, window_start, window_end) {
                            Ok(events) => {
                                if let Err(err) =
                                    repo.replace_subscription_events(&subscription.id, &events)
                                {
                                    error!(error = %err, subscription = %subscription.id, "failed to cache calendar events");
                                    let _ = repo.record_sync_error(&subscription.id, &err.to_string());
                                } else if let Err(err) =
                                    repo.record_sync_success(&subscription.id, now)
                                {
                                    error!(error = %err, subscription = %subscription.id, "failed to record calendar sync state");
                                }
                            }
                            Err(err) => {
                                let message = err.to_string();
                                error!(error = %message, subscription = %subscription.id, "calendar subscription sync failed");
                                let _ = repo.record_sync_error(&subscription.id, &message);
                            }
                        }
                    }
                    let events = repo.load_events()?;
                    let overrides = repo.load_overrides()?;
                    let sync_states = repo.load_sync_states()?;
                    Ok::<_, flux_storage::StorageError>((events, overrides, sync_states))
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                this.calendar_syncing = false;
                match result {
                    Ok((events, overrides, sync_states)) => {
                        let filtered = filter_calendar_events(events, &this.config);
                        this.calendar = Arc::new(WorkCalendar::new(filtered, overrides.clone()));
                        this.calendar_overrides = overrides;
                        this.calendar_sync_states = sync_states;
                    }
                    Err(err) => {
                        error!(error = %err, "failed to reload calendar after sync");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Adds a calendar subscription from the Settings form.
    pub(crate) fn add_calendar_subscription(&mut self, cx: &mut Context<'_, Self>) {
        let name = self.calendar_name_input.read(cx).value().trim().to_string();
        let url = self.calendar_url_input.read(cx).value().trim().to_string();
        if url.is_empty() {
            self.calendar_form_error = Some("请填写 .ics 地址或本地文件路径".into());
            cx.notify();
            return;
        }
        let name = if name.is_empty() {
            "未命名日历".to_string()
        } else {
            name
        };
        let mut suffix = 0_u32;
        let mut id = format!("sub-{}", now_unix_seconds());
        while self
            .config
            .calendar_subscriptions
            .iter()
            .any(|subscription| subscription.id == id)
        {
            suffix = suffix.saturating_add(1);
            id = format!("sub-{}-{suffix}", now_unix_seconds());
        }
        self.config
            .calendar_subscriptions
            .push(CalendarSubscription::new(id, name, url));
        self.calendar_name_input
            .update(cx, |input, cx| input.set_value("", cx));
        self.calendar_url_input
            .update(cx, |input, cx| input.set_value("", cx));
        self.calendar_form_error = None;
        self.persist_config(cx);
        self.sync_calendars(true, cx);
        cx.notify();
    }

    /// Removes a calendar subscription and its cached events.
    pub(crate) fn remove_calendar_subscription(&mut self, id: &str, cx: &mut Context<'_, Self>) {
        let id = id.to_string();
        self.config
            .calendar_subscriptions
            .retain(|subscription| subscription.id != id);
        self.calendar_sync_states.remove(&id);
        self.persist_config(cx);
        let repo = self.calendar_repo.clone();
        cx.spawn(async move |_this, cx| {
            let _ = cx
                .background_executor()
                .spawn(async move { repo.remove_subscription_events(&id) })
                .await;
        })
        .detach();
        self.reload_calendar(cx);
        cx.notify();
    }

    /// Enables or disables a calendar subscription.
    pub(crate) fn toggle_calendar_subscription(&mut self, id: &str, cx: &mut Context<'_, Self>) {
        if let Some(subscription) = self
            .config
            .calendar_subscriptions
            .iter_mut()
            .find(|subscription| subscription.id == id)
        {
            subscription.enabled = !subscription.enabled;
            let enabled = subscription.enabled;
            self.persist_config(cx);
            self.reload_calendar(cx);
            if enabled {
                self.sync_calendars(false, cx);
            }
            cx.notify();
        }
    }

    /// Cycles the default event role of a subscription (rest → work → display).
    pub(crate) fn cycle_calendar_subscription_role(
        &mut self,
        id: &str,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(subscription) = self
            .config
            .calendar_subscriptions
            .iter_mut()
            .find(|subscription| subscription.id == id)
        {
            subscription.role = match subscription.role {
                CalendarSubscriptionRole::Rest => CalendarSubscriptionRole::Work,
                CalendarSubscriptionRole::Work => CalendarSubscriptionRole::Display,
                CalendarSubscriptionRole::Display => CalendarSubscriptionRole::Rest,
            };
            self.persist_config(cx);
            self.sync_calendars(true, cx);
            cx.notify();
        }
    }

    /// Saves a task-level manual workday override and refreshes the calendar.
    pub(crate) fn add_task_override(
        &mut self,
        task_id: TaskId,
        effect: OverrideEffect,
        start: SimpleDate,
        end: SimpleDate,
        note: String,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(project_id) = self
            .tasks
            .iter()
            .find(|task| task.id == task_id)
            .map(|task| task.project_id)
            .or(self.selected_project_id)
        else {
            return;
        };
        self.date_cell_menu = None;
        let repo = self.calendar_repo.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    repo.add_override(Some(project_id), Some(task_id), start, end, effect, &note)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(_) => {
                        this.status_message = None;
                        this.reload_calendar(cx);
                    }
                    Err(err) => {
                        error!(error = %err, "failed to add workday override");
                        this.status_message = Some("保存工作日覆盖失败，请重试".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Deletes a manual workday override and refreshes the calendar.
    pub(crate) fn delete_workday_override(&mut self, id: i64, cx: &mut Context<'_, Self>) {
        let repo = self.calendar_repo.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { repo.delete_override(id) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Err(err) = result {
                    error!(error = %err, "failed to delete workday override");
                    this.status_message = Some("删除工作日覆盖失败，请重试".into());
                } else {
                    this.reload_calendar(cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn selected_project(&self) -> Option<&Project> {
        let id = self.selected_project_id?;
        self.projects.iter().find(|p| p.id == id)
    }

    pub(crate) fn select_project(&mut self, project_id: ProjectId, cx: &mut Context<'_, Self>) {
        if self.selected_project_id == Some(project_id) {
            return;
        }
        self.selected_project_id = Some(project_id);
        self.selected_task_id = None;
        self.selected_task_ids.clear();
        self.group_name_edit = None;
        self.group_context_menu = None;
        self.hovered_timeline_task = None;
        self.bar_hovered_task = None;
        self.hovered_stage = None;
        self.hovered_wait_stage = None;
        self.hovered_expected_stage = None;
        self.stage_editor = None;
        self.stage_wait_editor = None;
        self.date_cell_menu = None;
        self.expected_marker_drag = None;
        self.duplicate_prompt = None;
        self.clear_all_popovers();
        self.active_cell_edit = None;
        self.status_message = None;
        self.task_v_scroll.set_offset(point(px(0.0), px(0.0)));
        let cur = self.timeline_h_scroll.offset();
        self.timeline_h_scroll.set_offset(point(cur.x, px(0.0)));
        self.persist_selected_project(project_id, cx);
        self.reload_tasks_for(project_id, cx);
        cx.notify();
    }

    pub(crate) fn clear_task_selection(&mut self) {
        self.selected_task_id = None;
        self.selected_task_ids.clear();
    }

    fn clear_all_popovers(&mut self) {
        self.active_dropdown = None;
        self.wait_reason_prompt = None;
        self.stage_adjust_prompt = None;
        self.active_date_picker = None;
        self.context_menu = None;
        self.group_context_menu = None;
        self.header_context_menu = None;
        self.filter_menu_open = None;
        self.date_cell_menu = None;
    }

    pub(crate) fn toggle_column_visibility(
        &mut self,
        col_index: usize,
        cx: &mut Context<'_, Self>,
    ) {
        // Column 0 (`任务名称`) is always kept visible.
        if col_index == 0 || col_index >= self.col_visible.len() {
            return;
        }
        let was_visible = self.col_visible[col_index];
        self.col_visible[col_index] = !was_visible;
        let col_w = self.col_widths[col_index];
        let total = self.total_table_columns_width();
        if was_visible {
            self.table_pane_width = self.table_pane_width.min(total).max(MIN_TABLE_PANE_WIDTH);
        } else {
            self.table_pane_width = (self.table_pane_width + col_w)
                .min(total)
                .clamp(MIN_TABLE_PANE_WIDTH, MAX_TABLE_PANE_WIDTH);
        }
        let max_scroll = (total - self.table_pane_width).max(0.0);
        let cur_scroll = (-f32::from(self.table_h_scroll.offset().x)).clamp(0.0, max_scroll);
        self.table_h_scroll
            .set_offset(point(px(-cur_scroll), px(0.0)));
        self.persist_ui_state(cx);
        register_app_menus(cx, Some(self.col_visible));
        cx.notify();
    }

    fn reload_tasks_for(&self, project_id: ProjectId, cx: &mut Context<'_, Self>) {
        let task_repo = self.task_repo.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let tasks = task_repo.list_by_project(project_id)?;
                    let groups = task_repo.list_groups_by_project(project_id)?;
                    Ok::<_, flux_storage::StorageError>((tasks, groups))
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                if this.selected_project_id != Some(project_id) {
                    return;
                }
                match result {
                    Ok((tasks, groups)) => {
                        this.tasks = tasks;
                        this.task_groups = groups;
                        this.selected_task_ids.clear();
                        this.status_message = None;
                        this.scroll_timeline_to_default();
                    }
                    Err(err) => {
                        error!(error = %err, "failed to load tasks for project");
                        this.status_message = Some("加载任务失败，请重试".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn persist_selected_project(&mut self, project_id: ProjectId, cx: &mut Context<'_, Self>) {
        self.state.last_project_id = Some(project_id.as_i64());
        self.persist_ui_state(cx);
    }

    pub(crate) fn open_create_project_form(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let color = PROJECT_COLORS[self.projects.len() % PROJECT_COLORS.len()];
        self.open_project_form(
            ProjectFormMode::Create,
            "",
            "",
            "",
            "",
            None,
            color,
            window,
            cx,
        );
    }

    pub(crate) fn open_edit_project_form(
        &mut self,
        project_id: ProjectId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(project) = self.projects.iter().find(|p| p.id == project_id).cloned() else {
            return;
        };
        self.open_project_form(
            ProjectFormMode::Edit(project_id),
            &project.name,
            &project.description,
            &project.current_version,
            &project.next_version,
            project.next_release_date,
            project.color_hex,
            window,
            cx,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn open_project_form(
        &mut self,
        mode: ProjectFormMode,
        name: &str,
        description: &str,
        current_version: &str,
        next_version: &str,
        next_release_date: Option<SimpleDate>,
        color_hex: u32,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let name_input = cx.new(|cx| {
            let mut input = TextInput::new("输入项目名称...", cx);
            input.set_value(name, cx);
            input
        });
        let desc_input = cx.new(|cx| {
            let mut input = TextInput::new("项目简介（可选）", cx);
            input.set_value(description, cx);
            input
        });
        let current_version_input = cx.new(|cx| {
            let mut input = TextInput::new("当前版本号（如 v1.0.0）", cx);
            input.set_value(current_version, cx);
            input
        });
        let next_version_input = cx.new(|cx| {
            let mut input = TextInput::new("下个版本号（如 v1.1.0）", cx);
            input.set_value(next_version, cx);
            input
        });

        let subs =
            vec![
                cx.subscribe_in(
                    &name_input,
                    window,
                    |this, _, event, window, cx| match event {
                        TextInputEvent::Submit => this.submit_project_form(cx),
                        TextInputEvent::Cancel => this.close_project_form(cx),
                        TextInputEvent::NextField => this.focus_project_form_field(1, window, cx),
                        TextInputEvent::PrevField => this.focus_project_form_field(3, window, cx),
                    },
                ),
                cx.subscribe_in(
                    &desc_input,
                    window,
                    |this, _, event, window, cx| match event {
                        TextInputEvent::Submit => this.submit_project_form(cx),
                        TextInputEvent::Cancel => this.close_project_form(cx),
                        TextInputEvent::NextField => this.focus_project_form_field(2, window, cx),
                        TextInputEvent::PrevField => this.focus_project_form_field(0, window, cx),
                    },
                ),
                cx.subscribe_in(
                    &current_version_input,
                    window,
                    |this, _, event, window, cx| match event {
                        TextInputEvent::Submit => this.submit_project_form(cx),
                        TextInputEvent::Cancel => this.close_project_form(cx),
                        TextInputEvent::NextField => this.focus_project_form_field(3, window, cx),
                        TextInputEvent::PrevField => this.focus_project_form_field(1, window, cx),
                    },
                ),
                cx.subscribe_in(&next_version_input, window, |this, _, event, window, cx| {
                    match event {
                        TextInputEvent::Submit => this.submit_project_form(cx),
                        TextInputEvent::Cancel => this.close_project_form(cx),
                        TextInputEvent::NextField => this.focus_project_form_field(0, window, cx),
                        TextInputEvent::PrevField => this.focus_project_form_field(2, window, cx),
                    }
                }),
            ];

        let focus_handle = name_input.read(cx).focus_handle(cx);
        name_input.update(cx, TextInput::select_all_text);
        window.focus(&focus_handle, cx);
        self.project_form = Some(ProjectFormState {
            mode,
            name_input,
            desc_input,
            current_version_input,
            next_version_input,
            next_release_date,
            release_picker_month: None,
            color_hex,
            error: None,
            _subscriptions: subs,
        });
        cx.notify();
    }

    fn focus_project_form_field(
        &self,
        field_index: usize,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(form) = &self.project_form else {
            return;
        };
        let target = match field_index {
            0 => &form.name_input,
            1 => &form.desc_input,
            2 => &form.current_version_input,
            _ => &form.next_version_input,
        };
        let handle = target.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    }

    pub(crate) fn toggle_project_release_picker(&mut self, cx: &mut Context<'_, Self>) {
        if let Some(form) = &mut self.project_form {
            if form.release_picker_month.is_some() {
                form.release_picker_month = None;
            } else {
                let base = form
                    .next_release_date
                    .unwrap_or_else(SimpleDate::today)
                    .first_of_month();
                form.release_picker_month = Some(base);
            }
            cx.notify();
        }
    }

    pub(crate) fn shift_project_release_month(&mut self, delta: i32, cx: &mut Context<'_, Self>) {
        if let Some(form) = &mut self.project_form
            && let Some(month) = &mut form.release_picker_month
        {
            *month = month.add_months(delta).first_of_month();
            cx.notify();
        }
    }

    pub(crate) fn pick_project_release_date(
        &mut self,
        date: Option<SimpleDate>,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(form) = &mut self.project_form {
            form.next_release_date = date;
            form.release_picker_month = None;
            cx.notify();
        }
    }

    pub(crate) fn set_project_form_color(&mut self, color_hex: u32, cx: &mut Context<'_, Self>) {
        if let Some(form) = &mut self.project_form {
            form.color_hex = color_hex;
            cx.notify();
        }
    }

    pub(crate) fn close_project_form(&mut self, cx: &mut Context<'_, Self>) {
        self.project_form = None;
        cx.notify();
    }

    pub(crate) fn submit_project_form(&mut self, cx: &mut Context<'_, Self>) {
        let Some(form) = &self.project_form else {
            return;
        };
        let name = form.name_input.read(cx).value().trim().to_string();
        if name.is_empty() {
            if let Some(form) = &mut self.project_form {
                form.error = Some("项目名称不能为空".into());
            }
            cx.notify();
            return;
        }
        if let Some(form) = &mut self.project_form {
            form.error = None;
        }
        let Some(form) = &self.project_form else {
            return;
        };
        let description = form.desc_input.read(cx).value().trim().to_string();
        let current_version = form
            .current_version_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let next_version = form.next_version_input.read(cx).value().trim().to_string();
        let next_release_date = form.next_release_date;
        let color_hex = form.color_hex;
        let project_repo = self.project_repo.clone();

        match form.mode {
            ProjectFormMode::Create => {
                let payload = NewProject {
                    name,
                    description,
                    color_hex,
                    current_version,
                    next_version,
                    next_release_date,
                };
                self.project_form = None;
                cx.spawn(async move |this, cx| {
                    let result = cx
                        .background_executor()
                        .spawn(async move {
                            let created = project_repo.create(&payload)?;
                            let list = project_repo.list()?;
                            Ok::<_, flux_storage::StorageError>((created, list))
                        })
                        .await;

                    let _ = this.update(cx, |this, cx| {
                        match result {
                            Ok((created, list)) => {
                                this.projects = list;
                                this.selected_project_id = Some(created.id);
                                this.tasks = Vec::new();
                                this.status_message = None;
                                this.persist_selected_project(created.id, cx);
                            }
                            Err(err) => {
                                error!(error = %err, "failed to create project");
                                this.status_message = Some("创建项目失败，请重试".into());
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            ProjectFormMode::Edit(project_id) => {
                let payload = UpdateProject {
                    name,
                    description,
                    color_hex,
                    current_version,
                    next_version,
                    next_release_date,
                };
                self.project_form = None;
                cx.spawn(async move |this, cx| {
                    let result = cx
                        .background_executor()
                        .spawn(async move {
                            project_repo.update(project_id, &payload)?;
                            project_repo.list()
                        })
                        .await;

                    let _ = this.update(cx, |this, cx| {
                        match result {
                            Ok(list) => {
                                this.projects = list;
                                this.status_message = None;
                            }
                            Err(err) => {
                                error!(error = %err, "failed to update project");
                                this.status_message = Some("更新项目失败，请重试".into());
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
        }
        cx.notify();
    }

    pub(crate) fn delete_project(&mut self, project_id: ProjectId, cx: &mut Context<'_, Self>) {
        self.project_form = None;
        let project_repo = self.project_repo.clone();
        let task_repo = self.task_repo.clone();

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    project_repo.delete(project_id)?;
                    let list = project_repo.list()?;
                    let next_id = list.first().map(|p| p.id);
                    let (tasks, groups) = match next_id {
                        Some(id) => (
                            task_repo.list_by_project(id)?,
                            task_repo.list_groups_by_project(id)?,
                        ),
                        None => (Vec::new(), Vec::new()),
                    };
                    Ok::<_, flux_storage::StorageError>((list, next_id, tasks, groups))
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok((list, next_id, tasks, groups)) => {
                        this.projects = list;
                        this.selected_project_id = next_id;
                        this.selected_task_id = None;
                        this.selected_task_ids.clear();
                        this.tasks = tasks;
                        this.task_groups = groups;
                        this.clear_all_popovers();
                        this.active_cell_edit = None;
                        this.status_message = None;
                        if let Some(id) = next_id {
                            this.persist_selected_project(id, cx);
                        }
                    }
                    Err(err) => {
                        error!(error = %err, "failed to delete project");
                        this.status_message = Some("删除项目失败，请重试".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn reorder_project(
        &mut self,
        source_id: ProjectId,
        target_id: ProjectId,
        cx: &mut Context<'_, Self>,
    ) {
        if source_id == target_id {
            return;
        }
        let Some(from_idx) = self.projects.iter().position(|p| p.id == source_id) else {
            return;
        };
        let Some(to_idx) = self.projects.iter().position(|p| p.id == target_id) else {
            return;
        };

        let moved = self.projects.remove(from_idx);
        self.projects.insert(to_idx, moved);

        let ordered_ids: Vec<ProjectId> = self.projects.iter().map(|p| p.id).collect();
        let project_repo = self.project_repo.clone();

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { project_repo.reorder(&ordered_ids) })
                .await;

            if let Err(err) = result {
                error!(error = %err, "failed to persist project order");
                let _ = this.update(cx, |this, cx| {
                    this.status_message = Some("保存排序失败，请重试".into());
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn toggle_sidebar(&mut self, cx: &mut Context<'_, Self>) {
        self.sidebar_visible = !self.sidebar_visible;
        self.persist_ui_state(cx);
        register_app_menus(cx, Some(self.col_visible));
        cx.notify();
    }

    /// Switches the timeline density while preserving the left-most visible date.
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    pub(crate) fn set_timeline_scale(&mut self, scale: TimelineScale, cx: &mut Context<'_, Self>) {
        if self.timeline_scale == scale {
            return;
        }
        let old_width = self.day_width();
        let offset = self.timeline_h_scroll.offset();
        let old_scroll = (-f32::from(offset.x)).max(0.0);
        let viewed_days = (old_scroll / old_width).round() as i64;
        self.timeline_scale = scale;
        let new_width = self.day_width();
        let (_, total_days) = self.compute_timeline_window();
        let total_w = (total_days as f32) * new_width;
        let max_scroll = (total_w - 240.0).max(0.0);
        let next_scroll = ((viewed_days as f32) * new_width).clamp(0.0, max_scroll);
        self.timeline_h_scroll
            .set_offset(point(px(-next_scroll), px(0.0)));
        self.persist_ui_state(cx);
        register_app_menus(cx, Some(self.col_visible));
        cx.notify();
    }

    pub(crate) fn toggle_filter_menu(
        &mut self,
        position: Point<Pixels>,
        cx: &mut Context<'_, Self>,
    ) {
        if self.group_name_edit.is_some() {
            self.commit_group_name_edit(cx);
        }
        self.clear_task_selection();
        if self.filter_menu_open.is_some() {
            self.filter_menu_open = None;
        } else {
            self.clear_all_popovers();
            self.filter_menu_open = Some(position);
        }
        cx.notify();
    }

    pub(crate) fn clear_task_filters(&mut self, cx: &mut Context<'_, Self>) {
        self.filter_priority = None;
        self.filter_stage = None;
        self.filter_assignee = None;
        self.filter_risky_only = false;
        self.search_query.clear();
        self.search_input
            .update(cx, |input, cx| input.set_value("", cx));
        cx.notify();
    }

    pub(crate) fn all_assignees(&self) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for task in &self.tasks {
            for assignee in &task.assignees {
                if !names.iter().any(|n| n.eq_ignore_ascii_case(assignee)) {
                    names.push(assignee.clone());
                }
            }
            for stage in &task.stages {
                if stage.skipped {
                    continue;
                }
                for assignee in &stage.assignees {
                    if !names.iter().any(|n| n.eq_ignore_ascii_case(assignee)) {
                        names.push(assignee.clone());
                    }
                }
            }
        }
        names.sort();
        names
    }

    pub(crate) fn close_inspector(&mut self, cx: &mut Context<'_, Self>) {
        self.selected_task_id = None;
        self.selected_task_ids.clear();
        self.date_cell_menu = None;
        cx.notify();
    }

    pub(crate) fn is_task_selected(&self, task_id: TaskId) -> bool {
        self.selected_task_id == Some(task_id) || self.selected_task_ids.contains(&task_id)
    }

    pub(crate) fn select_task(&mut self, task_id: TaskId, cx: &mut Context<'_, Self>) {
        if self.selected_task_id != Some(task_id)
            || self.selected_task_ids.len() != 1
            || self.selected_task_ids.first() != Some(&task_id)
        {
            self.selected_task_id = Some(task_id);
            self.selected_task_ids = vec![task_id];
            self.date_cell_menu = None;
            cx.notify();
        }
    }

    /// Selects all visible tasks belonging to `group_id`.
    pub(crate) fn select_group_tasks(&mut self, group_id: TaskGroupId, cx: &mut Context<'_, Self>) {
        if self.active_cell_edit.is_some() {
            self.commit_cell_edit(cx);
        }
        if self.group_name_edit.is_some() {
            self.commit_group_name_edit(cx);
        }
        self.clear_all_popovers();
        let ids: Vec<TaskId> = self
            .visible_tasks()
            .into_iter()
            .filter(|t| t.group_id == Some(group_id))
            .map(|t| t.id)
            .collect();
        self.selected_task_id = ids.last().copied();
        self.selected_task_ids = ids;
        cx.notify();
    }

    /// Handles a left-click on a task row with macOS selection semantics:
    /// - `Cmd + Click`: toggle membership in the multi-selection.
    /// - `Shift + Click`: select contiguous visible range from anchor to `task_id`.
    /// - Plain click: select only `task_id`.
    pub(crate) fn click_task_row(
        &mut self,
        task_id: TaskId,
        cmd_held: bool,
        shift_held: bool,
        cx: &mut Context<'_, Self>,
    ) {
        if self.group_name_edit.is_some() {
            self.commit_group_name_edit(cx);
        }
        if self.active_cell_edit.is_some() {
            self.commit_cell_edit(cx);
        }
        self.clear_all_popovers();

        if shift_held {
            let visible_ids: Vec<TaskId> = self.visible_tasks().iter().map(|t| t.id).collect();
            if let Some(anchor) = self.selected_task_id
                && let Some(a_idx) = visible_ids.iter().position(|id| *id == anchor)
                && let Some(b_idx) = visible_ids.iter().position(|id| *id == task_id)
            {
                let (lo, hi) = if a_idx <= b_idx {
                    (a_idx, b_idx)
                } else {
                    (b_idx, a_idx)
                };
                self.selected_task_ids = visible_ids[lo..=hi].to_vec();
                self.selected_task_id = Some(task_id);
                cx.notify();
                return;
            }
        }

        if cmd_held {
            if let Some(pos) = self.selected_task_ids.iter().position(|id| *id == task_id) {
                self.selected_task_ids.remove(pos);
                if self.selected_task_id == Some(task_id) {
                    self.selected_task_id = self.selected_task_ids.last().copied();
                }
            } else {
                self.selected_task_ids.push(task_id);
                self.selected_task_id = Some(task_id);
            }
            cx.notify();
            return;
        }

        self.selected_task_id = Some(task_id);
        self.selected_task_ids = vec![task_id];
        cx.notify();
    }

    pub(crate) fn open_date_cell_menu(
        &mut self,
        task_id: TaskId,
        date: SimpleDate,
        position: Point<Pixels>,
        cx: &mut Context<'_, Self>,
    ) {
        if self.active_cell_edit.is_some() {
            self.commit_cell_edit(cx);
        }
        if self.group_name_edit.is_some() {
            self.commit_group_name_edit(cx);
        }
        self.clear_all_popovers();
        self.selected_task_id = Some(task_id);
        self.selected_task_ids = vec![task_id];
        self.date_cell_menu = Some(DateCellMenu {
            task_id,
            date,
            position,
        });
        cx.notify();
    }

    pub(crate) fn close_date_cell_menu(&mut self, cx: &mut Context<'_, Self>) {
        if self.date_cell_menu.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn set_stage_planned_end(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        planned_end: Option<SimpleDate>,
        cx: &mut Context<'_, Self>,
    ) {
        self.date_cell_menu = None;
        let planned_end = planned_end.map(|date| {
            let scope = self.scope_for_task_id(task_id);
            self.calendar.next_workday_on_or_after(date, scope)
        });
        if planned_end.is_some() {
            self.selected_task_id = Some(task_id);
        }
        self.update_stage_plan_async(task_id, stage_id, planned_end, cx);
    }

    pub(crate) fn start_expected_marker_drag(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        date: SimpleDate,
        start_x: f32,
        cx: &mut Context<'_, Self>,
    ) {
        self.clear_all_popovers();
        self.selected_task_id = Some(task_id);
        self.expected_marker_drag = Some(ExpectedMarkerDrag {
            task_id,
            stage_id,
            original_date: date,
            current_date: date,
            start_x,
        });
        cx.notify();
    }

    /// Starts inline editing directly inside an existing task cell.
    pub(crate) fn begin_task_cell_edit(
        &mut self,
        task_id: TaskId,
        field: EditableField,
        anchor_pos: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.active_cell_edit.is_some() {
            self.commit_cell_edit(cx);
        }
        if self.group_name_edit.is_some() {
            self.commit_group_name_edit(cx);
        }
        self.clear_all_popovers();
        self.selected_task_id = Some(task_id);
        self.selected_task_ids = vec![task_id];

        let Some(task) = self.tasks.iter().find(|t| t.id == task_id).cloned() else {
            return;
        };

        let (initial, placeholder) = match field {
            EditableField::Title => (task.title, "任务名称"),
            EditableField::Assignees => (task.assignees.join(", "), ""),
            EditableField::Dependencies => (task.dependencies.join(", "), ""),
        };

        self.activate_cell_input(
            CellEditTarget::Existing(task_id, field),
            &initial,
            placeholder,
            anchor_pos,
            window,
            cx,
        );
    }

    /// Starts inline editing directly inside a clicked blank row's title cell.
    pub(crate) fn begin_blank_row_edit(
        &mut self,
        blank_row_index: usize,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let committing_new_row = self.active_cell_edit.as_ref().is_some_and(|edit| {
            matches!(edit.target, CellEditTarget::NewRowTitle(_))
                && !edit.input.read(cx).value().trim().is_empty()
        });

        if self.active_cell_edit.is_some() {
            self.commit_cell_edit(cx);
        }
        if self.group_name_edit.is_some() {
            self.commit_group_name_edit(cx);
        }
        self.clear_all_popovers();
        self.clear_task_selection();

        // Committing a non-empty blank row inserts a task above the blank rows,
        // shifting all subsequent blank row indices down by 1.
        let target_index = if committing_new_row {
            blank_row_index.saturating_sub(1)
        } else {
            blank_row_index
        };

        self.activate_cell_input(
            CellEditTarget::NewRowTitle(target_index),
            "",
            "",
            None,
            window,
            cx,
        );
    }

    fn activate_cell_input(
        &mut self,
        target: CellEditTarget,
        initial: &str,
        placeholder: &'static str,
        anchor_pos: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let is_multi_tag = matches!(
            target,
            CellEditTarget::Existing(_, field) if field.is_multi_tag()
        );
        let input = cx.new(|cx| {
            let mut field = TextInput::new_in_cell(placeholder, cx);
            field.set_dedup_delimited(is_multi_tag);
            field.set_value(initial, cx);
            field
        });
        let subscription =
            cx.subscribe_in(
                &input,
                window,
                move |this, _, event, window, cx| match event {
                    TextInputEvent::Submit => {
                        if is_multi_tag {
                            this.submit_multi_tag_entry(cx);
                        } else {
                            this.commit_cell_edit(cx);
                        }
                    }
                    TextInputEvent::Cancel => this.cancel_cell_edit(cx),
                    TextInputEvent::NextField => this.advance_cell_edit(true, window, cx),
                    TextInputEvent::PrevField => this.advance_cell_edit(false, window, cx),
                },
            );
        let focus_handle = input.read(cx).focus_handle(cx);
        window.focus(&focus_handle, cx);

        self.active_cell_edit = Some(ActiveCellEdit {
            target,
            input,
            anchor_pos,
            _subscription: subscription,
        });
        self.status_message = None;
        cx.notify();
    }

    pub(crate) fn cancel_cell_edit(&mut self, cx: &mut Context<'_, Self>) {
        self.active_cell_edit = None;
        self.status_message = None;
        cx.notify();
    }

    /// Commits the current cell edit and moves focus to the next/previous editable cell via Tab/Shift+Tab.
    fn advance_cell_edit(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(current_target) = self.active_cell_edit.as_ref().map(|e| e.target) else {
            return;
        };

        match current_target {
            CellEditTarget::NewRowTitle(blank_idx) => {
                let raw_value = self
                    .active_cell_edit
                    .as_ref()
                    .map_or_default(|e| e.input.read(cx).value().trim().to_string());

                if raw_value.is_empty() {
                    self.active_cell_edit = None;
                    if forward {
                        self.begin_blank_row_edit(blank_idx + 1, window, cx);
                    } else if let Some(last) = self.tasks.last().map(|t| t.id) {
                        self.begin_task_cell_edit(
                            last,
                            EditableField::Dependencies,
                            None,
                            window,
                            cx,
                        );
                    } else {
                        cx.notify();
                    }
                    return;
                }

                // Commit the new task and, if Tab was pressed forward, jump into its Assignees cell.
                self.active_cell_edit = None;
                let Some(project_id) = self.selected_project_id else {
                    cx.notify();
                    return;
                };
                let payload = Self::build_default_new_task(project_id, raw_value.clone());

                if let Some(existing) = self
                    .tasks
                    .iter()
                    .find(|t| t.title.trim().eq_ignore_ascii_case(&raw_value))
                {
                    self.duplicate_prompt = Some(DuplicateTaskPrompt {
                        project_id,
                        payload,
                        existing_task_id: existing.id,
                        existing_title: existing.title.clone(),
                    });
                    cx.notify();
                    return;
                }

                self.create_task_and_maybe_focus_next(project_id, payload, forward, window, cx);
            }
            CellEditTarget::Existing(task_id, field) => {
                self.commit_cell_edit(cx);
                let Some(row_idx) = self.tasks.iter().position(|t| t.id == task_id) else {
                    return;
                };

                if forward {
                    match field {
                        EditableField::Title => {
                            if self.col_visible[2] {
                                self.begin_task_cell_edit(
                                    task_id,
                                    EditableField::Assignees,
                                    None,
                                    window,
                                    cx,
                                );
                            } else if self.col_visible[7] {
                                self.begin_task_cell_edit(
                                    task_id,
                                    EditableField::Dependencies,
                                    None,
                                    window,
                                    cx,
                                );
                            } else if let Some(next_task) = self.tasks.get(row_idx + 1) {
                                self.begin_task_cell_edit(
                                    next_task.id,
                                    EditableField::Title,
                                    None,
                                    window,
                                    cx,
                                );
                            } else {
                                self.begin_blank_row_edit(0, window, cx);
                            }
                        }
                        EditableField::Assignees => {
                            if self.col_visible[7] {
                                self.begin_task_cell_edit(
                                    task_id,
                                    EditableField::Dependencies,
                                    None,
                                    window,
                                    cx,
                                );
                            } else if let Some(next_task) = self.tasks.get(row_idx + 1) {
                                self.begin_task_cell_edit(
                                    next_task.id,
                                    EditableField::Title,
                                    None,
                                    window,
                                    cx,
                                );
                            } else {
                                self.begin_blank_row_edit(0, window, cx);
                            }
                        }
                        EditableField::Dependencies => {
                            if let Some(next_task) = self.tasks.get(row_idx + 1) {
                                self.begin_task_cell_edit(
                                    next_task.id,
                                    EditableField::Title,
                                    None,
                                    window,
                                    cx,
                                );
                            } else {
                                self.begin_blank_row_edit(0, window, cx);
                            }
                        }
                    }
                } else {
                    match field {
                        EditableField::Dependencies => {
                            if self.col_visible[2] {
                                self.begin_task_cell_edit(
                                    task_id,
                                    EditableField::Assignees,
                                    None,
                                    window,
                                    cx,
                                );
                            } else {
                                self.begin_task_cell_edit(
                                    task_id,
                                    EditableField::Title,
                                    None,
                                    window,
                                    cx,
                                );
                            }
                        }
                        EditableField::Assignees => {
                            self.begin_task_cell_edit(
                                task_id,
                                EditableField::Title,
                                None,
                                window,
                                cx,
                            );
                        }
                        EditableField::Title => {
                            if row_idx > 0
                                && let Some(prev_task) = self.tasks.get(row_idx - 1)
                            {
                                let prev_field = if self.col_visible[7] {
                                    EditableField::Dependencies
                                } else if self.col_visible[2] {
                                    EditableField::Assignees
                                } else {
                                    EditableField::Title
                                };
                                self.begin_task_cell_edit(
                                    prev_task.id,
                                    prev_field,
                                    None,
                                    window,
                                    cx,
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    fn build_default_new_task(project_id: ProjectId, title: String) -> NewTask {
        let today = SimpleDate::today();
        NewTask {
            project_id,
            title,
            priority: TaskPriority::P1,
            assignees: Vec::new(),
            dependencies: Vec::new(),
            expected_launch_date: None,
            start_date: today,
            test_submit_date: None,
            end_date: today.add_days(3),
            status: TaskStatus::Pending,
        }
    }

    fn create_task_and_maybe_focus_next(
        &mut self,
        project_id: ProjectId,
        payload: NewTask,
        focus_assignees: bool,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let task_repo = self.task_repo.clone();
        self.status_message = None;

        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let created = task_repo.create(&payload)?;
                    let tasks = task_repo.list_by_project(project_id)?;
                    Ok::<_, flux_storage::StorageError>((created.id, tasks))
                })
                .await;

            let _ = this.update_in(cx, |this, window, cx| {
                if this.selected_project_id != Some(project_id) {
                    return;
                }
                match result {
                    Ok((created_id, tasks)) => {
                        this.apply_tasks_and_adapt_timeline(tasks);
                        this.status_message = None;
                        if focus_assignees {
                            this.begin_task_cell_edit(
                                created_id,
                                EditableField::Assignees,
                                None,
                                window,
                                cx,
                            );
                        }
                    }
                    Err(err) => {
                        error!(error = %err, "failed to create task");
                        this.status_message = Some("创建任务失败，请重试".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Handles pressing Enter inside a multi-tag cell (`负责人` / `备注`):
    /// persists the entered items and appends `, ` in place so the user can keep typing.
    pub(crate) fn submit_multi_tag_entry(&mut self, cx: &mut Context<'_, Self>) {
        let Some(edit) = &self.active_cell_edit else {
            return;
        };
        let CellEditTarget::Existing(task_id, field) = edit.target else {
            return;
        };
        if !field.is_multi_tag() {
            return;
        }

        let raw_value = edit.input.read(cx).value().trim().to_string();
        let parsed = parse_assignees(&raw_value);
        if parsed.is_empty() {
            return;
        }

        let formatted_with_comma = format!("{}, ", parsed.join(", "));
        let input_entity = edit.input.clone();
        input_entity.update(cx, |input, cx| {
            input.set_value(formatted_with_comma, cx);
        });

        let Some(task) = self.tasks.iter_mut().find(|t| t.id == task_id) else {
            return;
        };
        let list = match field {
            EditableField::Assignees => &mut task.assignees,
            EditableField::Dependencies => &mut task.dependencies,
            EditableField::Title => return,
        };
        if *list == parsed {
            cx.notify();
            return;
        }
        *list = parsed;
        let payload = update_payload_from(task);
        self.update_task_async(task_id, payload, cx);
    }

    /// Removes a single tag from `负责人` or `备注` and persists immediately.
    pub(crate) fn remove_task_tag(
        &mut self,
        task_id: TaskId,
        field: EditableField,
        index: usize,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(task) = self.tasks.iter_mut().find(|t| t.id == task_id) else {
            return;
        };
        let list = match field {
            EditableField::Assignees => &mut task.assignees,
            EditableField::Dependencies => &mut task.dependencies,
            EditableField::Title => return,
        };
        if index >= list.len() {
            return;
        }
        list.remove(index);
        let updated_text = list.join(", ");
        let payload = update_payload_from(task);
        if let Some(edit) = &self.active_cell_edit
            && edit.target == CellEditTarget::Existing(task_id, field)
        {
            let input_entity = edit.input.clone();
            input_entity.update(cx, |input, cx| {
                input.set_value(updated_text, cx);
            });
        }
        self.update_task_async(task_id, payload, cx);
    }

    fn compute_fitted_column_widths(&self) -> [f32; 8] {
        let headers = [
            "任务名称",
            "优先级",
            "负责人",
            "当前阶段",
            "预计上线",
            "开始日期",
            "结束日期",
            "备注",
        ];
        let mut fitted = [0.0_f32; 8];
        for (idx, header) in headers.iter().enumerate() {
            fitted[idx] = (estimate_text_width(header) + 26.0).max(MIN_COL_WIDTHS[idx]);
        }

        for task in &self.tasks {
            fitted[0] = fitted[0].max(estimate_text_width(&task.title) + 42.0);
            fitted[1] = fitted[1].max(68.0);
            let assignees_str = format_assignees(&task.assignees);
            fitted[2] = fitted[2].max(estimate_text_width(&assignees_str) + 26.0);
            fitted[3] = fitted[3].max(estimate_text_width(&task.stage_display_label()) + 44.0);
            let launch_extra = if task.is_launch_at_risk() { 20.0 } else { 0.0 };
            fitted[4] = fitted[4].max(106.0 + launch_extra);
            fitted[5] = fitted[5].max(104.0);
            fitted[6] = fitted[6].max(104.0);
            let deps_str = format_assignees(&task.dependencies);
            fitted[7] = fitted[7].max(estimate_text_width(&deps_str) + 26.0);
        }

        for (idx, w) in fitted.iter_mut().enumerate() {
            *w = w.clamp(MIN_COL_WIDTHS[idx], MAX_COL_WIDTH);
        }
        fitted
    }

    /// Auto-fits all 8 data columns to the optimal width for their headers and cell contents.
    pub(crate) fn auto_fit_column_widths(&mut self, cx: &mut Context<'_, Self>) {
        self.clear_all_popovers();
        self.col_widths = self.compute_fitted_column_widths();
        let total = self.total_table_columns_width();
        self.table_pane_width = total.clamp(MIN_TABLE_PANE_WIDTH, MAX_TABLE_PANE_WIDTH);
        self.table_h_scroll.set_offset(point(px(0.0), px(0.0)));
        self.persist_ui_state(cx);
        register_app_menus(cx, Some(self.col_visible));
        cx.notify();
    }

    /// Auto-fits a single column to the optimal width for its header and cell contents.
    pub(crate) fn auto_fit_single_column(&mut self, col_index: usize, cx: &mut Context<'_, Self>) {
        if col_index >= self.col_widths.len() {
            return;
        }
        self.clear_all_popovers();
        let fitted = self.compute_fitted_column_widths();
        let old_w = self.col_widths[col_index];
        let new_w = fitted[col_index];
        self.col_widths[col_index] = new_w;
        let delta = new_w - old_w;
        let total = self.total_table_columns_width();
        self.table_pane_width = (self.table_pane_width + delta)
            .min(total)
            .clamp(MIN_TABLE_PANE_WIDTH, MAX_TABLE_PANE_WIDTH);
        self.persist_ui_state(cx);
        register_app_menus(cx, Some(self.col_visible));
        cx.notify();
    }

    /// Opens the right-click context menu for a data-table column header.
    pub(crate) fn open_header_context_menu(
        &mut self,
        col_index: usize,
        position: Point<Pixels>,
        cx: &mut Context<'_, Self>,
    ) {
        if self.active_cell_edit.is_some() {
            self.commit_cell_edit(cx);
        }
        if self.group_name_edit.is_some() {
            self.commit_group_name_edit(cx);
        }
        self.clear_all_popovers();
        self.clear_task_selection();
        self.header_context_menu = Some(ColumnHeaderContextMenu {
            col_index,
            position,
        });
        cx.notify();
    }

    /// Reorders data-table columns by moving `source_col` to `target_col`'s slot.
    pub(crate) fn reorder_column(
        &mut self,
        source_col: usize,
        target_col: usize,
        cx: &mut Context<'_, Self>,
    ) {
        if source_col == target_col {
            return;
        }
        let Some(from_pos) = self.col_order.iter().position(|&c| c == source_col) else {
            return;
        };
        let Some(to_pos) = self.col_order.iter().position(|&c| c == target_col) else {
            return;
        };
        let mut order: Vec<usize> = self.col_order.to_vec();
        let moved = order.remove(from_pos);
        order.insert(to_pos, moved);
        if let Ok(arr) = <[usize; 8]>::try_from(order) {
            self.col_order = arr;
            self.persist_ui_state(cx);
            cx.notify();
        }
    }

    pub(crate) fn commit_cell_edit(&mut self, cx: &mut Context<'_, Self>) {
        let Some(edit) = self.active_cell_edit.take() else {
            return;
        };
        let raw_value = edit.input.read(cx).value().trim().to_string();

        match edit.target {
            CellEditTarget::NewRowTitle(_) => {
                if raw_value.is_empty() {
                    cx.notify();
                    return;
                }
                let Some(project_id) = self.selected_project_id else {
                    cx.notify();
                    return;
                };
                let payload = Self::build_default_new_task(project_id, raw_value.clone());

                if let Some(existing) = self
                    .tasks
                    .iter()
                    .find(|t| t.title.trim().eq_ignore_ascii_case(&raw_value))
                {
                    self.duplicate_prompt = Some(DuplicateTaskPrompt {
                        project_id,
                        payload,
                        existing_task_id: existing.id,
                        existing_title: existing.title.clone(),
                    });
                    cx.notify();
                    return;
                }

                self.create_task_async(project_id, payload, cx);
            }
            CellEditTarget::Existing(task_id, field) => {
                let Some(existing) = self.tasks.iter().find(|t| t.id == task_id).cloned() else {
                    cx.notify();
                    return;
                };

                let mut payload = update_payload_from(&existing);

                match field {
                    EditableField::Title => {
                        if raw_value.is_empty() {
                            self.status_message = Some("任务名称不能为空".into());
                            cx.notify();
                            return;
                        }
                        payload.title = raw_value;
                    }
                    EditableField::Assignees => {
                        payload.assignees = parse_assignees(&raw_value);
                    }
                    EditableField::Dependencies => {
                        payload.dependencies = parse_assignees(&raw_value);
                    }
                }

                self.update_task_async(task_id, payload, cx);
            }
        }
    }

    /// Confirms adding a duplicate-named task anyway.
    pub(crate) fn confirm_duplicate_task(&mut self, cx: &mut Context<'_, Self>) {
        let Some(prompt) = self.duplicate_prompt.take() else {
            return;
        };
        self.create_task_async(prompt.project_id, prompt.payload, cx);
    }

    /// Cancels adding a duplicate task and locates + highlights the existing task.
    #[allow(clippy::cast_precision_loss)]
    pub(crate) fn cancel_duplicate_and_locate(&mut self, cx: &mut Context<'_, Self>) {
        let Some(prompt) = self.duplicate_prompt.take() else {
            return;
        };
        self.selected_task_id = Some(prompt.existing_task_id);

        if let Some((idx, task)) = self
            .tasks
            .iter()
            .enumerate()
            .find(|(_, t)| t.id == prompt.existing_task_id)
        {
            let row_y = (idx as f32) * 40.0;
            self.task_v_scroll.set_offset(point(px(0.0), px(-row_y)));

            let (timeline_start, _) = self.compute_timeline_window();
            let focus_date = task.start_date.add_days(-1);
            let offset_days = timeline_start.days_between(focus_date).max(0);
            let scroll_x = (offset_days as f32) * self.day_width();
            self.set_timeline_horizontal_scroll(scroll_x);
        }

        cx.notify();
    }

    pub(crate) fn toggle_dropdown(
        &mut self,
        task_id: TaskId,
        kind: DropdownKind,
        position: Point<Pixels>,
        cx: &mut Context<'_, Self>,
    ) {
        if self.active_cell_edit.is_some() {
            self.commit_cell_edit(cx);
        }
        if self.group_name_edit.is_some() {
            self.commit_group_name_edit(cx);
        }
        let was_same = self
            .active_dropdown
            .is_some_and(|d| d.task_id == task_id && d.kind == kind);
        self.clear_all_popovers();
        self.selected_task_id = Some(task_id);
        self.selected_task_ids = vec![task_id];

        if was_same {
            self.active_dropdown = None;
        } else {
            self.active_dropdown = Some(ActiveDropdown {
                task_id,
                kind,
                position,
            });
        }
        cx.notify();
    }

    pub(crate) fn open_date_picker(
        &mut self,
        task_id: TaskId,
        field: DateField,
        position: Point<Pixels>,
        cx: &mut Context<'_, Self>,
    ) {
        if self.active_cell_edit.is_some() {
            self.commit_cell_edit(cx);
        }
        if self.group_name_edit.is_some() {
            self.commit_group_name_edit(cx);
        }
        let was_same = self
            .active_date_picker
            .is_some_and(|p| p.task_id == task_id && p.field == field);
        self.clear_all_popovers();
        self.selected_task_id = Some(task_id);
        self.selected_task_ids = vec![task_id];

        if was_same {
            self.active_date_picker = None;
            cx.notify();
            return;
        }

        let Some(task) = self.tasks.iter().find(|t| t.id == task_id) else {
            return;
        };
        let initial_date = match field {
            DateField::ExpectedLaunch => task.expected_launch_date.unwrap_or(task.end_date),
            DateField::StartDate => task.start_date,
            DateField::EndDate => task.end_date,
        };

        self.active_date_picker = Some(ActiveDatePicker {
            task_id,
            field,
            view_month: initial_date.first_of_month(),
            position,
        });
        cx.notify();
    }

    pub(crate) fn shift_date_picker_month(&mut self, delta: i32, cx: &mut Context<'_, Self>) {
        if let Some(picker) = &mut self.active_date_picker {
            picker.view_month = picker.view_month.add_months(delta).first_of_month();
            cx.notify();
        }
    }

    pub(crate) fn pick_task_date(
        &mut self,
        task_id: TaskId,
        field: DateField,
        chosen: Option<SimpleDate>,
        cx: &mut Context<'_, Self>,
    ) {
        self.active_date_picker = None;
        let Some(existing) = self.tasks.iter().find(|t| t.id == task_id).cloned() else {
            cx.notify();
            return;
        };

        let mut payload = update_payload_from(&existing);
        let scope = WorkScope::task(existing.project_id, task_id);

        match field {
            DateField::ExpectedLaunch => {
                payload.expected_launch_date = chosen;
            }
            DateField::StartDate => {
                let Some(date) = chosen else {
                    cx.notify();
                    return;
                };
                let snapped = self
                    .calendar
                    .snap_near_reference(date, existing.start_date, scope);
                payload.start_date = snapped;
                if payload.end_date < snapped {
                    payload.end_date = snapped;
                }
            }
            DateField::EndDate => {
                let Some(date) = chosen else {
                    cx.notify();
                    return;
                };
                if date < payload.start_date {
                    self.status_message = Some("结束日期不能早于开始日期".into());
                    cx.notify();
                    return;
                }
                let reference_end = existing.end_date.max(existing.start_date);
                let snapped = self
                    .calendar
                    .snap_near_reference(date, reference_end, scope);
                if snapped < payload.start_date {
                    self.status_message = Some("结束日期不能早于开始日期（已跳过非工作日）".into());
                    cx.notify();
                    return;
                }
                payload.end_date = snapped;
            }
        }

        self.update_task_async(task_id, payload, cx);
    }

    pub(crate) fn open_table_task_context_menu(
        &mut self,
        task_id: TaskId,
        date: SimpleDate,
        position: Point<Pixels>,
        cx: &mut Context<'_, Self>,
    ) {
        self.open_context_menu_inner(task_id, date, position, false, None, None, cx);
    }

    pub(crate) fn open_task_context_menu(
        &mut self,
        task_id: TaskId,
        date: SimpleDate,
        position: Point<Pixels>,
        cx: &mut Context<'_, Self>,
    ) {
        self.open_context_menu_inner(task_id, date, position, true, None, None, cx);
    }

    pub(crate) fn open_stage_context_menu(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        is_wait_block: bool,
        date: SimpleDate,
        position: Point<Pixels>,
        cx: &mut Context<'_, Self>,
    ) {
        let (clicked_stage_id, clicked_wait_stage_id) = if is_wait_block {
            (None, Some(stage_id))
        } else {
            (Some(stage_id), None)
        };
        self.open_context_menu_inner(
            task_id,
            date,
            position,
            true,
            clicked_stage_id,
            clicked_wait_stage_id,
            cx,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn open_context_menu_inner(
        &mut self,
        task_id: TaskId,
        date: SimpleDate,
        position: Point<Pixels>,
        from_timeline: bool,
        clicked_stage_id: Option<StageId>,
        clicked_wait_stage_id: Option<StageId>,
        cx: &mut Context<'_, Self>,
    ) {
        if self.active_cell_edit.is_some() {
            self.commit_cell_edit(cx);
        }
        if self.group_name_edit.is_some() {
            self.commit_group_name_edit(cx);
        }
        self.clear_all_popovers();
        if from_timeline || !self.selected_task_ids.contains(&task_id) {
            self.selected_task_ids = vec![task_id];
        }
        self.selected_task_id = Some(task_id);
        self.context_menu = Some(TaskContextMenu {
            task_id,
            date,
            position,
            from_timeline,
            clicked_stage_id,
            clicked_wait_stage_id,
        });
        cx.notify();
    }

    pub(crate) fn open_group_context_menu(
        &mut self,
        group_id: TaskGroupId,
        position: Point<Pixels>,
        cx: &mut Context<'_, Self>,
    ) {
        if self.active_cell_edit.is_some() {
            self.commit_cell_edit(cx);
        }
        if self.group_name_edit.is_some() {
            self.commit_group_name_edit(cx);
        }
        self.clear_all_popovers();
        self.clear_task_selection();
        self.group_context_menu = Some(GroupContextMenu { group_id, position });
        cx.notify();
    }

    pub(crate) fn dismiss_overlays(&mut self, cx: &mut Context<'_, Self>) {
        let mut changed = false;
        if self.active_dropdown.is_some()
            || self.wait_reason_prompt.is_some()
            || self.stage_adjust_prompt.is_some()
            || self.active_date_picker.is_some()
            || self.context_menu.is_some()
            || self.group_context_menu.is_some()
            || self.header_context_menu.is_some()
            || self.filter_menu_open.is_some()
            || self.date_cell_menu.is_some()
        {
            self.clear_all_popovers();
            changed = true;
        }
        if self.group_name_edit.is_some() {
            self.commit_group_name_edit(cx);
            changed = true;
        }
        if self.project_form.is_some() {
            self.submit_project_form(cx);
            changed = true;
        }
        if self.stage_editor.is_some() {
            self.submit_stage_editor(cx);
            changed = true;
        }
        if self.stage_wait_editor.is_some() {
            self.submit_stage_wait_editor(cx);
            changed = true;
        }
        if self.selected_task_id.take().is_some() || !self.selected_task_ids.is_empty() {
            self.selected_task_ids.clear();
            changed = true;
        }
        if self.active_cell_edit.is_some() {
            self.commit_cell_edit(cx);
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }

    pub(crate) fn select_task_priority(
        &mut self,
        task_id: TaskId,
        priority: TaskPriority,
        cx: &mut Context<'_, Self>,
    ) {
        self.active_dropdown = None;
        let Some(existing) = self.tasks.iter().find(|t| t.id == task_id).cloned() else {
            cx.notify();
            return;
        };
        let mut payload = update_payload_from(&existing);
        payload.priority = priority;
        self.update_task_async(task_id, payload, cx);
    }

    pub(crate) fn initialize_task_pipeline(&mut self, task_id: TaskId, cx: &mut Context<'_, Self>) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        self.active_dropdown = None;
        let task_repo = self.task_repo.clone();
        self.status_message = None;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    task_repo.ensure_stages(task_id)?;
                    task_repo.list_by_project(project_id)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.selected_project_id != Some(project_id) {
                    return;
                }
                match result {
                    Ok(tasks) => {
                        this.apply_tasks_and_adapt_timeline(tasks);
                        this.status_message = None;
                    }
                    Err(err) => {
                        error!(error = %err, "failed to initialize task stages");
                        this.status_message = Some("初始化交付阶段失败，请重试".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn open_stage_editor(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.active_cell_edit.is_some() {
            self.commit_cell_edit(cx);
        }
        self.clear_all_popovers();
        self.stage_wait_editor = None;
        let Some(task) = self.tasks.iter().find(|task| task.id == task_id).cloned() else {
            return;
        };
        let Some(stage) = task
            .stages
            .iter()
            .find(|stage| stage.id == stage_id)
            .cloned()
        else {
            return;
        };

        let start_date = stage.started_date();
        let end_date = stage.completed_date();
        let ready_date = stage.ready_date();
        let wait_text = stage.wait_reason.clone().unwrap_or_default();
        let picker_month = start_date
            .or(end_date)
            .unwrap_or_else(SimpleDate::today)
            .first_of_month();
        let note_value = stage.note.clone().unwrap_or_default();
        let assignees_value = format_assignees(&stage.assignees);
        let assignees_input = cx.new(|cx| {
            let mut input = TextInput::new("留空则沿用任务负责人，多人用逗号分隔", cx);
            input.set_value(&assignees_value, cx);
            input
        });
        let note_input = cx.new(|cx| {
            let mut input = TextInput::new("备注（可选）", cx);
            input.set_value(&note_value, cx);
            input
        });
        let wait_input = cx.new(|cx| {
            let mut input = TextInput::new("等待原因（可选）", cx);
            input.set_value(&wait_text, cx);
            input
        });

        let subs = vec![
            cx.subscribe_in(
                &assignees_input,
                window,
                |this, _, event, window, cx| match event {
                    TextInputEvent::Submit => this.submit_stage_editor(cx),
                    TextInputEvent::Cancel => this.close_stage_editor(cx),
                    TextInputEvent::NextField | TextInputEvent::PrevField => {
                        this.focus_stage_editor_input(false, window, cx);
                    }
                },
            ),
            cx.subscribe_in(
                &note_input,
                window,
                |this, _, event, window, cx| match event {
                    TextInputEvent::Submit => this.submit_stage_editor(cx),
                    TextInputEvent::Cancel => this.close_stage_editor(cx),
                    TextInputEvent::NextField | TextInputEvent::PrevField => {
                        if this
                            .stage_editor
                            .as_ref()
                            .is_some_and(|editor| editor.ready_date.is_some())
                        {
                            this.focus_stage_editor_input(true, window, cx);
                        } else {
                            this.submit_stage_editor(cx);
                        }
                    }
                },
            ),
            cx.subscribe_in(
                &wait_input,
                window,
                |this, _, event, window, cx| match event {
                    TextInputEvent::Submit => this.submit_stage_editor(cx),
                    TextInputEvent::Cancel => this.close_stage_editor(cx),
                    TextInputEvent::NextField | TextInputEvent::PrevField => {
                        this.focus_stage_editor_input(false, window, cx);
                    }
                },
            ),
        ];

        let focus_handle = assignees_input.read(cx).focus_handle(cx);
        window.focus(&focus_handle, cx);
        self.stage_editor = Some(StageEditState {
            task_id,
            stage_id,
            stage_label: stage.stage_key.label(),
            start_date,
            end_date,
            ready_date,
            wait_input,
            initial_wait_text: wait_text,
            active_date_field: None,
            picker_month,
            assignees_input,
            task_assignees: task.assignees,
            note_input,
            error: None,
            _subscriptions: subs,
        });
        cx.notify();
    }

    pub(crate) fn toggle_stage_editor_assignee(
        &mut self,
        name: String,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(editor) = self.stage_editor.as_ref() else {
            return;
        };
        let input = editor.assignees_input.clone();
        let current = parse_assignees(input.read(cx).value());
        let mut updated = current;
        if let Some(pos) = updated
            .iter()
            .position(|existing| existing.eq_ignore_ascii_case(&name))
        {
            updated.remove(pos);
        } else {
            updated.push(name);
        }
        let formatted = format_assignees(&updated);
        input.update(cx, |ti, cx| ti.set_value(&formatted, cx));
        cx.notify();
    }

    pub(crate) fn toggle_stage_editor_picker(
        &mut self,
        field: StageEditorDateField,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(editor) = &mut self.stage_editor {
            if editor.active_date_field == Some(field) {
                editor.active_date_field = None;
            } else {
                editor.active_date_field = Some(field);
                let base = match field {
                    StageEditorDateField::Start => editor.start_date,
                    StageEditorDateField::End => editor.end_date.or(editor.start_date),
                }
                .unwrap_or_else(SimpleDate::today);
                editor.picker_month = base.first_of_month();
            }
            cx.notify();
        }
    }

    pub(crate) fn shift_stage_editor_picker_month(
        &mut self,
        delta: i32,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(editor) = &mut self.stage_editor {
            editor.picker_month = editor.picker_month.add_months(delta).first_of_month();
            cx.notify();
        }
    }

    pub(crate) fn pick_stage_editor_date(
        &mut self,
        field: StageEditorDateField,
        chosen: Option<SimpleDate>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(editor) = &mut self.stage_editor else {
            return;
        };
        match field {
            StageEditorDateField::Start => {
                if let Some(date) = chosen {
                    editor.start_date = Some(date);
                    // Keep the range inclusive and valid: a stage may start and end on the same day.
                    if editor.end_date.is_some_and(|end| end < date) {
                        editor.end_date = Some(date);
                    }
                }
            }
            StageEditorDateField::End => match chosen {
                Some(date) => {
                    if editor.start_date.is_some_and(|start| date < start) {
                        return;
                    }
                    editor.end_date = Some(date);
                }
                None => {
                    editor.end_date = None;
                }
            },
        }
        editor.active_date_field = None;
        editor.error = None;
        cx.notify();
    }

    pub(crate) fn close_stage_editor(&mut self, cx: &mut Context<'_, Self>) {
        self.stage_editor = None;
        cx.notify();
    }

    fn focus_stage_editor_input(
        &self,
        wait: bool,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(editor) = self.stage_editor.as_ref() else {
            return;
        };
        if wait && editor.ready_date.is_none() {
            return;
        }
        let handle = if wait {
            editor.wait_input.read(cx).focus_handle(cx)
        } else {
            editor.note_input.read(cx).focus_handle(cx)
        };
        window.focus(&handle, cx);
    }

    pub(crate) fn submit_stage_editor(&mut self, cx: &mut Context<'_, Self>) {
        let Some(editor) = self.stage_editor.as_ref() else {
            return;
        };
        let task_id = editor.task_id;
        let stage_id = editor.stage_id;
        let start_date = editor.start_date;
        let end_date = editor.end_date;
        let note_raw = editor.note_input.read(cx).value().trim().to_string();
        let assignees = parse_assignees(editor.assignees_input.read(cx).value());
        let wait_raw = editor.wait_input.read(cx).value().trim().to_string();
        let wait_update = if editor.ready_date.is_some() && wait_raw != editor.initial_wait_text {
            Some(UpdateStageWait {
                reason: (!wait_raw.is_empty()).then_some(wait_raw),
            })
        } else {
            None
        };

        let Some(start_date) = start_date else {
            self.set_stage_editor_error("请选择开始日期".into(), cx);
            return;
        };
        if let Some(end) = end_date
            && end < start_date
        {
            self.set_stage_editor_error("结束日期不能早于开始日期".into(), cx);
            return;
        }
        let payload = UpdateStage {
            started_at: Some(noon_timestamp(start_date)),
            completed_at: end_date.map(noon_timestamp),
            note: if note_raw.is_empty() {
                None
            } else {
                Some(note_raw)
            },
            assignees,
        };
        self.stage_editor = None;
        self.update_stage_async(task_id, stage_id, payload, wait_update, cx);
    }

    pub(crate) fn open_stage_wait_editor(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.active_cell_edit.is_some() {
            self.commit_cell_edit(cx);
        }
        self.clear_all_popovers();
        self.stage_editor = None;
        let Some(task) = self.tasks.iter().find(|task| task.id == task_id).cloned() else {
            return;
        };
        let Some(stage) = task
            .stages
            .iter()
            .find(|stage| stage.id == stage_id)
            .cloned()
        else {
            return;
        };
        if stage.skipped {
            return;
        }
        let Some(ready_date) = stage.ready_date() else {
            return;
        };
        let today = SimpleDate::today();
        let wait_text = stage.wait_reason.clone().unwrap_or_default();
        let input = cx.new(|cx| {
            let mut input = TextInput::new("等待原因（可选）", cx);
            input.set_value(&wait_text, cx);
            input
        });
        let subscription =
            cx.subscribe_in(&input, window, |this, _, event, _window, cx| match event {
                TextInputEvent::Submit => this.submit_stage_wait_editor(cx),
                TextInputEvent::Cancel => this.close_stage_wait_editor(cx),
                TextInputEvent::NextField | TextInputEvent::PrevField => {
                    this.submit_stage_wait_editor(cx);
                }
            });
        let focus_handle = input.read(cx).focus_handle(cx);
        window.focus(&focus_handle, cx);
        self.stage_wait_editor = Some(StageWaitEditState {
            task_id,
            stage_id,
            stage_label: stage.stage_key.label().to_string(),
            ready_date,
            started_date: stage.started_date(),
            wait_days: stage
                .wait_workdays(today, &self.calendar, task.project_id)
                .max(0),
            input,
            _subscription: subscription,
        });
        cx.notify();
    }

    pub(crate) fn close_stage_wait_editor(&mut self, cx: &mut Context<'_, Self>) {
        self.stage_wait_editor = None;
        cx.notify();
    }

    pub(crate) fn submit_stage_wait_editor(&mut self, cx: &mut Context<'_, Self>) {
        let Some(editor) = self.stage_wait_editor.take() else {
            return;
        };
        let text = editor.input.read(cx).value().trim().to_string();
        self.update_stage_wait_async(
            editor.task_id,
            editor.stage_id,
            UpdateStageWait {
                reason: (!text.is_empty()).then_some(text),
            },
            cx,
        );
    }

    fn set_stage_editor_error(&mut self, message: String, cx: &mut Context<'_, Self>) {
        if let Some(editor) = &mut self.stage_editor {
            editor.error = Some(message);
            cx.notify();
        }
    }

    pub(crate) fn delete_stage_from_editor(&mut self, cx: &mut Context<'_, Self>) {
        let Some(editor) = self.stage_editor.take() else {
            return;
        };
        self.apply_stage_action_async(
            editor.task_id,
            StageAction::Delete {
                stage_id: editor.stage_id,
            },
            cx,
        );
    }

    fn update_stage_async(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        payload: UpdateStage,
        wait_update: Option<UpdateStageWait>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let task_repo = self.task_repo.clone();
        let now = now_unix_seconds();
        self.status_message = None;

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    task_repo.update_stage(task_id, stage_id, &payload, now)?;
                    if let Some(wait_update) = &wait_update {
                        task_repo.update_stage_wait(task_id, stage_id, wait_update, now)?;
                    }
                    task_repo.list_by_project(project_id)
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                if this.selected_project_id != Some(project_id) {
                    return;
                }
                match result {
                    Ok(tasks) => {
                        this.apply_tasks_and_adapt_timeline(tasks);
                        this.status_message = None;
                    }
                    Err(err) => {
                        error!(error = %err, "failed to update task stage");
                        this.status_message = Some("更新阶段失败，请重试".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn update_stage_plan_async(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        planned_end: Option<SimpleDate>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let task_repo = self.task_repo.clone();
        let now = now_unix_seconds();
        let payload = UpdateStagePlan { planned_end };
        self.status_message = None;

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    task_repo.update_stage_plan(task_id, stage_id, &payload, now)?;
                    task_repo.list_by_project(project_id)
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                if this.selected_project_id != Some(project_id) {
                    return;
                }
                match result {
                    Ok(tasks) => {
                        this.apply_tasks_and_adapt_timeline(tasks);
                        this.status_message = None;
                    }
                    Err(err) => {
                        error!(error = %err, "failed to update stage expected delivery");
                        this.status_message = Some("更新期望交付失败，请重试".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn update_stage_wait_async(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        payload: UpdateStageWait,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let task_repo = self.task_repo.clone();
        let now = now_unix_seconds();
        self.status_message = None;

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    task_repo.update_stage_wait(task_id, stage_id, &payload, now)?;
                    task_repo.list_by_project(project_id)
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                if this.selected_project_id != Some(project_id) {
                    return;
                }
                match result {
                    Ok(tasks) => {
                        this.apply_tasks_and_adapt_timeline(tasks);
                        this.status_message = None;
                    }
                    Err(err) => {
                        error!(error = %err, "failed to update stage wait info");
                        this.status_message = Some("更新等待信息失败，请重试".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn open_stage_adjust_prompt(
        &mut self,
        task_id: TaskId,
        position: Point<Pixels>,
        cx: &mut Context<'_, Self>,
    ) {
        self.active_dropdown = None;
        self.wait_reason_prompt = None;
        self.stage_adjust_prompt = Some(StageAdjustPrompt { task_id, position });
        cx.notify();
    }

    pub(crate) fn rollback_to_task_stage(
        &mut self,
        task_id: TaskId,
        target_stage_id: StageId,
        cx: &mut Context<'_, Self>,
    ) {
        self.stage_adjust_prompt = None;
        self.wait_reason_prompt = None;
        self.active_dropdown = None;
        self.apply_stage_action_async(task_id, StageAction::RollbackTo { target_stage_id }, cx);
    }

    pub(crate) fn reset_current_task_stage(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        cx: &mut Context<'_, Self>,
    ) {
        self.stage_adjust_prompt = None;
        self.wait_reason_prompt = None;
        self.active_dropdown = None;
        self.apply_stage_action_async(task_id, StageAction::ResetStage { stage_id }, cx);
    }

    pub(crate) fn start_task_stage(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        cx: &mut Context<'_, Self>,
    ) {
        self.active_dropdown = None;
        self.wait_reason_prompt = None;
        self.stage_adjust_prompt = None;
        self.apply_stage_action_async(task_id, StageAction::Start { stage_id }, cx);
    }

    pub(crate) fn complete_task_stage_and_start_next(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        next_stage_id: StageId,
        cx: &mut Context<'_, Self>,
    ) {
        self.active_dropdown = None;
        self.wait_reason_prompt = None;
        self.stage_adjust_prompt = None;
        self.apply_stage_action_async(
            task_id,
            StageAction::CompleteAndStart {
                stage_id,
                next_stage_id,
            },
            cx,
        );
    }

    pub(crate) fn complete_final_task_stage(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        cx: &mut Context<'_, Self>,
    ) {
        self.active_dropdown = None;
        self.wait_reason_prompt = None;
        self.stage_adjust_prompt = None;
        self.apply_stage_action_async(task_id, StageAction::CompleteFinal { stage_id }, cx);
    }

    pub(crate) fn skip_task_stage(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        cx: &mut Context<'_, Self>,
    ) {
        self.active_dropdown = None;
        self.wait_reason_prompt = None;
        self.stage_adjust_prompt = None;
        self.apply_stage_action_async(task_id, StageAction::Skip { stage_id }, cx);
    }

    pub(crate) fn jump_to_task_stage(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        target_stage_id: StageId,
        cx: &mut Context<'_, Self>,
    ) {
        self.active_dropdown = None;
        self.wait_reason_prompt = None;
        self.stage_adjust_prompt = None;
        self.apply_stage_action_async(
            task_id,
            StageAction::JumpTo {
                stage_id,
                target_stage_id,
            },
            cx,
        );
    }

    pub(crate) fn open_wait_reason_prompt(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        next_stage_id: StageId,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.active_dropdown = None;
        self.stage_adjust_prompt = None;
        self.wait_reason_prompt = None;
        let input = cx.new(|cx| TextInput::new("等待原因（可选）", cx));
        let subscription =
            cx.subscribe_in(&input, window, |this, _, event, _window, cx| match event {
                TextInputEvent::Submit => this.confirm_wait_reason(cx),
                TextInputEvent::Cancel => this.cancel_wait_reason_prompt(cx),
                TextInputEvent::NextField | TextInputEvent::PrevField => {
                    this.confirm_wait_reason(cx);
                }
            });
        let focus_handle = input.read(cx).focus_handle(cx);
        window.focus(&focus_handle, cx);
        self.wait_reason_prompt = Some(WaitReasonPrompt {
            task_id,
            stage_id,
            next_stage_id,
            position,
            input,
            _subscription: subscription,
        });
        cx.notify();
    }

    pub(crate) fn cancel_wait_reason_prompt(&mut self, cx: &mut Context<'_, Self>) {
        self.wait_reason_prompt = None;
        cx.notify();
    }

    pub(crate) fn confirm_wait_reason(&mut self, cx: &mut Context<'_, Self>) {
        let Some(prompt) = self.wait_reason_prompt.take() else {
            return;
        };
        let text = prompt.input.read(cx).value().trim().to_string();
        self.apply_stage_action_async(
            prompt.task_id,
            StageAction::CompleteAndWait {
                stage_id: prompt.stage_id,
                next_stage_id: prompt.next_stage_id,
                reason: (!text.is_empty()).then_some(text),
            },
            cx,
        );
    }

    fn apply_stage_action_async(
        &mut self,
        task_id: TaskId,
        action: StageAction,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let task_repo = self.task_repo.clone();
        let now = now_unix_seconds();
        self.status_message = None;

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    task_repo.apply_stage_action(task_id, &action, now)?;
                    task_repo.list_by_project(project_id)
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                if this.selected_project_id != Some(project_id) {
                    return;
                }
                match result {
                    Ok(tasks) => {
                        this.apply_tasks_and_adapt_timeline(tasks);
                        this.status_message = None;
                    }
                    Err(err) => {
                        error!(error = %err, "failed to update task stage");
                        this.status_message = Some("更新阶段失败，请重试".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Picks the next distinct group color for this project so adjacent groups
    /// naturally receive different colors.
    pub(crate) fn next_group_color(&self) -> u32 {
        if let Some(&unused) = GROUP_COLORS
            .iter()
            .find(|&&hex| !self.task_groups.iter().any(|g| g.color_hex == hex))
        {
            return unused;
        }
        GROUP_COLORS[self.task_groups.len() % GROUP_COLORS.len()]
    }

    /// Groups the currently multi-selected tasks into a new color-coded group,
    /// pulling them into a contiguous block at the earliest selected position
    /// and immediately opening inline naming for the group's top-left label.
    pub(crate) fn group_selected_tasks(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let member_ids: Vec<TaskId> = self
            .tasks
            .iter()
            .filter(|t| self.selected_task_ids.contains(&t.id))
            .map(|t| t.id)
            .collect();
        if member_ids.len() < 2 {
            return;
        }
        self.clear_all_popovers();

        let color_hex = self.next_group_color();
        let insert_at = self
            .tasks
            .iter()
            .position(|t| member_ids.contains(&t.id))
            .unwrap_or(0);

        let mut remaining = Vec::with_capacity(self.tasks.len());
        let mut grouped = Vec::with_capacity(member_ids.len());
        for task in self.tasks.drain(..) {
            if member_ids.contains(&task.id) {
                grouped.push(task);
            } else {
                remaining.push(task);
            }
        }
        let clamped_pos = insert_at.min(remaining.len());
        let mut new_tasks = Vec::with_capacity(remaining.len() + grouped.len());
        new_tasks.extend(remaining.drain(..clamped_pos));
        new_tasks.extend(grouped);
        new_tasks.extend(remaining);
        self.tasks = new_tasks;

        let ordered_ids: Vec<TaskId> = self.tasks.iter().map(|t| t.id).collect();
        let task_repo = self.task_repo.clone();
        let member_ids_bg = member_ids.clone();
        self.selected_task_ids.clear();

        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let created = task_repo.create_group(
                        project_id,
                        "",
                        color_hex,
                        &member_ids_bg,
                        &ordered_ids,
                    )?;
                    let tasks = task_repo.list_by_project(project_id)?;
                    let groups = task_repo.list_groups_by_project(project_id)?;
                    Ok::<_, flux_storage::StorageError>((created, tasks, groups))
                })
                .await;

            let _ = this.update_in(cx, |this, window, cx| {
                if this.selected_project_id != Some(project_id) {
                    return;
                }
                match result {
                    Ok((created, tasks, groups)) => {
                        this.tasks = tasks;
                        this.task_groups = groups;
                        this.status_message = None;
                        this.begin_rename_group(created.id, window, cx);
                    }
                    Err(err) => {
                        error!(error = %err, "failed to create task group");
                        this.status_message = Some("创建任务分组失败，请重试".into());
                        cx.notify();
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn begin_rename_group(
        &mut self,
        group_id: TaskGroupId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.active_cell_edit.is_some() {
            self.commit_cell_edit(cx);
        }
        self.clear_all_popovers();
        self.clear_task_selection();
        let current_name = self
            .task_groups
            .iter()
            .find(|g| g.id == group_id)
            .map_or_default(|g| g.name.clone());
        let input = cx.new(|cx| {
            let mut ti = TextInput::new("输入需求名称…", cx);
            ti.set_value(&current_name, cx);
            ti
        });
        let focus_handle = input.read(cx).focus_handle(cx);
        let sub = cx.subscribe_in(&input, window, |this, _, event, _window, cx| match event {
            TextInputEvent::Submit | TextInputEvent::NextField | TextInputEvent::PrevField => {
                this.commit_group_name_edit(cx);
            }
            TextInputEvent::Cancel => {
                this.cancel_group_name_edit(cx);
            }
        });
        window.focus(&focus_handle, cx);
        self.group_name_edit = Some(GroupNameEditState {
            group_id,
            input,
            _subscription: sub,
        });
        cx.notify();
    }

    pub(crate) fn commit_group_name_edit(&mut self, cx: &mut Context<'_, Self>) {
        let Some(edit) = self.group_name_edit.take() else {
            return;
        };
        let group_id = edit.group_id;
        let new_name = edit.input.read(cx).value().trim().to_string();
        if let Some(group) = self.task_groups.iter_mut().find(|g| g.id == group_id) {
            if group.name == new_name {
                cx.notify();
                return;
            }
            group.name.clone_from(&new_name);
        }
        let task_repo = self.task_repo.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { task_repo.rename_group(group_id, &new_name) })
                .await;
            if let Err(err) = result {
                error!(error = %err, "failed to rename task group");
                let _ = this.update(cx, |this, cx| {
                    this.status_message = Some("更新分组名称失败，请重试".into());
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn cancel_group_name_edit(&mut self, cx: &mut Context<'_, Self>) {
        if self.group_name_edit.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn set_group_color(
        &mut self,
        group_id: TaskGroupId,
        color_hex: u32,
        cx: &mut Context<'_, Self>,
    ) {
        self.clear_all_popovers();
        if let Some(group) = self.task_groups.iter_mut().find(|g| g.id == group_id) {
            group.color_hex = color_hex;
        }
        let task_repo = self.task_repo.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { task_repo.update_group_color(group_id, color_hex) })
                .await;
            if let Err(err) = result {
                error!(error = %err, "failed to update task group color");
                let _ = this.update(cx, |this, cx| {
                    this.status_message = Some("更新分组颜色失败，请重试".into());
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn dissolve_group(&mut self, group_id: TaskGroupId, cx: &mut Context<'_, Self>) {
        self.clear_all_popovers();
        if self
            .group_name_edit
            .as_ref()
            .is_some_and(|e| e.group_id == group_id)
        {
            self.group_name_edit = None;
        }
        self.task_groups.retain(|g| g.id != group_id);
        for task in &mut self.tasks {
            if task.group_id == Some(group_id) {
                task.group_id = None;
            }
        }
        let task_repo = self.task_repo.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { task_repo.dissolve_group(group_id) })
                .await;
            if let Err(err) = result {
                error!(error = %err, "failed to dissolve task group");
                let _ = this.update(cx, |this, cx| {
                    this.status_message = Some("解散分组失败，请重试".into());
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    /// Dissolves any in-memory task groups that have fewer than 2 remaining tasks.
    fn prune_small_groups_in_memory(&mut self) {
        let small_groups: Vec<TaskGroupId> = self
            .task_groups
            .iter()
            .filter(|g| {
                self.tasks
                    .iter()
                    .filter(|t| t.group_id == Some(g.id))
                    .count()
                    < 2
            })
            .map(|g| g.id)
            .collect();
        if small_groups.is_empty() {
            return;
        }
        for task in &mut self.tasks {
            if task.group_id.is_some_and(|gid| small_groups.contains(&gid)) {
                task.group_id = None;
            }
        }
        self.task_groups.retain(|g| !small_groups.contains(&g.id));
    }

    pub(crate) fn remove_selected_tasks_from_group(&mut self, cx: &mut Context<'_, Self>) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let target_ids: Vec<TaskId> = self
            .tasks
            .iter()
            .filter(|t| self.selected_task_ids.contains(&t.id) && t.group_id.is_some())
            .map(|t| t.id)
            .collect();
        if target_ids.is_empty() {
            return;
        }
        let shared_group = self
            .tasks
            .iter()
            .find(|t| target_ids.contains(&t.id))
            .and_then(|t| t.group_id);
        self.clear_all_popovers();

        let mut remaining = Vec::with_capacity(self.tasks.len());
        let mut removed = Vec::with_capacity(target_ids.len());
        for mut task in self.tasks.drain(..) {
            if target_ids.contains(&task.id) {
                task.group_id = None;
                removed.push(task);
            } else {
                remaining.push(task);
            }
        }
        let insert_pos = shared_group
            .and_then(|gid| remaining.iter().rposition(|t| t.group_id == Some(gid)))
            .map_or(remaining.len(), |last| last + 1);
        let mut rebuilt = Vec::with_capacity(remaining.len() + removed.len());
        rebuilt.extend(remaining.drain(..insert_pos));
        rebuilt.extend(removed);
        rebuilt.extend(remaining);
        self.tasks = rebuilt;

        self.prune_small_groups_in_memory();
        self.selected_task_ids.clear();

        let ordered_ids: Vec<TaskId> = self.tasks.iter().map(|t| t.id).collect();
        let task_repo = self.task_repo.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    task_repo.remove_tasks_from_group(project_id, &target_ids, &ordered_ids)
                })
                .await;
            if let Err(err) = result {
                error!(error = %err, "failed to remove selected tasks from group");
                let _ = this.update(cx, |this, cx| {
                    this.status_message = Some("退出分组失败，请重试".into());
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn remove_task_from_group(&mut self, task_id: TaskId, cx: &mut Context<'_, Self>) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let Some(idx) = self.tasks.iter().position(|t| t.id == task_id) else {
            return;
        };
        let Some(old_group_id) = self.tasks[idx].group_id else {
            return;
        };
        self.clear_all_popovers();

        // Move the task right after the last remaining task of its old group so the group stays contiguous.
        let mut task = self.tasks.remove(idx);
        task.group_id = None;
        let insert_pos = self
            .tasks
            .iter()
            .rposition(|t| t.group_id == Some(old_group_id))
            .map_or(idx.min(self.tasks.len()), |last| last + 1);
        self.tasks.insert(insert_pos, task);
        self.prune_small_groups_in_memory();

        let ordered_ids: Vec<TaskId> = self.tasks.iter().map(|t| t.id).collect();
        let task_repo = self.task_repo.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    task_repo.set_task_group_and_reorder(project_id, task_id, None, &ordered_ids)
                })
                .await;
            if let Err(err) = result {
                error!(error = %err, "failed to remove task from group");
                let _ = this.update(cx, |this, cx| {
                    this.status_message = Some("移出分组失败，请重试".into());
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    /// Moves one or more dragged tasks before or after `target_id`, updating
    /// their group membership to match `target_id` (joining its group or becoming
    /// ungrouped) and dissolving any groups left with fewer than 2 tasks.
    pub(crate) fn move_tasks_to_target(
        &mut self,
        source_ids: &[TaskId],
        target_id: TaskId,
        insert_after: bool,
        cx: &mut Context<'_, Self>,
    ) {
        if source_ids.is_empty() || source_ids.contains(&target_id) {
            return;
        }
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let Some(target_task) = self.tasks.iter().find(|t| t.id == target_id) else {
            return;
        };
        let target_group_id = target_task.group_id;

        let mut moved = Vec::with_capacity(source_ids.len());
        let mut remaining = Vec::with_capacity(self.tasks.len());
        for mut task in self.tasks.drain(..) {
            if source_ids.contains(&task.id) {
                task.group_id = target_group_id;
                moved.push(task);
            } else {
                remaining.push(task);
            }
        }
        if moved.is_empty() {
            self.tasks = remaining;
            return;
        }
        let base_idx = remaining
            .iter()
            .position(|t| t.id == target_id)
            .unwrap_or(remaining.len());
        let insert_idx = if insert_after {
            (base_idx + 1).min(remaining.len())
        } else {
            base_idx
        };
        let moved_ids: Vec<TaskId> = moved.iter().map(|t| t.id).collect();
        let mut rebuilt = Vec::with_capacity(remaining.len() + moved.len());
        rebuilt.extend(remaining.drain(..insert_idx));
        rebuilt.extend(moved);
        rebuilt.extend(remaining);
        self.tasks = rebuilt;
        self.prune_small_groups_in_memory();

        let ordered_ids: Vec<TaskId> = self.tasks.iter().map(|t| t.id).collect();
        let task_repo = self.task_repo.clone();

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    task_repo.move_tasks_group_and_reorder(
                        project_id,
                        &moved_ids,
                        target_group_id,
                        &ordered_ids,
                    )
                })
                .await;

            if let Err(err) = result {
                error!(error = %err, "failed to persist task move");
                let _ = this.update(cx, |this, cx| {
                    this.status_message = Some("保存任务排序失败，请重试".into());
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    /// Moves one or more dragged tasks out of any group to the end of the task list
    /// (e.g. when dropped onto a blank row), dissolving groups left with < 2 tasks.
    pub(crate) fn move_tasks_out_to_end(
        &mut self,
        source_ids: &[TaskId],
        cx: &mut Context<'_, Self>,
    ) {
        if source_ids.is_empty() {
            return;
        }
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let mut moved = Vec::with_capacity(source_ids.len());
        let mut remaining = Vec::with_capacity(self.tasks.len());
        for mut task in self.tasks.drain(..) {
            if source_ids.contains(&task.id) {
                task.group_id = None;
                moved.push(task);
            } else {
                remaining.push(task);
            }
        }
        if moved.is_empty() {
            self.tasks = remaining;
            return;
        }
        let moved_ids: Vec<TaskId> = moved.iter().map(|t| t.id).collect();
        remaining.extend(moved);
        self.tasks = remaining;
        self.prune_small_groups_in_memory();

        let ordered_ids: Vec<TaskId> = self.tasks.iter().map(|t| t.id).collect();
        let task_repo = self.task_repo.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    task_repo.move_tasks_group_and_reorder(
                        project_id,
                        &moved_ids,
                        None,
                        &ordered_ids,
                    )
                })
                .await;
            if let Err(err) = result {
                error!(error = %err, "failed to persist task ungroup drop");
                let _ = this.update(cx, |this, cx| {
                    this.status_message = Some("移出分组失败，请重试".into());
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    /// Moves an entire task group to the end of the project's task list.
    pub(crate) fn move_group_to_end(&mut self, group_id: TaskGroupId, cx: &mut Context<'_, Self>) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let mut group_tasks = Vec::new();
        let mut others = Vec::with_capacity(self.tasks.len());
        for task in self.tasks.drain(..) {
            if task.group_id == Some(group_id) {
                group_tasks.push(task);
            } else {
                others.push(task);
            }
        }
        if group_tasks.is_empty() {
            self.tasks = others;
            return;
        }
        others.extend(group_tasks);
        self.tasks = others;

        let ordered_ids: Vec<TaskId> = self.tasks.iter().map(|t| t.id).collect();
        let task_repo = self.task_repo.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { task_repo.reorder(project_id, &ordered_ids) })
                .await;
            if let Err(err) = result {
                error!(error = %err, "failed to persist group move to end");
                let _ = this.update(cx, |this, cx| {
                    this.status_message = Some("保存分组排序失败，请重试".into());
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    /// Moves an entire task group as a contiguous block before or after `target_task_id`.
    pub(crate) fn reorder_group(
        &mut self,
        group_id: TaskGroupId,
        target_task_id: TaskId,
        insert_after: bool,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        if self
            .tasks
            .iter()
            .find(|t| t.id == target_task_id)
            .is_none_or(|t| t.group_id == Some(group_id))
        {
            return;
        }
        let target_group = self
            .tasks
            .iter()
            .find(|t| t.id == target_task_id)
            .and_then(|t| t.group_id);

        let mut group_tasks = Vec::new();
        let mut others = Vec::with_capacity(self.tasks.len());
        for task in self.tasks.drain(..) {
            if task.group_id == Some(group_id) {
                group_tasks.push(task);
            } else {
                others.push(task);
            }
        }
        if group_tasks.is_empty() {
            self.tasks = others;
            return;
        }
        let insert_pos = match target_group {
            Some(tg) if insert_after => others
                .iter()
                .rposition(|t| t.group_id == Some(tg))
                .map_or(others.len(), |idx| idx + 1),
            Some(tg) => others
                .iter()
                .position(|t| t.group_id == Some(tg))
                .unwrap_or(others.len()),
            None if insert_after => others
                .iter()
                .position(|t| t.id == target_task_id)
                .map_or(others.len(), |idx| idx + 1),
            None => others
                .iter()
                .position(|t| t.id == target_task_id)
                .unwrap_or(others.len()),
        };
        let mut rebuilt = Vec::with_capacity(others.len() + group_tasks.len());
        rebuilt.extend(others.drain(..insert_pos));
        rebuilt.extend(group_tasks);
        rebuilt.extend(others);
        self.tasks = rebuilt;

        let ordered_ids: Vec<TaskId> = self.tasks.iter().map(|t| t.id).collect();
        let task_repo = self.task_repo.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { task_repo.reorder(project_id, &ordered_ids) })
                .await;
            if let Err(err) = result {
                error!(error = %err, "failed to persist group order");
                let _ = this.update(cx, |this, cx| {
                    this.status_message = Some("保存分组排序失败，请重试".into());
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn create_task_async(
        &mut self,
        project_id: ProjectId,
        payload: NewTask,
        cx: &mut Context<'_, Self>,
    ) {
        let task_repo = self.task_repo.clone();
        self.status_message = None;

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    task_repo.create(&payload)?;
                    task_repo.list_by_project(project_id)
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                if this.selected_project_id != Some(project_id) {
                    return;
                }
                match result {
                    Ok(tasks) => {
                        this.apply_tasks_and_adapt_timeline(tasks);
                        this.status_message = None;
                    }
                    Err(err) => {
                        error!(error = %err, "failed to create task");
                        this.status_message = Some("创建任务失败，请重试".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn update_task_async(
        &mut self,
        task_id: TaskId,
        payload: UpdateTask,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let task_repo = self.task_repo.clone();
        self.status_message = None;

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    task_repo.update(task_id, &payload)?;
                    task_repo.list_by_project(project_id)
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                if this.selected_project_id != Some(project_id) {
                    return;
                }
                match result {
                    Ok(tasks) => {
                        this.apply_tasks_and_adapt_timeline(tasks);
                        this.status_message = None;
                    }
                    Err(err) => {
                        error!(error = %err, "failed to update task");
                        this.status_message = Some("更新任务失败，请重试".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn begin_new_task(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.selected_project_id.is_none() {
            return;
        }
        if self.filters_active() {
            self.clear_task_filters(cx);
        }
        self.begin_blank_row_edit(0, window, cx);
    }

    pub(crate) fn duplicate_task(&mut self, task_id: TaskId, cx: &mut Context<'_, Self>) {
        let Some(task) = self.tasks.iter().find(|task| task.id == task_id).cloned() else {
            return;
        };
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let payload = NewTask {
            project_id,
            title: format!("{} 副本", task.title),
            priority: task.priority,
            assignees: task.assignees.clone(),
            dependencies: task.dependencies.clone(),
            expected_launch_date: task.expected_launch_date,
            start_date: task.start_date,
            test_submit_date: task.test_submit_date,
            end_date: task.end_date,
            status: task.status,
        };
        self.create_task_async(project_id, payload, cx);
    }

    pub(crate) fn request_delete_project(
        &mut self,
        project_id: ProjectId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(project) = self.projects.iter().find(|p| p.id == project_id).cloned() else {
            return;
        };
        let task_count = self
            .project_summaries
            .get(&project_id)
            .map_or(0, |summary| summary.total_tasks);
        let message = if task_count > 0 {
            format!(
                "确定删除项目「{}」及其中的 {task_count} 个任务？此操作无法撤销。",
                project.name
            )
        } else {
            format!("确定删除项目「{}」？此操作无法撤销。", project.name)
        };
        self.open_confirm_dialog(
            ConfirmDialog {
                title: "删除项目".into(),
                message,
                confirm_label: "删除项目".into(),
                action: ConfirmAction::DeleteProject(project_id),
            },
            window,
            cx,
        );
    }

    pub(crate) fn request_delete_task(
        &mut self,
        task_id: TaskId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(task) = self.tasks.iter().find(|task| task.id == task_id).cloned() else {
            return;
        };
        let message = format!(
            "确定删除任务「{}」？其交付阶段记录将一并删除，此操作无法撤销。",
            task.title
        );
        self.open_confirm_dialog(
            ConfirmDialog {
                title: "删除任务".into(),
                message,
                confirm_label: "删除任务".into(),
                action: ConfirmAction::DeleteTask(task_id),
            },
            window,
            cx,
        );
    }

    pub(crate) fn request_delete_stage_from_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(editor) = &self.stage_editor else {
            return;
        };
        let task_id = editor.task_id;
        let stage_id = editor.stage_id;
        let task_title = self
            .tasks
            .iter()
            .find(|task| task.id == task_id)
            .map_or_default(|task| task.title.clone());
        let stage_label = self
            .tasks
            .iter()
            .find(|task| task.id == task_id)
            .and_then(|task| task.stages.iter().find(|stage| stage.id == stage_id))
            .map_or_default(|stage| stage.stage_key.label().to_string());
        self.open_confirm_dialog(
            ConfirmDialog {
                title: "删除阶段".into(),
                message: format!(
                    "确定删除任务「{task_title}」的「{stage_label}」阶段？此操作无法撤销。"
                ),
                confirm_label: "删除阶段".into(),
                action: ConfirmAction::DeleteStage { task_id, stage_id },
            },
            window,
            cx,
        );
    }

    pub(crate) fn request_rollback_to_task_stage(
        &mut self,
        task_id: TaskId,
        target_stage_id: StageId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(task) = self.tasks.iter().find(|task| task.id == task_id).cloned() else {
            return;
        };
        let Some(target) = task.stages.iter().find(|stage| stage.id == target_stage_id) else {
            return;
        };
        let message = format!(
            "确定将任务「{}」回退到「{}」阶段？后续阶段进度将被重置，此操作无法撤销。",
            task.title,
            target.stage_key.label()
        );
        self.open_confirm_dialog(
            ConfirmDialog {
                title: "回退阶段".into(),
                message,
                confirm_label: "回退阶段".into(),
                action: ConfirmAction::RollbackStage {
                    task_id,
                    target_stage_id,
                },
            },
            window,
            cx,
        );
    }

    pub(crate) fn request_reset_task_stage(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(task) = self.tasks.iter().find(|task| task.id == task_id).cloned() else {
            return;
        };
        let Some(stage) = task.stages.iter().find(|stage| stage.id == stage_id) else {
            return;
        };
        let message = format!(
            "确定将任务「{}」的「{}」阶段重置为未开始？当前进度将丢失，此操作无法撤销。",
            task.title,
            stage.stage_key.label()
        );
        self.open_confirm_dialog(
            ConfirmDialog {
                title: "重置阶段".into(),
                message,
                confirm_label: "重置阶段".into(),
                action: ConfirmAction::ResetStage { task_id, stage_id },
            },
            window,
            cx,
        );
    }

    fn open_confirm_dialog(
        &mut self,
        dialog: ConfirmDialog,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.clear_all_popovers();
        self.stage_adjust_prompt = None;
        self.context_menu = None;
        self.confirm_dialog = Some(dialog);
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(crate) fn cancel_confirm_dialog(&mut self, cx: &mut Context<'_, Self>) {
        if self.confirm_dialog.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn accept_confirm_dialog(&mut self, cx: &mut Context<'_, Self>) {
        let Some(dialog) = self.confirm_dialog.take() else {
            return;
        };
        match dialog.action {
            ConfirmAction::DeleteProject(project_id) => self.delete_project(project_id, cx),
            ConfirmAction::DeleteTask(task_id) => self.delete_task(task_id, cx),
            ConfirmAction::DeleteStage { task_id, stage_id } => {
                let matches_editor = self
                    .stage_editor
                    .as_ref()
                    .is_some_and(|editor| editor.task_id == task_id && editor.stage_id == stage_id);
                if matches_editor {
                    self.delete_stage_from_editor(cx);
                } else {
                    self.apply_stage_action_async(task_id, StageAction::Delete { stage_id }, cx);
                }
            }
            ConfirmAction::RollbackStage {
                task_id,
                target_stage_id,
            } => self.rollback_to_task_stage(task_id, target_stage_id, cx),
            ConfirmAction::ResetStage { task_id, stage_id } => {
                self.reset_current_task_stage(task_id, stage_id, cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn delete_task(&mut self, task_id: TaskId, cx: &mut Context<'_, Self>) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        self.clear_all_popovers();
        self.active_cell_edit = None;
        if self.selected_task_id == Some(task_id) {
            self.selected_task_id = None;
        }
        let task_repo = self.task_repo.clone();

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    task_repo.delete(task_id)?;
                    let tasks = task_repo.list_by_project(project_id)?;
                    let groups = task_repo.list_groups_by_project(project_id)?;
                    Ok::<_, flux_storage::StorageError>((tasks, groups))
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                if this.selected_project_id != Some(project_id) {
                    return;
                }
                match result {
                    Ok((tasks, groups)) => {
                        this.task_groups = groups;
                        this.selected_task_ids.retain(|id| *id != task_id);
                        this.apply_tasks_and_adapt_timeline(tasks);
                        this.status_message = None;
                    }
                    Err(err) => {
                        error!(error = %err, "failed to delete task");
                        this.status_message = Some("删除任务失败，请重试".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn start_sidebar_resize(&mut self, start_x: f32, cx: &mut Context<'_, Self>) {
        if !SIDEBAR_RESIZABLE {
            return;
        }
        self.resizing_sidebar = Some((start_x, self.sidebar_width));
        cx.notify();
    }

    pub(crate) fn start_split_resize(&mut self, start_x: f32, cx: &mut Context<'_, Self>) {
        self.resizing_split = Some((start_x, self.table_pane_width));
        cx.notify();
    }

    pub(crate) fn start_table_scrollbar_drag(&mut self, start_x: f32, cx: &mut Context<'_, Self>) {
        let current_scroll: f32 = (-f32::from(self.table_h_scroll.offset().x)).max(0.0);
        self.dragging_table_scrollbar = Some((start_x, current_scroll));
        cx.notify();
    }

    pub(crate) fn total_table_columns_width(&self) -> f32 {
        self.col_widths
            .iter()
            .zip(self.col_visible.iter())
            .filter_map(|(&w, &visible)| visible.then_some(w))
            .sum()
    }

    /// Computes an adaptive timeline range and default viewport anchor:
    /// - If `earliest > today` (or no tasks): default left edge is `today - 1`.
    /// - If `earliest <= today` and `today - earliest <= 4`: default left edge is `earliest - 1`.
    /// - If `earliest < today` and `today - earliest > 4`: default left edge is `today - 4`
    ///   (while still allowing scrolling left to `earliest - 1`).
    pub(crate) fn compute_timeline_window(&self) -> (SimpleDate, usize) {
        let today = SimpleDate::today();
        let stage_dates = self.tasks.iter().flat_map(|task| {
            task.stages.iter().flat_map(|stage| {
                [
                    stage.planned_end,
                    stage.ready_date(),
                    stage.started_date(),
                    stage.completed_date(),
                ]
            })
        });
        let milestone_dates = self.tasks.iter().flat_map(|task| {
            task.milestones
                .iter()
                .filter_map(|m| m.actual_date().or(m.planned_date))
        });
        let earliest_start = self
            .tasks
            .iter()
            .map(|t| t.start_date)
            .chain(stage_dates.clone().flatten())
            .min();
        let default_left = compute_default_left_date(today, earliest_start);
        let mut min_date = earliest_start.map_or(default_left, |earliest| {
            default_left.min(earliest.add_days(-1))
        });
        match self.timeline_scale {
            TimelineScale::Day => {}
            TimelineScale::Week => {
                // Align to Monday so weekly header blocks and grid lines start cleanly.
                let wd = i64::from(min_date.weekday_monday_zero());
                if wd > 0 {
                    min_date = min_date.add_days(-wd);
                }
            }
            TimelineScale::Month => {
                // Align to the first day of the month for crisp monthly columns.
                if let Some(month_start) = SimpleDate::new(min_date.year(), min_date.month(), 1) {
                    min_date = month_start;
                }
            }
        }

        let project_release = self.selected_project().and_then(|p| p.next_release_date);
        let latest_tail = self
            .tasks
            .iter()
            .map(|t| {
                t.expected_launch_date
                    .map_or(t.end_date, |launch| t.end_date.max(launch))
            })
            .chain(stage_dates.flatten())
            .chain(milestone_dates)
            .chain(project_release)
            .max();
        let min_span = self.timeline_scale.min_span_days();
        let tail_pad = match self.timeline_scale {
            TimelineScale::Day => 7,
            TimelineScale::Week => 14,
            TimelineScale::Month => 30,
        };
        let max_date = latest_tail
            .map_or(today.add_days(25), |tail| tail.add_days(tail_pad))
            .max(default_left.add_days(30))
            .max(today.add_days(20))
            .max(min_date.add_days(min_span - 1));

        let span = (min_date.days_between(max_date) + 1).clamp(min_span, 730);
        let total_days = usize::try_from(span).unwrap_or(31);
        (min_date, total_days)
    }

    /// Replaces `self.tasks`, refreshes the active project's sidebar summary,
    /// and adapts the horizontal scroll offset cleanly.
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    fn apply_tasks_and_adapt_timeline(&mut self, new_tasks: Vec<GanttTask>) {
        let (old_start, _) = self.compute_timeline_window();
        let old_scroll_x = (-f32::from(self.timeline_h_scroll.offset().x)).max(0.0);
        let viewed_days = (old_scroll_x / self.day_width()).round() as i64;
        let viewed_date = old_start.add_days(viewed_days);

        self.tasks = new_tasks;
        self.hovered_stage = None;
        self.hovered_wait_stage = None;
        self.hovered_expected_stage = None;
        if let Some(project_id) = self.selected_project_id {
            self.project_summaries
                .insert(project_id, summarize_tasks(&self.tasks));
        }

        let (new_start, new_total_days) = self.compute_timeline_window();
        let new_offset_days = new_start.days_between(viewed_date).max(0);
        let new_total_w = (new_total_days as f32) * self.day_width();
        let max_scroll = (new_total_w - 240.0).max(0.0);
        let next_scroll = ((new_offset_days as f32) * self.day_width()).clamp(0.0, max_scroll);
        self.set_timeline_horizontal_scroll(next_scroll);
    }

    pub(crate) fn set_hovered_stage(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        hovered: bool,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if hovered {
            if self.hovered_stage != Some((task_id, stage_id)) {
                self.hovered_stage = Some((task_id, stage_id));
                self.hover_anchor = window.mouse_position();
                cx.notify();
            }
        } else if self.hovered_stage == Some((task_id, stage_id)) {
            self.hovered_stage = None;
            cx.notify();
        }
    }

    pub(crate) fn set_hovered_wait_stage(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        hovered: bool,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if hovered {
            if self.hovered_wait_stage != Some((task_id, stage_id)) {
                self.hovered_wait_stage = Some((task_id, stage_id));
                self.hover_anchor = window.mouse_position();
                cx.notify();
            }
        } else if self.hovered_wait_stage == Some((task_id, stage_id)) {
            self.hovered_wait_stage = None;
            cx.notify();
        }
    }

    pub(crate) fn set_hovered_expected_stage(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        hovered: bool,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if hovered {
            self.hovered_expected_stage = Some((task_id, stage_id));
            self.hover_pending_task = None;
            self.hover_task_timer = None;
            self.hovered_timeline_task = Some(task_id);
            self.hover_anchor = window.mouse_position();
            cx.notify();
        } else if self.hovered_expected_stage == Some((task_id, stage_id)) {
            self.hovered_expected_stage = None;
            if self.bar_hovered_task == Some(task_id) {
                self.hovered_timeline_task = Some(task_id);
                self.hover_anchor = window.mouse_position();
            } else if self.hovered_timeline_task == Some(task_id) {
                self.hovered_timeline_task = None;
            }
            cx.notify();
        }
    }

    pub(crate) fn set_hovered_timeline_task(
        &mut self,
        task_id: TaskId,
        hovered: bool,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if hovered {
            self.bar_hovered_task = Some(task_id);
            if self.hovered_timeline_task == Some(task_id)
                || self.hover_pending_task == Some(task_id)
            {
                return;
            }
            self.hover_pending_task = Some(task_id);
            self.hovered_timeline_task = None;
            self.hover_anchor = window.mouse_position();
            self.hover_task_timer = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(220))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if this.hover_pending_task == Some(task_id) {
                        this.hover_pending_task = None;
                        this.hovered_timeline_task = Some(task_id);
                        cx.notify();
                    }
                });
            }));
            cx.notify();
        } else {
            if self.bar_hovered_task == Some(task_id) {
                self.bar_hovered_task = None;
            }
            let mut changed = false;
            if self.hover_pending_task == Some(task_id) {
                self.hover_pending_task = None;
                self.hover_task_timer = None;
                changed = true;
            }
            if self.hovered_timeline_task == Some(task_id)
                && self
                    .hovered_expected_stage
                    .is_none_or(|(expected_task, _)| expected_task != task_id)
            {
                self.hovered_timeline_task = None;
                changed = true;
            }
            if changed {
                cx.notify();
            }
        }
    }

    /// Positions the timeline viewport at the adaptive default left date.
    #[allow(clippy::cast_precision_loss)]
    pub(crate) fn scroll_timeline_to_default(&self) {
        let today = SimpleDate::today();
        let earliest_start = self.tasks.iter().map(|t| t.start_date).min();
        let default_left = compute_default_left_date(today, earliest_start);
        let (timeline_start, _) = self.compute_timeline_window();
        let offset_days = timeline_start.days_between(default_left).max(0);
        let scroll_x = (offset_days as f32) * self.day_width();
        self.set_timeline_horizontal_scroll(scroll_x);
    }

    pub(crate) fn start_timeline_pan(&mut self, start_x: f32, cx: &mut Context<'_, Self>) {
        let current_scroll = (-f32::from(self.timeline_h_scroll.offset().x)).max(0.0);
        self.panning_timeline = Some((start_x, current_scroll));
        cx.notify();
    }

    pub(crate) fn start_timeline_scrollbar_drag(
        &mut self,
        start_x: f32,
        cx: &mut Context<'_, Self>,
    ) {
        let current_scroll = (-f32::from(self.timeline_h_scroll.offset().x)).max(0.0);
        self.dragging_timeline_scrollbar = Some((start_x, current_scroll));
        cx.notify();
    }

    pub(crate) fn jump_timeline_to_today(&mut self, cx: &mut Context<'_, Self>) {
        self.scroll_timeline_to_default();
        cx.notify();
    }

    fn set_timeline_horizontal_scroll(&self, next_scroll: f32) {
        self.timeline_h_scroll
            .set_offset(point(px(-next_scroll), px(0.0)));
    }

    /// Handles horizontal scrolling in the left task table so the sticky header
    /// and custom horizontal scrollbar stay in sync.
    pub(crate) fn on_task_table_scroll(&mut self, cx: &mut Context<'_, Self>) {
        let total_w = self.total_table_columns_width();
        let pane_w = self.table_pane_width.min(total_w);
        let max_h = (total_w - pane_w).max(0.0);
        let cur_h = self.table_h_scroll.offset();
        let clamped_x = f32::from(cur_h.x).clamp(-max_h, 0.0);
        if (f32::from(cur_h.x) - clamped_x).abs() > 0.5 || f32::from(cur_h.y).abs() > 0.5 {
            self.table_h_scroll
                .set_offset(point(px(clamped_x), px(0.0)));
        }
        cx.notify();
    }

    /// Handles horizontal scrolling in the timeline pane so the sticky header
    /// and custom horizontal scrollbar stay in sync.
    pub(crate) fn on_timeline_scroll(&mut self, cx: &mut Context<'_, Self>) {
        let max_h = f32::from(self.timeline_h_scroll.max_offset().x).max(0.0);
        let offset = self.timeline_h_scroll.offset();
        let clamped_x = f32::from(offset.x).clamp(-max_h, 0.0);
        if (f32::from(offset.x) - clamped_x).abs() > 0.5 || f32::from(offset.y).abs() > 0.5 {
            self.timeline_h_scroll
                .set_offset(point(px(clamped_x), px(0.0)));
        }
        cx.notify();
    }

    /// Starts dragging a task bar (move body, or resize from an edge handle).
    pub(crate) fn start_bar_drag(
        &mut self,
        task_id: TaskId,
        mode: BarDragMode,
        start_x: f32,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(task) = self.tasks.iter().find(|task| task.id == task_id) else {
            return;
        };
        if task.status == TaskStatus::Done {
            return;
        }
        let original_start = task.start_date;
        let original_end = task.end_date.max(task.start_date);
        self.clear_all_popovers();
        self.selected_task_id = Some(task_id);
        self.selected_task_ids = vec![task_id];
        self.bar_drag = Some(BarDragState {
            task_id,
            mode,
            start_x,
            original_start,
            original_end,
            current_start: original_start,
            current_end: original_end,
        });
        cx.notify();
    }

    /// Starts dragging an in-progress pipeline stage block to adjust its start date.
    pub(crate) fn start_stage_drag(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        start_x: f32,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(task) = self.tasks.iter().find(|task| task.id == task_id) else {
            return;
        };
        let Some(stage_idx) = task.stages.iter().position(|stage| stage.id == stage_id) else {
            return;
        };
        let stage = &task.stages[stage_idx];
        if stage.state() != StageState::InProgress {
            return;
        }
        let Some(original_start) = stage.started_date() else {
            return;
        };
        let prev_completed = task.stages[..stage_idx]
            .iter()
            .rev()
            .find_map(|prev| (!prev.skipped).then(|| prev.completed_date()).flatten());
        let min_start = stage.ready_date().or(prev_completed);
        let max_start = SimpleDate::today().max(original_start);

        self.clear_all_popovers();
        self.selected_task_id = Some(task_id);
        self.selected_task_ids = vec![task_id];
        self.stage_drag = Some(StageDragState {
            task_id,
            stage_id,
            start_x,
            original_start,
            current_start: original_start,
            min_start,
            max_start,
        });
        cx.notify();
    }

    pub(crate) fn start_column_resize(
        &mut self,
        col_index: usize,
        start_x: f32,
        cx: &mut Context<'_, Self>,
    ) {
        if col_index >= self.col_widths.len() {
            return;
        }
        self.resizing_col = Some(ColumnResizeState {
            col_index,
            start_x,
            start_width: self.col_widths[col_index],
        });
        cx.notify();
    }

    #[allow(clippy::cast_possible_truncation)]
    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.last_mouse_pos = event.position;
        if self.hover_pending_task.is_some() {
            self.hover_anchor = event.position;
        }
        let current_x: f32 = event.position.x.into();
        if self.dragging_transparency_slider {
            self.update_transparency_from_x(current_x, window, cx);
            return;
        }
        let viewport_width = f32::from(window.viewport_size().width);
        if let Some(mut drag) = self.stage_drag {
            let delta_days = ((current_x - drag.start_x) / self.day_width()).round() as i64;
            let mut next = drag.original_start.add_days(delta_days).min(drag.max_start);
            if let Some(min_start) = drag.min_start {
                next = next.max(min_start);
            }
            if next != drag.current_start {
                drag.current_start = next;
                self.stage_drag = Some(drag);
                cx.notify();
            }
            return;
        }
        if let Some(mut drag) = self.bar_drag {
            let day_width = self.day_width();
            let delta_days = ((current_x - drag.start_x) / day_width).round() as i64;
            let calendar = Arc::clone(&self.calendar);
            let scope = self.scope_for_task_id(drag.task_id);
            let duration_workdays = calendar
                .workdays_inclusive(drag.original_start, drag.original_end, scope)
                .max(1);
            let (start, end) = match drag.mode {
                BarDragMode::Move => {
                    if delta_days == 0 {
                        (drag.original_start, drag.original_end)
                    } else {
                        let raw_start = drag.original_start.add_days(delta_days);
                        let snapped_start =
                            calendar.snap_near_reference(raw_start, drag.original_start, scope);
                        let snapped_end =
                            calendar.shift_workdays(snapped_start, duration_workdays - 1, scope);
                        (snapped_start, snapped_end.max(snapped_start))
                    }
                }
                BarDragMode::ResizeStart => {
                    if delta_days == 0 {
                        (drag.original_start, drag.original_end)
                    } else {
                        let raw = drag
                            .original_start
                            .add_days(delta_days)
                            .min(drag.original_end);
                        let mut snapped =
                            calendar.snap_near_reference(raw, drag.original_start, scope);
                        if snapped > drag.original_end {
                            snapped = drag.original_end;
                        }
                        (snapped, drag.original_end)
                    }
                }
                BarDragMode::ResizeEnd => {
                    if delta_days == 0 {
                        (drag.original_start, drag.original_end)
                    } else {
                        let raw = drag
                            .original_end
                            .add_days(delta_days)
                            .max(drag.original_start);
                        let mut snapped =
                            calendar.snap_near_reference(raw, drag.original_end, scope);
                        if snapped < drag.original_start {
                            snapped = drag.original_start;
                        }
                        (drag.original_start, snapped)
                    }
                }
            };
            if start != drag.current_start || end != drag.current_end {
                drag.current_start = start;
                drag.current_end = end;
                self.bar_drag = Some(drag);
                cx.notify();
            }
            return;
        }
        if let Some(mut drag) = self.expected_marker_drag {
            let delta_days = ((current_x - drag.start_x) / self.day_width()).round() as i64;
            let (timeline_start, total_days) = self.compute_timeline_window();
            let max_offset = i64::try_from(total_days.saturating_sub(1)).unwrap_or(0);
            let max_date = timeline_start.add_days(max_offset);
            let raw_date = drag
                .original_date
                .add_days(delta_days)
                .clamp(timeline_start, max_date);
            let scope = self.scope_for_task_id(drag.task_id);
            let mut next_date = if raw_date == drag.original_date {
                drag.original_date
            } else {
                self.calendar
                    .snap_near_reference(raw_date, drag.original_date, scope)
            };
            if next_date > max_date {
                next_date = self
                    .calendar
                    .prev_workday_on_or_before(max_date, scope)
                    .max(timeline_start);
            }
            if next_date != drag.current_date {
                drag.current_date = next_date;
                self.expected_marker_drag = Some(drag);
                cx.notify();
            }
            return;
        }
        if let Some((start_x, start_width)) = self.resizing_sidebar {
            let available_max = (viewport_width - MIN_TABLE_PANE_WIDTH - 240.0)
                .clamp(MIN_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH);
            self.sidebar_width =
                (start_width + (current_x - start_x)).clamp(MIN_SIDEBAR_WIDTH, available_max);
            cx.notify();
            return;
        }
        if let Some((start_x, start_width)) = self.resizing_split {
            let sidebar_reserved = if self.sidebar_visible {
                self.sidebar_width
            } else {
                0.0
            };
            let available_max = (viewport_width - sidebar_reserved - 240.0)
                .clamp(MIN_TABLE_PANE_WIDTH, MAX_TABLE_PANE_WIDTH);
            let max_w = self
                .total_table_columns_width()
                .clamp(MIN_TABLE_PANE_WIDTH, available_max);
            self.table_pane_width =
                (start_width + (current_x - start_x)).clamp(MIN_TABLE_PANE_WIDTH, max_w);
            let max_scroll = (self.total_table_columns_width() - self.table_pane_width).max(0.0);
            let cur_scroll = (-f32::from(self.table_h_scroll.offset().x)).clamp(0.0, max_scroll);
            self.table_h_scroll
                .set_offset(point(px(-cur_scroll), px(0.0)));
            cx.notify();
            return;
        }
        if let Some((start_x, start_scroll)) = self.dragging_table_scrollbar {
            let total_w = self.total_table_columns_width();
            let pane_w = self.table_pane_width.min(total_w);
            let max_scroll = (total_w - pane_w).max(0.0);
            if max_scroll > 0.0 {
                let track_w = (pane_w - 8.0).max(40.0);
                let thumb_w = ((pane_w / total_w) * track_w).clamp(32.0, track_w);
                let movable = (track_w - thumb_w).max(1.0);
                let delta_scroll = ((current_x - start_x) / movable) * max_scroll;
                let next_scroll = (start_scroll + delta_scroll).clamp(0.0, max_scroll);
                self.table_h_scroll
                    .set_offset(point(px(-next_scroll), px(0.0)));
                cx.notify();
            }
            return;
        }
        if let Some((start_x, start_scroll)) = self.panning_timeline {
            let max_scroll = f32::from(self.timeline_h_scroll.max_offset().x).max(0.0);
            let next_scroll = (start_scroll - (current_x - start_x)).clamp(0.0, max_scroll);
            self.set_timeline_horizontal_scroll(next_scroll);
            cx.notify();
            return;
        }
        if let Some((start_x, start_scroll)) = self.dragging_timeline_scrollbar {
            let max_scroll = f32::from(self.timeline_h_scroll.max_offset().x).max(0.0);
            if max_scroll > 0.0 {
                let (_, total_days) = self.compute_timeline_window();
                #[allow(clippy::cast_precision_loss)]
                let total_w = (total_days as f32) * self.day_width();
                let viewport_w = (total_w - max_scroll).max(120.0);
                let track_w = (viewport_w - 64.0).max(80.0);
                let thumb_w = ((viewport_w / total_w) * track_w).clamp(36.0, track_w);
                let movable = (track_w - thumb_w).max(1.0);
                let delta_scroll = ((current_x - start_x) / movable) * max_scroll;
                let next_scroll = (start_scroll + delta_scroll).clamp(0.0, max_scroll);
                self.set_timeline_horizontal_scroll(next_scroll);
                cx.notify();
            }
            return;
        }
        if let Some(resize) = self.resizing_col {
            let delta = current_x - resize.start_x;
            let min_w = MIN_COL_WIDTHS[resize.col_index];
            self.col_widths[resize.col_index] =
                (resize.start_width + delta).clamp(min_w, MAX_COL_WIDTH);
            cx.notify();
            return;
        }
        if self.hovered_timeline_task.is_some() {
            let dx = (f32::from(event.position.x) - f32::from(self.hover_anchor.x)).abs();
            let dy = (f32::from(event.position.y) - f32::from(self.hover_anchor.y)).abs();
            if dx >= 2.0 || dy >= 2.0 {
                self.hover_anchor = event.position;
                cx.notify();
            }
        }
    }

    fn on_mouse_up(
        &mut self,
        _event: &MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let mut changed = false;
        let mut layout_changed = false;
        if let Some(drag) = self.stage_drag.take() {
            if drag.current_start != drag.original_start
                && let Some(stage) = self
                    .tasks
                    .iter()
                    .find(|task| task.id == drag.task_id)
                    .and_then(|task| task.stages.iter().find(|s| s.id == drag.stage_id))
                    .cloned()
            {
                let payload = UpdateStage {
                    started_at: Some(noon_timestamp(drag.current_start)),
                    completed_at: None,
                    note: stage.note,
                    assignees: stage.assignees,
                };
                self.update_stage_async(drag.task_id, drag.stage_id, payload, None, cx);
            }
            changed = true;
        }
        if let Some(drag) = self.bar_drag.take() {
            if (drag.current_start != drag.original_start || drag.current_end != drag.original_end)
                && let Some(task) = self
                    .tasks
                    .iter()
                    .find(|task| task.id == drag.task_id)
                    .cloned()
            {
                let mut payload = update_payload_from(&task);
                payload.start_date = drag.current_start;
                payload.end_date = drag.current_end;
                self.update_task_async(drag.task_id, payload, cx);
            }
            changed = true;
        }
        if let Some(drag) = self.expected_marker_drag.take() {
            if drag.current_date != drag.original_date {
                self.selected_task_id = Some(drag.task_id);
                self.update_stage_plan_async(
                    drag.task_id,
                    drag.stage_id,
                    Some(drag.current_date),
                    cx,
                );
            }
            changed = true;
        }
        if self.dragging_transparency_slider {
            self.dragging_transparency_slider = false;
            self.persist_config(cx);
            changed = true;
        }
        if self.resizing_sidebar.take().is_some() {
            changed = true;
            layout_changed = true;
        }
        if self.resizing_split.take().is_some() {
            changed = true;
            layout_changed = true;
        }
        if self.dragging_table_scrollbar.take().is_some() {
            changed = true;
        }
        if self.panning_timeline.take().is_some() {
            changed = true;
        }
        if self.dragging_timeline_scrollbar.take().is_some() {
            changed = true;
        }
        if self.resizing_col.take().is_some() {
            changed = true;
            layout_changed = true;
        }
        if layout_changed {
            self.persist_ui_state(cx);
        }
        if changed {
            cx.notify();
        }
    }
}

impl Focusable for WorkspaceView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl WorkspaceView {
    pub(crate) fn toggle_calendar_only(&mut self, cx: &mut Context<'_, Self>) {
        if self.active_cell_edit.is_some() {
            self.commit_cell_edit(cx);
        }
        self.clear_all_popovers();
        self.calendar_only = !self.calendar_only;
        self.persist_ui_state(cx);
        register_app_menus(cx, Some(self.col_visible));
        cx.notify();
    }

    /// Returns a reference to the live user configuration.
    pub fn config(&self) -> &AppConfig {
        &self.config
    }

    /// Opens the macOS Settings modal (`⌘,`).
    pub fn open_settings(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.clear_all_popovers();
        self.settings_open = true;
        self.settings_error = None;
        self.recording_shortcut_id = None;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(crate) fn close_settings(&mut self, cx: &mut Context<'_, Self>) {
        if self.recording_shortcut_id.take().is_some() {
            register_keybindings(cx, &self.config.keybindings);
        }
        self.settings_open = false;
        self.settings_error = None;
        cx.notify();
    }

    pub(crate) fn set_settings_tab(&mut self, tab: SettingsTab, cx: &mut Context<'_, Self>) {
        if self.recording_shortcut_id.take().is_some() {
            register_keybindings(cx, &self.config.keybindings);
        }
        self.settings_tab = tab;
        self.settings_error = None;
        if tab == SettingsTab::Calendar {
            self.reload_calendar(cx);
        }
        cx.notify();
    }

    pub(crate) fn set_theme_mode(
        &mut self,
        mode: ThemeMode,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.config.theme == mode {
            return;
        }
        self.config.theme = mode;
        let next_theme = Theme::from_config(&self.config, window.appearance());
        cx.set_global(next_theme);
        self.persist_config(cx);
        cx.refresh_windows();
        cx.notify();
    }

    pub(crate) fn set_font_size_preset(
        &mut self,
        preset: FontSizePreset,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.config.font_size == preset {
            return;
        }
        self.config.font_size = preset;
        let next_theme = Theme::from_config(&self.config, window.appearance());
        cx.set_global(next_theme);
        self.persist_config(cx);
        cx.refresh_windows();
        cx.notify();
    }

    pub(crate) fn set_sidebar_transparency(
        &mut self,
        transparency: u8,
        persist: bool,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let clamped = transparency.min(100);
        if self.config.sidebar_transparency != clamped {
            self.config.sidebar_transparency = clamped;
            let next_theme = Theme::from_config(&self.config, window.appearance());
            cx.set_global(next_theme);
            cx.refresh_windows();
            cx.notify();
        }
        if persist {
            self.persist_config(cx);
        }
    }

    pub(crate) fn start_transparency_slider_drag(
        &mut self,
        pointer_x: f32,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.dragging_transparency_slider = true;
        self.update_transparency_from_x(pointer_x, window, cx);
    }

    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    pub(crate) fn update_transparency_from_x(
        &mut self,
        pointer_x: f32,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some((left, width)) = self.transparency_slider_bounds.get() else {
            return;
        };
        if width <= 1.0 {
            return;
        }
        let ratio = ((pointer_x - left) / width).clamp(0.0, 1.0);
        let next_value = (ratio * 100.0).round() as u8;
        self.set_sidebar_transparency(next_value, false, window, cx);
    }

    pub(crate) fn begin_shortcut_recording(
        &mut self,
        spec_id: &'static str,
        cx: &mut Context<'_, Self>,
    ) {
        if self.recording_shortcut_id == Some(spec_id) {
            self.cancel_shortcut_recording(cx);
            return;
        }
        self.recording_shortcut_id = Some(spec_id);
        self.settings_error = None;
        cx.clear_key_bindings();
        cx.notify();
    }

    pub(crate) fn cancel_shortcut_recording(&mut self, cx: &mut Context<'_, Self>) {
        if self.recording_shortcut_id.take().is_some() {
            register_keybindings(cx, &self.config.keybindings);
            self.settings_error = None;
            cx.notify();
        }
    }

    pub(crate) fn reset_shortcut(&mut self, spec_id: &'static str, cx: &mut Context<'_, Self>) {
        self.recording_shortcut_id = None;
        self.settings_error = None;
        self.config.keybindings.remove(spec_id);
        register_keybindings(cx, &self.config.keybindings);
        self.persist_config(cx);
        cx.notify();
    }

    pub(crate) fn reset_all_shortcuts(&mut self, cx: &mut Context<'_, Self>) {
        self.recording_shortcut_id = None;
        self.settings_error = None;
        self.config.keybindings.clear();
        register_keybindings(cx, &self.config.keybindings);
        self.persist_config(cx);
        cx.notify();
    }

    fn persist_config(&self, cx: &mut Context<'_, Self>) {
        let config_path = self.paths.config_file();
        let snapshot = self.config.clone();
        cx.background_executor()
            .spawn(async move {
                if let Err(err) = snapshot.save(&config_path) {
                    error!(error = %err, "failed to persist config.toml");
                }
            })
            .detach();
    }

    fn on_root_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(spec_id) = self.recording_shortcut_id {
            if !event.keystroke.modifiers.modified() && event.keystroke.key == "escape" {
                self.cancel_shortcut_recording(cx);
                cx.stop_propagation();
                return;
            }
            if let Some(recorded) = keystroke_to_spec(&event.keystroke) {
                let conflict = SHORTCUT_SPECS.iter().find(|other| {
                    other.id != spec_id
                        && effective_key_for(other, &self.config.keybindings) == recorded
                });
                if let Some(conflict_spec) = conflict {
                    self.settings_error = Some(format!(
                        "该快捷键已被「{}」占用，请换一个组合键。",
                        conflict_spec.label
                    ));
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
                let is_default = SHORTCUT_SPECS
                    .iter()
                    .find(|s| s.id == spec_id)
                    .is_some_and(|s| s.default_key == recorded);
                if is_default {
                    self.config.keybindings.remove(spec_id);
                } else {
                    self.config
                        .keybindings
                        .insert(spec_id.to_string(), recorded);
                }
                self.recording_shortcut_id = None;
                self.settings_error = None;
                register_keybindings(cx, &self.config.keybindings);
                self.persist_config(cx);
                cx.notify();
            } else {
                self.settings_error =
                    Some("请使用包含 ⌘ / ⌃ / ⌥ 的组合键（或功能键 F1–F12）。".into());
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if event.keystroke.modifiers.modified() {
            return;
        }
        if event.keystroke.key == "enter" && self.confirm_dialog.is_some() {
            self.cancel_confirm_dialog(cx);
            cx.stop_propagation();
            return;
        }
        if event.keystroke.key != "escape" {
            return;
        }
        if self.settings_open {
            self.close_settings(cx);
            cx.stop_propagation();
            return;
        }
        if self.confirm_dialog.take().is_some() {
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if self.bar_drag.take().is_some() || self.stage_drag.take().is_some() {
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if self.active_dropdown.is_some()
            || self.wait_reason_prompt.is_some()
            || self.stage_adjust_prompt.is_some()
            || self.active_date_picker.is_some()
            || self.context_menu.is_some()
            || self.group_context_menu.is_some()
            || self.header_context_menu.is_some()
            || self.filter_menu_open.is_some()
            || self.date_cell_menu.is_some()
        {
            self.clear_all_popovers();
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if self.group_name_edit.is_some() {
            self.cancel_group_name_edit(cx);
            cx.stop_propagation();
            return;
        }
        if self.stage_wait_editor.is_some() {
            self.close_stage_wait_editor(cx);
            cx.stop_propagation();
            return;
        }
        if self.stage_editor.is_some() {
            self.close_stage_editor(cx);
            cx.stop_propagation();
            return;
        }
        if self.duplicate_prompt.take().is_some() {
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if self.active_cell_edit.is_some() {
            self.cancel_cell_edit(cx);
            cx.stop_propagation();
            return;
        }
        if self.project_form.is_some() {
            self.close_project_form(cx);
            cx.stop_propagation();
            return;
        }
        if self.selected_task_id.is_some() || !self.selected_task_ids.is_empty() {
            self.close_inspector(cx);
            cx.stop_propagation();
        }
    }
}

impl Render for WorkspaceView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        flux_macos::sync_sidebar_material(&*window, theme.is_dark);
        let viewport_width = f32::from(window.viewport_size().width);
        let max_sidebar = (viewport_width - MIN_TABLE_PANE_WIDTH - 240.0)
            .clamp(MIN_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH);
        if self.sidebar_visible && self.sidebar_width > max_sidebar {
            self.sidebar_width = max_sidebar;
        }
        let reserved_sidebar = if self.sidebar_visible {
            self.sidebar_width
        } else {
            0.0
        };
        let max_pane = (viewport_width - reserved_sidebar - 240.0)
            .clamp(MIN_TABLE_PANE_WIDTH, MAX_TABLE_PANE_WIDTH);
        if self.table_pane_width > max_pane {
            self.table_pane_width = max_pane;
        }
        if self.window_bounds_subscription.is_none() {
            self.window_bounds_subscription =
                Some(cx.observe_window_bounds(window, |this, window, cx| {
                    let bounds = window.window_bounds().get_bounds();
                    let width = f32::from(bounds.size.width);
                    let height = f32::from(bounds.size.height);
                    if (this.state.window.width - width).abs() > 1.0
                        || (this.state.window.height - height).abs() > 1.0
                    {
                        this.state.window = WindowGeometry { width, height };
                        this.persist_ui_state(cx);
                    }
                }));
        }
        div()
            .relative()
            .size_full()
            .flex()
            .overflow_hidden()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_root_key_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _event, _window, cx| {
                    this.dismiss_overlays(cx);
                }),
            )
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| {
                this.open_settings(window, cx);
            }))
            .on_action(cx.listener(|this, _: &NewProjectAction, window, cx| {
                this.sidebar_visible = true;
                this.persist_ui_state(cx);
                this.open_create_project_form(window, cx);
            }))
            .on_action(cx.listener(|this, _: &NewTaskAction, window, cx| {
                this.begin_new_task(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _window, cx| {
                this.toggle_sidebar(cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleCalendarOnly, _window, cx| {
                this.toggle_calendar_only(cx);
            }))
            .on_action(cx.listener(|this, _: &AutoFitColumns, _window, cx| {
                if !this.settings_open {
                    this.auto_fit_column_widths(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                let handle = this.search_input.read(cx).focus_handle(cx);
                window.focus(&handle, cx);
            }))
            .on_action(cx.listener(|this, _: &JumpToToday, _window, cx| {
                this.jump_timeline_to_today(cx);
            }))
            .on_action(cx.listener(|this, _: &TimelineDayAction, _window, cx| {
                this.set_timeline_scale(TimelineScale::Day, cx);
            }))
            .on_action(cx.listener(|this, _: &TimelineWeekAction, _window, cx| {
                this.set_timeline_scale(TimelineScale::Week, cx);
            }))
            .on_action(cx.listener(|this, _: &TimelineMonthAction, _window, cx| {
                this.set_timeline_scale(TimelineScale::Month, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleColPriority, _window, cx| {
                this.toggle_column_visibility(1, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleColAssignee, _window, cx| {
                this.toggle_column_visibility(2, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleColStage, _window, cx| {
                this.toggle_column_visibility(3, cx);
            }))
            .on_action(
                cx.listener(|this, _: &ToggleColExpectedLaunch, _window, cx| {
                    this.toggle_column_visibility(4, cx);
                }),
            )
            .on_action(cx.listener(|this, _: &ToggleColStartDate, _window, cx| {
                this.toggle_column_visibility(5, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleColEndDate, _window, cx| {
                this.toggle_column_visibility(6, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleColDependencies, _window, cx| {
                this.toggle_column_visibility(7, cx);
            }))
            .on_action(cx.listener(|_this, _: &MinimizeWindow, window, _cx| {
                window.minimize_window();
            }))
            .on_action(cx.listener(|_this, _: &ZoomWindow, window, _cx| {
                window.zoom_window();
            }))
            .when(self.settings_open, |el| {
                el.child(render_settings_page(
                    self,
                    window.is_fullscreen(),
                    theme,
                    cx,
                ))
            })
            .when(!self.settings_open, |el| {
                el.when(self.sidebar_visible, |el| {
                    el.child(render_sidebar(self, window.is_fullscreen(), cx))
                })
                .child(render_gantt(self, window, cx))
                .when_some(self.confirm_dialog.as_ref(), |el, dialog| {
                    el.child(render_confirm_dialog(dialog, theme, cx))
                })
            })
    }
}

fn filter_calendar_events(
    events: Vec<flux_core::CalendarEventRange>,
    config: &AppConfig,
) -> Vec<flux_core::CalendarEventRange> {
    let enabled: Vec<&str> = config
        .calendar_subscriptions
        .iter()
        .filter(|subscription| subscription.enabled)
        .map(|subscription| subscription.id.as_str())
        .collect();
    events
        .into_iter()
        .filter(|event| enabled.contains(&event.subscription_id.as_str()))
        .collect()
}

fn noon_timestamp(date: SimpleDate) -> i64 {
    unix_day_start(date).saturating_add(43_200)
}

fn update_payload_from(task: &GanttTask) -> UpdateTask {
    UpdateTask {
        title: task.title.clone(),
        priority: task.priority,
        assignees: task.assignees.clone(),
        dependencies: task.dependencies.clone(),
        expected_launch_date: task.expected_launch_date,
        start_date: task.start_date,
        test_submit_date: task.test_submit_date,
        end_date: task.end_date,
        status: task.status,
    }
}

fn compute_default_left_date(today: SimpleDate, earliest_start: Option<SimpleDate>) -> SimpleDate {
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

fn summarize_tasks(tasks: &[GanttTask]) -> ProjectTaskSummary {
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
        if ch.is_ascii() {
            width += 7.6;
        } else {
            width += 13.0;
        }
    }
    width
}

#[cfg(test)]
mod tests {
    use flux_core::SimpleDate;

    use super::compute_default_left_date;

    #[test]
    fn default_left_date_rules() -> Result<(), Box<dyn std::error::Error>> {
        let today = SimpleDate::parse_iso("2026-12-14").ok_or("valid today")?;

        // No tasks -> today - 1
        assert_eq!(
            compute_default_left_date(today, None).format_iso(),
            "2026-12-13"
        );
        // Earliest > today -> today - 1
        let future = SimpleDate::parse_iso("2026-12-20").ok_or("valid future")?;
        assert_eq!(
            compute_default_left_date(today, Some(future)).format_iso(),
            "2026-12-13"
        );
        // Earliest <= today and diff <= 4 -> earliest - 1
        let recent = SimpleDate::parse_iso("2026-12-12").ok_or("valid recent")?;
        assert_eq!(
            compute_default_left_date(today, Some(recent)).format_iso(),
            "2026-12-11"
        );
        // Earliest < today and diff > 4 -> today - 4
        let old = SimpleDate::parse_iso("2026-12-01").ok_or("valid old")?;
        assert_eq!(
            compute_default_left_date(today, Some(old)).format_iso(),
            "2026-12-10"
        );
        Ok(())
    }
}
