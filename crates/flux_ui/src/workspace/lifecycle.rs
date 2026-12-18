use super::DEFAULT_COL_VISIBLE;
use super::DEFAULT_COL_WIDTHS;
use super::DEFAULT_SIDEBAR_WIDTH;
use super::MAX_COL_WIDTH;
use super::MAX_REMARKS_COL_WIDTH;
use super::MAX_SIDEBAR_WIDTH;
use super::MAX_TABLE_PANE_WIDTH;
use super::MIN_COL_WIDTHS;
use super::MIN_SIDEBAR_WIDTH;
use super::MIN_TABLE_PANE_WIDTH;
use super::TimelineScale;
use super::WorkspaceView;
use super::calendar::filter_calendar_events;
use super::compute_default_left_date;
use super::sanitize_col_order;
use super::summarize_tasks;
use crate::settings::SettingsTab;
use crate::text_input::TextInput;
use crate::text_input::TextInputEvent;
use flux_config::AppConfig;
use flux_config::AppState;
use flux_core::AppPaths;
use flux_core::CivilDate;
use flux_core::Project;
use flux_core::ProjectId;
use flux_core::Task;
use flux_core::TaskGroupId;
use flux_core::TaskId;
use flux_core::WorkCalendar;
use flux_core::format_assignees;
use flux_storage::CalendarRepository;
use flux_storage::Database;
use flux_storage::ProjectRepository;
use flux_storage::TaskRepository;
use gpui::Context;
use gpui::Point;
use gpui::ScrollHandle;
use gpui::SharedString;
use gpui::Subscription;
use gpui::point;
use gpui::prelude::*;
use gpui::px;
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use tracing::error;

use crate::gantt::HoverCardView;
use crate::settings::SettingsView;
use crate::sidebar::SidebarView;
use flux_config::WindowGeometry;

impl WorkspaceView {
    /// Creates the workspace view and triggers asynchronous initial loading from SQLite.
    #[allow(clippy::too_many_lines)]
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
        let mut col_visible = state.col_visible.unwrap_or(DEFAULT_COL_VISIBLE);
        col_visible[0] = true;
        let col_order = sanitize_col_order(state.col_order);
        let remarks_last = col_order
            .iter()
            .rev()
            .copied()
            .find(|&idx| col_visible[idx])
            == Some(super::REMARKS_COL_INDEX);
        for (idx, (width, min)) in col_widths.iter_mut().zip(MIN_COL_WIDTHS.iter()).enumerate() {
            let max = if remarks_last && idx == super::REMARKS_COL_INDEX {
                MAX_REMARKS_COL_WIDTH
            } else {
                MAX_COL_WIDTH
            };
            *width = width.clamp(*min, max);
        }
        let default_pane_width: f32 = col_widths
            .iter()
            .zip(col_visible.iter())
            .filter_map(|(&w, &visible)| visible.then_some(w))
            .sum();
        let max_pane_width = if remarks_last {
            MAX_TABLE_PANE_WIDTH
        } else {
            default_pane_width.clamp(MIN_TABLE_PANE_WIDTH, MAX_TABLE_PANE_WIDTH)
        };
        let table_pane_width = state
            .table_pane_width
            .unwrap_or(default_pane_width)
            .clamp(MIN_TABLE_PANE_WIDTH, max_pane_width);
        let timeline_scale = state
            .timeline_scale
            .as_deref()
            .map_or(TimelineScale::Day, TimelineScale::parse);
        let calendar_only = state.calendar_only.unwrap_or(false);
        let calendar_name_input = cx.new(|cx| TextInput::new("日历名称", cx));
        let calendar_url_input = cx.new(|cx| TextInput::new("输入地址或路径", cx));
        let search_input = cx.new(|cx| TextInput::new("搜索任务…", cx));
        let mut search_subscriptions = Vec::new();
        search_subscriptions.push(cx.observe(&search_input, |this, input, cx| {
            let query = input.read(cx).value().to_string();
            if this.search_query != query {
                this.search_query = query;
                this.bump_filter_version();
                cx.notify();
            }
        }));
        search_subscriptions.push(cx.subscribe(&search_input, |this, input, event, cx| {
            if matches!(event, TextInputEvent::Cancel) {
                input.update(cx, |input, cx| input.set_value("", cx));
                if !this.search_query.is_empty() {
                    this.search_query.clear();
                    this.bump_filter_version();
                    cx.notify();
                }
            }
        }));
        let calendar_repo = CalendarRepository::new(db.clone());
        let saved_window_width = state.window.width.clamp(800.0, 4000.0);
        let workspace_entity = cx.entity();
        let sidebar_view = cx.new(|cx| SidebarView::new(&workspace_entity, cx));
        let settings_view = cx.new(|cx| SettingsView::new(&workspace_entity, cx));
        let hover_card_view = cx.new(|cx| HoverCardView::new(&workspace_entity, cx));
        let mut view = Self {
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
            sidebar_visible,
            sidebar_width,
            transparency_slider_bounds: Rc::new(Cell::new(None)),
            table_pane_width,
            table_h_scroll: ScrollHandle::new(),
            task_v_scroll: ScrollHandle::new(),
            timeline_h_scroll: ScrollHandle::new(),
            hovered_timeline_task: None,
            bar_hovered_task: None,
            hovered_stage: None,
            hovered_wait_stage: None,
            hovered_expected_stage: None,
            col_widths,
            col_visible,
            col_order,
            timeline_origin_x: Rc::new(Cell::new(0.0)),
            status_message: None,
            timeline_scale,
            calendar_only,
            search_input,
            search_query: String::new(),
            filter_version: 0,
            filter_priority: None,
            filter_stage: None,
            filter_assignee: None,
            filter_risky_only: false,
            filter_progress: None,
            calendar_repo,
            calendar: Arc::new(WorkCalendar::weekday_only()),
            calendar_overrides: Vec::new(),
            calendar_sync_states: HashMap::new(),
            calendar_name_input,
            calendar_url_input,
            calendar_editing_id: None,
            calendar_adding: false,
            calendar_form_error: None,
            calendar_syncing: false,
            calendar_resync_pending: false,
            config,
            settings_open: false,
            settings_tab: SettingsTab::Appearance,
            recording_shortcut_id: None,
            settings_error: None,
            hover_anchor: Point::default(),
            hover_pending_task: None,
            hover_task_timer: None,
            focus_handle: cx.focus_handle(),
            _search_subscriptions: search_subscriptions,
            appearance_subscription: None,
            window_bounds_subscription: None,
            persist_task: None,
            persist_config_task: None,
            calendar_render_cache: None,
            derived_gantt_cache: None,
            active_overlay: None,
            active_drag: None,
            confirm_dialog: None,
            confirm_focus: super::ConfirmButton::Confirm,
            project_form: None,
            active_cell_edit: None,
            group_name_edit: None,
            tasks_epoch: 0,
            tasks_version: 0,
            sidebar_version: 0,
            stage_popover_state: super::StagePopoverState::default(),
            pending_stage_tasks: std::collections::HashSet::new(),
            stage_write_queue: std::collections::VecDeque::new(),
            stage_write_in_flight: false,
            undo_stack: super::undo::UndoStack::new(),
            undo_notice: None,
            undo_notice_token: 0,
            undo_notice_timer: None,
            last_synced_dark: None,
            sidebar_view,
            settings_view,
            hover_card_view,
        };
        view.clamp_layout_widths(saved_window_width);
        view.bootstrap_data(cx);
        view
    }

    /// Clamps sidebar and table pane widths to fit the current window width.
    pub(crate) fn clamp_layout_widths(&mut self, viewport_width: f32) {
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
    }

    /// Handles window bounds updates without mutating state during render.
    pub fn handle_window_bounds(&mut self, width: f32, height: f32, cx: &mut Context<'_, Self>) {
        let prev_sidebar = self.sidebar_width;
        let prev_pane = self.table_pane_width;
        self.clamp_layout_widths(width);
        let widths_changed = (self.sidebar_width - prev_sidebar).abs() > 0.01
            || (self.table_pane_width - prev_pane).abs() > 0.01;
        let geometry_changed = (self.state.window.width - width).abs() > 1.0
            || (self.state.window.height - height).abs() > 1.0;
        if geometry_changed {
            self.state.window = WindowGeometry { width, height };
            self.persist_ui_state(cx);
        } else if widths_changed {
            self.persist_ui_state(cx);
        }
        if widths_changed {
            cx.notify();
        }
    }

    /// Stores the window bounds observer subscription owned by the workspace.
    pub fn set_window_bounds_subscription(&mut self, subscription: Subscription) {
        self.window_bounds_subscription = Some(subscription);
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
    pub(crate) fn visible_tasks(&self) -> Vec<&Task> {
        let query = self.search_query.trim().to_lowercase();
        let group_names: Option<HashMap<TaskGroupId, &str>> = if query.is_empty() {
            None
        } else {
            Some(
                self.task_groups
                    .iter()
                    .map(|group| (group.id, group.name.as_str()))
                    .collect(),
            )
        };
        self.tasks
            .iter()
            .filter(|task| self.task_matches_filters(task, &query, group_names.as_ref()))
            .collect()
    }

    /// Whether any search/filter control is narrowing the task list.
    pub(crate) fn filters_active(&self) -> bool {
        !self.search_query.trim().is_empty()
            || self.filter_priority.is_some()
            || self.filter_stage.is_some()
            || self.filter_assignee.is_some()
            || self.filter_risky_only
            || self.filter_progress.is_some()
    }

    pub(super) fn task_matches_filters(
        &self,
        task: &Task,
        query: &str,
        group_names: Option<&HashMap<TaskGroupId, &str>>,
    ) -> bool {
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
                .and_then(|gid| group_names.and_then(|names| names.get(&gid).copied()))
                .unwrap_or("");
            let haystack = format!(
                "{} {} {} {}",
                task.title.to_lowercase(),
                format_assignees(&task.assignees).to_lowercase(),
                stage_assignees.to_lowercase(),
                group_name.to_lowercase(),
            );
            if !haystack.contains(query) {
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
        if let Some(bucket) = self.filter_progress
            && !bucket.matches_task(task)
        {
            return false;
        }
        !self.filter_risky_only
            || crate::gantt::task_is_delayed(task, CivilDate::today(), &self.calendar)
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

    pub(super) fn bootstrap_data(&self, cx: &mut Context<'_, Self>) {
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
                        this.bump_sidebar_version();
                        this.selected_project_id = selected_id;
                        this.undo_stack.reset_for_project(selected_id);
                        this.tasks = tasks;
                        this.task_groups = groups;
                        this.bump_tasks_version();
                        this.calendar = Arc::new(calendar);
                        this.calendar_overrides = overrides;
                        this.calendar_sync_states = sync_states;
                        this.selected_task_ids.clear();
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

    pub(crate) fn selected_project(&self) -> Option<&Project> {
        let id = self.selected_project_id?;
        self.projects.iter().find(|p| p.id == id)
    }

    pub(super) fn reset_project_view_state(&mut self) {
        self.tasks.clear();
        self.bump_tasks_version();
        self.task_groups.clear();
        self.selected_task_id = None;
        self.selected_task_ids.clear();
        self.hovered_timeline_task = None;
        self.bar_hovered_task = None;
        self.hovered_stage = None;
        self.hovered_wait_stage = None;
        self.hovered_expected_stage = None;
        self.active_overlay = None;
        self.active_drag = None;
        self.stage_popover_state.reset();
        self.confirm_dialog = None;
        self.confirm_focus = super::ConfirmButton::Confirm;
        self.project_form = None;
        self.active_cell_edit = None;
        self.group_name_edit = None;
        self.status_message = None;
        self.hover_pending_task = None;
        self.hover_task_timer = None;
        self.undo_stack.reset_for_project(self.selected_project_id);
        self.undo_notice = None;
        self.undo_notice_token = self.undo_notice_token.wrapping_add(1);
        self.undo_notice_timer = None;
    }

    pub(crate) fn select_project(&mut self, project_id: ProjectId, cx: &mut Context<'_, Self>) {
        if self.selected_project_id == Some(project_id) {
            return;
        }
        self.selected_project_id = Some(project_id);
        self.reset_project_view_state();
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

    pub(super) fn bump_tasks_version(&mut self) {
        self.tasks_version = self.tasks_version.wrapping_add(1);
    }

    pub(super) fn bump_sidebar_version(&mut self) {
        self.sidebar_version = self.sidebar_version.wrapping_add(1);
    }

    pub(crate) fn bump_filter_version(&mut self) {
        self.filter_version = self.filter_version.wrapping_add(1);
    }

    /// Displays a one-off startup notice in the workspace status banner.
    pub fn set_startup_notice(&mut self, message: String) {
        self.status_message = Some(message);
    }

    pub(super) fn next_tasks_epoch(&mut self) -> u64 {
        self.tasks_epoch = self.tasks_epoch.wrapping_add(1);
        self.bump_tasks_version();
        self.tasks_epoch
    }

    pub(super) fn reload_tasks_for(&mut self, project_id: ProjectId, cx: &mut Context<'_, Self>) {
        let task_repo = self.task_repo.clone();
        let epoch = self.next_tasks_epoch();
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
                if this.selected_project_id != Some(project_id) || this.tasks_epoch != epoch {
                    return;
                }
                match result {
                    Ok((tasks, groups)) => {
                        this.tasks = tasks;
                        this.task_groups = groups;
                        this.bump_tasks_version();
                        this.selected_task_ids.clear();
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

    pub(super) fn persist_selected_project(
        &mut self,
        project_id: ProjectId,
        cx: &mut Context<'_, Self>,
    ) {
        self.state.last_project_id = Some(project_id.as_i64());
        self.persist_ui_state(cx);
    }

    pub(crate) fn toggle_sidebar(&mut self, cx: &mut Context<'_, Self>) {
        self.sidebar_visible = !self.sidebar_visible;
        self.persist_ui_state(cx);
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
        cx.notify();
    }

    pub(crate) fn total_table_columns_width(&self) -> f32 {
        self.col_widths
            .iter()
            .zip(self.col_visible.iter())
            .filter_map(|(&w, &visible)| visible.then_some(w))
            .sum()
    }

    /// Returns the column index rendered at the far right of the table.
    pub(crate) fn last_visible_column(&self) -> Option<usize> {
        self.col_order
            .iter()
            .rev()
            .copied()
            .find(|&idx| self.col_visible[idx])
    }

    /// Whether the trailing visible column is `备注`, which may stretch freely.
    pub(crate) fn last_visible_is_remarks(&self) -> bool {
        self.last_visible_column() == Some(super::REMARKS_COL_INDEX)
    }

    /// Maximum width allowed for a column while dragging its divider. The
    /// trailing `备注` column can stretch far beyond regular column limits,
    /// while every other column keeps the fixed maximum.
    /// Maximum width allowed for a column while dragging its divider. The
    /// trailing `备注` column can stretch far beyond regular column limits,
    /// while every other column keeps the fixed maximum.
    pub(crate) fn max_col_width(&self, col_index: usize) -> f32 {
        super::max_width_for_column(col_index, self.last_visible_column())
    }

    /// Ensures the derived Gantt cache matches the current workspace inputs.
    pub(crate) fn ensure_gantt_cache(&mut self, today: CivilDate) {
        let release_date = self
            .selected_project()
            .and_then(|project| project.next_release_date);
        let is_current = self.derived_gantt_cache.as_ref().is_some_and(|cache| {
            cache.tasks_version == self.tasks_version
                && cache.filter_version == self.filter_version
                && cache.timeline_scale == self.timeline_scale
                && cache.selected_project_id == self.selected_project_id
                && cache.release_date == release_date
                && cache.today == today
                && Arc::ptr_eq(&cache.calendar, &self.calendar)
        });
        if is_current {
            return;
        }
        let (timeline_start, total_days) = self.compute_timeline_window_at(today);
        let visible_task_indices: Vec<usize> = {
            let query = self.search_query.trim().to_lowercase();
            let group_names: Option<HashMap<TaskGroupId, &str>> = if query.is_empty() {
                None
            } else {
                Some(
                    self.task_groups
                        .iter()
                        .map(|group| (group.id, group.name.as_str()))
                        .collect(),
                )
            };
            self.tasks
                .iter()
                .enumerate()
                .filter(|(_, task)| self.task_matches_filters(task, &query, group_names.as_ref()))
                .map(|(index, _)| index)
                .collect()
        };
        let mut task_override_indices: HashMap<TaskId, Vec<usize>> = HashMap::new();
        for (index, item) in self.calendar_overrides.iter().enumerate() {
            if let Some(task_id) = item.task_id {
                task_override_indices
                    .entry(task_id)
                    .or_default()
                    .push(index);
            }
        }
        let status_bar_stats =
            crate::gantt::StatusBarStats::compute(&self.tasks, today, &self.calendar);
        let mut bar_labels: HashMap<TaskId, SharedString> = HashMap::new();
        for &index in &visible_task_indices {
            if let Some(task) = self.tasks.get(index) {
                bar_labels.insert(task.id, crate::gantt::format_bar_label(task));
            }
        }
        self.derived_gantt_cache = Some(super::DerivedGanttCache {
            tasks_version: self.tasks_version,
            filter_version: self.filter_version,
            timeline_scale: self.timeline_scale,
            selected_project_id: self.selected_project_id,
            release_date,
            today,
            calendar: Arc::clone(&self.calendar),
            timeline_start,
            total_days,
            visible_task_indices,
            task_override_indices,
            status_bar_stats,
            bar_labels,
        });
    }

    /// Computes an adaptive timeline range and default viewport anchor:
    /// - If `earliest > today` (or no tasks): default left edge is `today - 1`.
    /// - If `earliest <= today` and `today - earliest <= 4`: default left edge is `earliest - 1`.
    /// - If `earliest < today` and `today - earliest > 4`: default left edge is `today - 4`
    ///   (while still allowing scrolling left to `earliest - 1`).
    pub(crate) fn compute_timeline_window(&self) -> (CivilDate, usize) {
        self.compute_timeline_window_at(CivilDate::today())
    }

    pub(crate) fn compute_timeline_window_at(&self, today: CivilDate) -> (CivilDate, usize) {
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
                if let Some(month_start) = CivilDate::new(min_date.year(), min_date.month(), 1) {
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
    pub(super) fn apply_tasks_and_adapt_timeline(&mut self, new_tasks: Vec<Task>) {
        let viewed_date = self.capture_timeline_anchor();
        self.tasks = new_tasks;
        self.finish_tasks_change_and_adapt_timeline(viewed_date);
    }

    /// Replaces a single task in place, refreshes summaries, and adapts the timeline.
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    pub(super) fn apply_task_update_and_adapt_timeline(&mut self, updated: Task) {
        let viewed_date = self.capture_timeline_anchor();
        if let Some(existing) = self.tasks.iter_mut().find(|task| task.id == updated.id) {
            *existing = updated;
        } else {
            self.tasks.push(updated);
        }
        self.finish_tasks_change_and_adapt_timeline(viewed_date);
    }

    #[allow(clippy::cast_possible_truncation)]
    fn capture_timeline_anchor(&self) -> CivilDate {
        let (old_start, _) = self.compute_timeline_window();
        let old_scroll_x = (-f32::from(self.timeline_h_scroll.offset().x)).max(0.0);
        let viewed_days = (old_scroll_x / self.day_width()).round() as i64;
        old_start.add_days(viewed_days)
    }

    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    fn finish_tasks_change_and_adapt_timeline(&mut self, viewed_date: CivilDate) {
        self.bump_tasks_version();
        self.hovered_stage = None;
        self.hovered_wait_stage = None;
        self.hovered_expected_stage = None;
        if let Some(project_id) = self.selected_project_id {
            self.project_summaries
                .insert(project_id, summarize_tasks(&self.tasks));
            self.bump_sidebar_version();
        }
        let (new_start, new_total_days) = self.compute_timeline_window();
        let new_offset_days = new_start.days_between(viewed_date).max(0);
        let new_total_w = (new_total_days as f32) * self.day_width();
        let max_scroll = (new_total_w - 240.0).max(0.0);
        let next_scroll = ((new_offset_days as f32) * self.day_width()).clamp(0.0, max_scroll);
        self.set_timeline_horizontal_scroll(next_scroll);
    }
}
