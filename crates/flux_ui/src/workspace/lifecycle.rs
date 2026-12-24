use super::DEFAULT_COL_VISIBLE;
use super::DEFAULT_COL_WIDTHS;
use super::DEFAULT_SIDEBAR_WIDTH;
use super::MAX_COL_WIDTH;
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

use super::InspectorTab;
use crate::gantt::HoverCardView;
use crate::gantt::{
    INSPECTOR_DRAWER_WIDTH, INSPECTOR_RAIL_WIDTH, MIN_TIMELINE_WIDTH, clamp_inspector_width,
};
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
        let saved_window_width = state.window.width.clamp(800.0, 4000.0);
        let sidebar_visible = state.sidebar_visible.unwrap_or(true);
        let sidebar_width = state
            .sidebar_width
            .unwrap_or(DEFAULT_SIDEBAR_WIDTH)
            .clamp(MIN_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH);
        let inspector_width = clamp_inspector_width(
            state.inspector_width.unwrap_or(INSPECTOR_DRAWER_WIDTH),
            saved_window_width,
            if sidebar_visible { sidebar_width } else { 0.0 },
        );
        let mut col_widths = state.col_widths.unwrap_or(DEFAULT_COL_WIDTHS);
        let mut col_visible = state.col_visible.unwrap_or(DEFAULT_COL_VISIBLE);
        col_visible[0] = true;
        col_visible[super::REMARKS_COL_INDEX] = false;
        let col_order = sanitize_col_order(state.col_order);
        for (idx, (width, min)) in col_widths.iter_mut().zip(MIN_COL_WIDTHS.iter()).enumerate() {
            let max_w = if idx == 0 {
                super::MAX_TITLE_COL_WIDTH
            } else {
                MAX_COL_WIDTH
            };
            *width = width.clamp(*min, max_w);
        }
        let default_pane_width: f32 = col_widths
            .iter()
            .zip(col_visible.iter())
            .filter_map(|(&w, &visible)| visible.then_some(w))
            .sum();
        let max_pane_width = default_pane_width.clamp(MIN_TABLE_PANE_WIDTH, MAX_TABLE_PANE_WIDTH);
        let table_pane_width = state
            .table_pane_width
            .unwrap_or(default_pane_width)
            .clamp(MIN_TABLE_PANE_WIDTH, max_pane_width);
        let timeline_scale = state
            .timeline_scale
            .as_deref()
            .map_or(TimelineScale::Day, TimelineScale::parse);
        let calendar_only = state.calendar_only.unwrap_or(false);
        let workspace_focus = cx.focus_handle();
        let calendar_name_input =
            cx.new(|cx| TextInput::new("日历名称", cx).with_return_focus(workspace_focus.clone()));
        let calendar_url_input = cx.new(|cx| {
            TextInput::new("https://.../holidays.ics 或本地 .ics 文件", cx)
                .with_return_focus(workspace_focus.clone())
        });
        let search_input =
            cx.new(|cx| TextInput::new("搜索任务…", cx).with_return_focus(workspace_focus.clone()));
        let mut search_subscriptions = Vec::new();
        search_subscriptions.push(cx.subscribe(&calendar_name_input, |this, _, event, cx| {
            match event {
                TextInputEvent::Submit => this.submit_calendar_form(cx),
                TextInputEvent::Cancel => this.cancel_calendar_edit(cx),
                _ => {}
            }
        }));
        search_subscriptions.push(cx.subscribe(
            &calendar_url_input,
            |this, _, event, cx| match event {
                TextInputEvent::Submit => this.submit_calendar_form(cx),
                TextInputEvent::Cancel => this.cancel_calendar_edit(cx),
                _ => {}
            },
        ));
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
        let workspace_entity = cx.entity();
        let sidebar_view = cx.new(|cx| SidebarView::new(&workspace_entity, cx));
        let settings_view = cx.new(|cx| SettingsView::new(&workspace_entity, cx));
        let hover_card_view = cx.new(|cx| HoverCardView::new(&workspace_entity, cx));
        let inspector_project_name_input = cx.new(|cx| {
            TextInput::new_title("项目名称", cx)
                .with_blur_on_submit()
                .with_return_focus(workspace_focus.clone())
        });
        let inspector_project_version_input = cx.new(|cx| {
            TextInput::new_borderless("如 1.0.0", cx)
                .with_blur_on_submit()
                .with_return_focus(workspace_focus.clone())
        });
        let inspector_project_task_space_input = cx.new(|cx| {
            TextInput::new_borderless("https://.../browse", cx)
                .with_blur_on_submit()
                .with_return_focus(workspace_focus.clone())
        });
        let inspector_task_title_input = cx.new(|cx| {
            TextInput::new_title("任务名称", cx)
                .with_blur_on_submit()
                .with_return_focus(workspace_focus.clone())
        });
        let inspector_new_member_input = cx.new(|cx| {
            TextInput::new("输入成员姓名，回车添加", cx).with_return_focus(workspace_focus.clone())
        });
        let inspector_member_search_input = cx.new(|cx| {
            TextInput::new_embedded("搜索...", cx).with_return_focus(workspace_focus.clone())
        });
        let inspector_release_search_input = cx.new(|cx| {
            TextInput::new_embedded("搜索版本号或说明…", cx)
                .with_return_focus(workspace_focus.clone())
        });
        let inspector_new_release_version_input = cx.new(|cx| {
            TextInput::new("如 v2.5 或 v2.4.1", cx).with_return_focus(workspace_focus.clone())
        });
        let inspector_new_release_notes_input = cx.new(|cx| {
            TextInput::new("里程碑说明（可选）", cx).with_return_focus(workspace_focus.clone())
        });
        let inspector_group_name_input = cx.new(|cx| {
            TextInput::new_title("分组名称", cx)
                .with_blur_on_submit()
                .with_return_focus(workspace_focus.clone())
        });
        let inspector_link_title_input = cx.new(|cx| {
            TextInput::new_embedded("输入单号或粘贴链接，回车添加", cx)
                .with_return_focus(workspace_focus.clone())
        });
        let inspector_link_url_input = cx.new(|cx| {
            TextInput::new_embedded("https://…", cx).with_return_focus(workspace_focus.clone())
        });
        let inspector_batch_assignee_input =
            cx.new(|cx| TextInput::new("成员姓名", cx).with_return_focus(workspace_focus.clone()));
        let inspector_batch_shift_input =
            cx.new(|cx| TextInput::new("天数", cx).with_return_focus(workspace_focus.clone()));
        let inspector_tab = state.inspector_tab.as_deref().and_then(InspectorTab::parse);
        let inspector_tab_order =
            InspectorTab::sanitize_order(state.inspector_tab_order.as_deref());
        let show_inspector_rail_labels = state.show_inspector_rail_labels.unwrap_or(false);
        let inspector_desc_resized = state.inspector_desc_height.is_some();
        let inspector_desc_height = state.inspector_desc_height.unwrap_or(136.0).clamp(
            crate::inspector::NOTES_HARD_MIN_H,
            crate::inspector::NOTES_HARD_MAX_H,
        );
        let mut inspector_subscriptions = Vec::new();
        inspector_subscriptions.push(cx.observe(
            &inspector_project_name_input,
            |this, input, cx| {
                if this.inspector_project_name_error.is_some() {
                    this.inspector_project_name_error = None;
                    input.update(cx, |ti, cx| ti.set_error_highlight(false, cx));
                    cx.notify();
                }
            },
        ));
        inspector_subscriptions.push(cx.subscribe(
            &inspector_project_name_input,
            |this, _, event, cx| {
                if matches!(event, TextInputEvent::Submit | TextInputEvent::Blur) {
                    this.submit_project_info(cx);
                }
            },
        ));
        inspector_subscriptions.push(cx.subscribe(
            &inspector_project_version_input,
            |this, _, event, cx| {
                if matches!(event, TextInputEvent::Submit | TextInputEvent::Blur) {
                    this.submit_project_info(cx);
                }
            },
        ));
        inspector_subscriptions.push(cx.observe(
            &inspector_project_task_space_input,
            |this, input, cx| {
                if this.inspector_task_space_error.is_some() {
                    this.inspector_task_space_error = None;
                    input.update(cx, |ti, cx| ti.set_error_highlight(false, cx));
                }
                cx.notify();
            },
        ));
        inspector_subscriptions.push(cx.subscribe(
            &inspector_project_task_space_input,
            |this, _, event, cx| {
                if matches!(event, TextInputEvent::Submit | TextInputEvent::Blur) {
                    this.submit_project_info(cx);
                }
            },
        ));
        inspector_subscriptions.push(cx.subscribe(
            &inspector_task_title_input,
            |this, _, event, cx| {
                if matches!(event, TextInputEvent::Submit | TextInputEvent::Blur) {
                    this.submit_task_title_from_inspector(cx);
                }
            },
        ));
        inspector_subscriptions.push(cx.observe(
            &inspector_member_search_input,
            |_this, _input, cx| {
                cx.notify();
            },
        ));
        inspector_subscriptions.push(cx.subscribe(
            &inspector_member_search_input,
            |_this, input, event, cx| match event {
                TextInputEvent::Cancel => {
                    input.update(cx, |ti, cx| ti.set_value("", cx));
                    cx.notify();
                }
                TextInputEvent::Blur => cx.notify(),
                _ => {}
            },
        ));
        inspector_subscriptions.push(cx.subscribe(
            &inspector_new_member_input,
            |this, _, event, cx| match event {
                TextInputEvent::Submit => this.submit_new_member(cx),
                TextInputEvent::Cancel => {
                    this.inspector_adding_member = false;
                    this.inspector_error = None;
                    cx.notify();
                }
                _ => {}
            },
        ));
        inspector_subscriptions.push(cx.observe(
            &inspector_release_search_input,
            |_this, _, cx| {
                cx.notify();
            },
        ));
        inspector_subscriptions.push(cx.subscribe(
            &inspector_release_search_input,
            |_this, entity, event, cx| match event {
                TextInputEvent::Submit | TextInputEvent::Cancel => {
                    let has_text = !entity.read(cx).value().trim().is_empty();
                    if has_text {
                        entity.update(cx, |input, cx| input.set_value("", cx));
                        cx.notify();
                    }
                }
                _ => {}
            },
        ));
        inspector_subscriptions.push(cx.subscribe(
            &inspector_new_release_version_input,
            |this, _, event, cx| match event {
                TextInputEvent::Submit => this.submit_new_release(cx),
                TextInputEvent::Cancel => this.cancel_new_release_draft(cx),
                _ => {}
            },
        ));
        inspector_subscriptions.push(cx.subscribe(
            &inspector_new_release_notes_input,
            |this, _, event, cx| match event {
                TextInputEvent::Submit => this.submit_new_release(cx),
                TextInputEvent::Cancel => this.cancel_new_release_draft(cx),
                _ => {}
            },
        ));
        inspector_subscriptions.push(cx.subscribe(
            &inspector_group_name_input,
            |this, _, event, cx| {
                if matches!(event, TextInputEvent::Submit | TextInputEvent::Blur) {
                    this.submit_group_rename_from_inspector(cx);
                }
            },
        ));
        inspector_subscriptions.push(cx.observe(&inspector_link_title_input, |this, _, cx| {
            this.sync_link_url_from_title(cx);
        }));
        inspector_subscriptions.push(cx.observe(&inspector_link_url_input, |this, _, cx| {
            this.note_link_url_edited(cx);
        }));
        inspector_subscriptions.push(cx.subscribe(
            &inspector_link_title_input,
            |this, _, event, cx| match event {
                TextInputEvent::Submit => this.submit_link_from_inspector(cx),
                TextInputEvent::Cancel => this.cancel_task_link_edit(cx),
                _ => {}
            },
        ));
        inspector_subscriptions.push(cx.subscribe(
            &inspector_link_url_input,
            |this, _, event, cx| match event {
                TextInputEvent::Submit => this.submit_link_from_inspector(cx),
                TextInputEvent::Cancel => this.cancel_task_link_edit(cx),
                _ => {}
            },
        ));
        inspector_subscriptions.push(cx.subscribe(
            &inspector_batch_assignee_input,
            |this, _, event, cx| {
                if matches!(event, TextInputEvent::Submit) {
                    this.submit_batch_assignee_add(cx);
                }
            },
        ));
        inspector_subscriptions.push(cx.subscribe(
            &inspector_batch_shift_input,
            |this, _, event, cx| {
                if matches!(event, TextInputEvent::Submit) {
                    this.submit_batch_shift(cx);
                }
            },
        ));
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
            selected_group_id: None,
            inspector_tab,
            inspector_tab_order,
            inspector_width,
            inspector_desc_height,
            inspector_desc_resized,
            inspector_notes_bounds: (
                crate::inspector::NOTES_HARD_MIN_H,
                crate::inspector::NOTES_HARD_MAX_H,
            ),
            project_members: Vec::new(),
            project_releases: Vec::new(),
            releases_by_project: HashMap::new(),
            project_meta_version: 0,
            pending_timeline_scroll_clamp: false,
            sidebar_visible,
            sidebar_width,
            transparency_slider_bounds: Rc::new(Cell::new(None)),
            table_pane_width,
            table_h_scroll: ScrollHandle::new(),
            last_table_h_scroll_x: Cell::new(0.0),
            task_v_scroll: ScrollHandle::new(),
            timeline_h_scroll: ScrollHandle::new(),
            inspector_releases_scroll: ScrollHandle::new(),
            hovered_timeline_task: None,
            bar_hovered_task: None,
            hovered_stage: None,
            hovered_wait_stage: None,
            hovered_expected_stage: None,
            hovered_release_ids: Vec::new(),
            hovered_release_date: None,
            col_widths,
            col_visible,
            col_order,
            timeline_origin_x: Rc::new(Cell::new(0.0)),
            status_message: None,
            timeline_scale,
            backlog_expanded: false,
            calendar_only,
            search_input,
            search_query: String::new(),
            filter_version: 0,
            filter_priority: None,
            filter_stage: None,
            filter_assignee: None,
            filter_release: None,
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
            calendar_resync_pending: None,
            calendar_sync_epoch: 0,
            config,
            settings_open: false,
            settings_tab: SettingsTab::Appearance,
            recording_shortcut_id: None,
            settings_error: None,
            hover_anchor: Point::default(),
            hover_pending_task: None,
            hover_task_timer: None,
            focus_handle: workspace_focus,
            _search_subscriptions: search_subscriptions,
            appearance_subscription: None,
            window_bounds_subscription: None,
            persist_task: None,
            persist_config_task: None,
            state_dirty: false,
            config_dirty: false,
            state_save_gen: 0,
            config_save_gen: 0,
            state_persist_lock: Arc::new(std::sync::Mutex::new(())),
            config_persist_lock: Arc::new(std::sync::Mutex::new(())),
            state_latest_gen: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            config_latest_gen: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            calendar_sync_version: 0,
            calendar_render_cache: None,
            derived_gantt_cache: None,
            active_overlay: None,
            active_drag: None,
            last_rendered_blank_rows: std::cell::Cell::new(0),
            confirm_dialog: None,
            confirm_focus: super::ConfirmButton::Confirm,
            project_form: None,
            active_cell_edit: None,
            group_name_edit: None,
            tasks_epoch: 0,
            project_switch_epoch: 0,
            projects_epoch: 0,
            calendar_epoch: 0,
            members_epoch: 0,
            releases_epoch: 0,
            member_draft_token: 0,
            tasks_version: 0,
            sidebar_version: 0,
            stage_popover_state: super::StagePopoverState::default(),
            pending_stage_tasks: std::collections::HashSet::new(),
            deleting_task_ids: std::collections::HashSet::new(),
            task_write_queue: std::collections::VecDeque::new(),
            task_write_in_flight: false,
            task_write_in_flight_project: None,
            write_in_flight_signal: Arc::new((
                std::sync::Mutex::new(false),
                std::sync::Condvar::new(),
            )),
            undo_stack: super::undo::UndoStack::new(),
            markdown_cache: crate::markdown::MarkdownCache::default(),
            markdown_edit: None,
            assignee_picker: None,
            release_picker: None,
            timeline_release_editor: None,
            publish_release_dialog: None,
            retained_history_tasks: std::collections::HashSet::new(),
            retained_history_revision: 0,
            cached_history_view_range: None,
            history_zoom_lock: None,
            history_partition_cache: std::cell::RefCell::new(None),
            history_fade_in: std::collections::HashMap::new(),
            history_fade_task: None,
            last_history_scroll_x: std::cell::Cell::new(0.0),
            last_body_scroll_y: std::cell::Cell::new(0.0),
            history_prune_task: None,
            history_anchor_row: std::cell::Cell::new(None),
            history_mode_active: std::cell::Cell::new(false),
            pending_default_scroll: std::cell::Cell::new(false),
            inspector_project_name_input,
            inspector_project_version_input,
            inspector_project_task_space_input,
            inspector_task_title_input,
            inspector_new_member_input,
            inspector_member_search_input,
            inspector_new_release_version_input,
            inspector_new_release_notes_input,
            inspector_new_release_date: None,
            inspector_release_rename: None,
            inspector_release_notes_edit: None,
            inspector_released_expanded: false,
            inspector_release_search_input,
            inspector_released_toggled_months: std::collections::HashSet::new(),
            inspector_release_link_edit: None,
            inspector_highlighted_release_id: None,
            inspector_group_name_input,
            inspector_link_title_input,
            inspector_link_url_input,
            inspector_link_url_manual: false,
            inspector_link_edit_index: None,
            inspector_link_error: None,
            inspector_member_rename: None,
            inspector_batch_assignee_input,
            inspector_batch_shift_input,
            inspector_error: None,
            inspector_project_name_error: None,
            inspector_task_space_error: None,
            inspector_shift_workdays: false,
            last_synced_task_id: None,
            last_synced_group_id: None,
            last_synced_project_id: None,
            project_update_in_flight: false,
            pending_project_updates: std::collections::VecDeque::new(),
            inspector_adding_release: false,
            inspector_adding_member: false,
            inspector_save_feedback_seq: 0,
            inspector_save_feedback_visible: false,
            inspector_adding_link: false,
            inspector_link_custom_mode: false,
            inspector_departed_expanded: false,
            inspector_color_picker_open: false,
            inspector_group_picker_open: false,
            popover_gen: 0,
            show_inspector_rail_labels,
            hovered_rail_tab: None,
            _inspector_subscriptions: inspector_subscriptions,
            last_synced_theme_mode: None,
            sidebar_view,
            settings_view,
            hover_card_view,
        };
        view.clamp_layout_widths(saved_window_width);
        view.bootstrap_data(cx);
        view
    }

    /// Current width of the right-hand inspector tool rail (expands slightly when
    /// persistent labels below icons are enabled).
    pub(crate) fn inspector_rail_width(&self) -> f32 {
        if self.show_inspector_rail_labels {
            crate::gantt::INSPECTOR_RAIL_WIDTH_LABELED
        } else {
            INSPECTOR_RAIL_WIDTH
        }
    }

    /// Toggles persistent labels below icons on the right-hand inspector tool rail.
    pub(crate) fn toggle_inspector_rail_labels(&mut self, cx: &mut Context<'_, Self>) {
        self.show_inspector_rail_labels = !self.show_inspector_rail_labels;
        self.hovered_rail_tab = None;
        self.state.show_inspector_rail_labels = Some(self.show_inspector_rail_labels);
        self.persist_ui_state(cx);
        crate::actions::register_app_menus(
            cx,
            Some(self.col_visible),
            self.show_inspector_rail_labels,
        );
        cx.notify();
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
        let max_pane =
            (viewport_width - reserved_sidebar - self.inspector_rail_width() - MIN_TIMELINE_WIDTH)
                .clamp(MIN_TABLE_PANE_WIDTH, MAX_TABLE_PANE_WIDTH);
        if self.table_pane_width > max_pane {
            self.table_pane_width = max_pane;
        }
        self.inspector_width =
            clamp_inspector_width(self.inspector_width, viewport_width, reserved_sidebar);
    }

    /// Handles window bounds updates without mutating state during render.
    pub fn handle_window_bounds(
        &mut self,
        width: f32,
        height: f32,
        is_windowed: bool,
        cx: &mut Context<'_, Self>,
    ) {
        let prev_sidebar = self.sidebar_width;
        let prev_pane = self.table_pane_width;
        let prev_inspector = self.inspector_width;
        self.clamp_layout_widths(width);
        let widths_changed = (self.sidebar_width - prev_sidebar).abs() > 0.01
            || (self.table_pane_width - prev_pane).abs() > 0.01
            || (self.inspector_width - prev_inspector).abs() > 0.01;
        let geometry_changed = is_windowed
            && ((self.state.window.width - width).abs() > 1.0
                || (self.state.window.height - height).abs() > 1.0);
        if geometry_changed {
            self.state.window = WindowGeometry { width, height };
            self.persist_ui_state(cx);
        } else if widths_changed {
            self.persist_ui_state(cx);
        }
        let mut dismissed_release_popover = false;
        if geometry_changed || widths_changed {
            if self.timeline_release_menu().is_some() {
                self.active_overlay = None;
                dismissed_release_popover = true;
            }
            if self.timeline_release_editor.is_some() {
                self.close_timeline_release_editor(cx);
                dismissed_release_popover = true;
            }
        }
        if widths_changed || dismissed_release_popover {
            cx.notify();
        }
    }

    /// Immediately flushes any pending debounced `state.json` / `config.toml` writes.
    pub fn flush_pending_persistence(&mut self) {
        self.persist_task = None;
        self.persist_config_task = None;
        if self.state_dirty {
            self.state_dirty = false;
            self.state_save_gen = self.state_save_gen.wrapping_add(1);
            self.state_latest_gen
                .store(self.state_save_gen, std::sync::atomic::Ordering::SeqCst);
            let _guard = self
                .state_persist_lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Err(err) = self.state.save(&self.paths.state_file()) {
                error!(error = %err, "failed to flush state.json on shutdown");
            }
        }
        if self.config_dirty {
            self.config_dirty = false;
            self.config_save_gen = self.config_save_gen.wrapping_add(1);
            self.config_latest_gen
                .store(self.config_save_gen, std::sync::atomic::Ordering::SeqCst);
            let _guard = self
                .config_persist_lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Err(err) = self.config.save(&self.paths.config_file()) {
                error!(error = %err, "failed to flush config.toml on shutdown");
            }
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

    /// Toggles whether the inline Planning Backlog (规划事项) section in the task list is expanded.
    pub(crate) fn toggle_backlog_expanded(&mut self, cx: &mut Context<'_, Self>) {
        self.backlog_expanded = !self.backlog_expanded;
        cx.notify();
    }

    /// Returns scheduled/historical tasks (excluding Backlog) matching active filters.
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
            .filter(|task| {
                !task.is_in_backlog()
                    && self.task_matches_filters(task, &query, group_names.as_ref())
            })
            .collect()
    }

    /// Returns Backlog tasks (unbound to a milestone) matching active filters.
    pub(crate) fn backlog_tasks(&self) -> Vec<&Task> {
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
            .filter(|task| {
                task.is_in_backlog()
                    && self.task_matches_filters(task, &query, group_names.as_ref())
            })
            .collect()
    }

    /// Whether any search/filter control is narrowing the task list.
    pub(crate) fn filters_active(&self) -> bool {
        !self.search_query.trim().is_empty()
            || self.filter_priority.is_some()
            || self.filter_stage.is_some()
            || self.filter_assignee.is_some()
            || self.filter_release.is_some()
            || self.filter_risky_only
            || self.filter_progress.is_some()
    }

    pub(crate) fn active_filter_menu_count(&self) -> usize {
        usize::from(self.filter_priority.is_some())
            + usize::from(self.filter_stage.is_some())
            + usize::from(self.filter_assignee.is_some())
            + usize::from(self.filter_release.is_some())
            + usize::from(self.filter_risky_only)
            + usize::from(self.filter_progress.is_some())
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
            let release_version = task
                .release_id
                .and_then(|rid| self.project_releases.iter().find(|r| r.id == rid))
                .map_or("", |r| r.version.as_str());
            let haystack = format!(
                "{} {} {} {} {}",
                task.title.to_lowercase(),
                format_assignees(&task.assignees).to_lowercase(),
                stage_assignees.to_lowercase(),
                group_name.to_lowercase(),
                release_version.to_lowercase(),
            );
            if !haystack.contains(query) {
                return false;
            }
        }
        if let Some(release_filter) = self.filter_release {
            let matches = match release_filter {
                super::ReleaseFilter::Unassigned => task.release_id.is_none(),
                super::ReleaseFilter::Release(rid) => task.release_id == Some(rid),
            };
            if !matches {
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
                .any(|item| flux_core::member_name_eq(item, assignee));
            let matches_stage = task.stages.iter().any(|stage| {
                !stage.skipped
                    && stage
                        .assignees
                        .iter()
                        .any(|item| flux_core::member_name_eq(item, assignee))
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
            || crate::gantt::task_is_delayed(
                task,
                &self.project_releases,
                CivilDate::today(),
                &self.calendar,
            )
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
        self.state.inspector_tab = self.inspector_tab.map(|tab| tab.as_str().to_string());
        self.state.inspector_tab_order = Some(
            self.inspector_tab_order
                .iter()
                .map(|tab| tab.as_str().to_string())
                .collect(),
        );
        self.state.inspector_width = Some(self.inspector_width);
        self.state.inspector_desc_height = Some(self.inspector_desc_height);
        self.state_dirty = true;
        self.state_save_gen = self.state_save_gen.wrapping_add(1);
        let save_gen = self.state_save_gen;
        self.state_latest_gen
            .store(save_gen, std::sync::atomic::Ordering::SeqCst);
        let state_snapshot = self.state.clone();
        let state_path = self.paths.state_file();
        let persist_lock = Arc::clone(&self.state_persist_lock);
        let latest_gen = Arc::clone(&self.state_latest_gen);
        let executor = cx.background_executor().clone();
        self.persist_task = Some(cx.spawn(async move |this, cx| {
            executor.timer(Duration::from_millis(250)).await;
            let result = executor
                .spawn(async move {
                    let _guard = persist_lock
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if latest_gen.load(std::sync::atomic::Ordering::SeqCst) != save_gen {
                        return Ok(());
                    }
                    state_snapshot.save(&state_path)
                })
                .await;
            if let Err(err) = result {
                error!(error = %err, "failed to persist state.json");
            } else {
                let _ = this.update(cx, |this, _| {
                    if this.state_save_gen == save_gen {
                        this.state_dirty = false;
                    }
                });
            }
        }));
    }

    pub(super) fn bootstrap_data(&mut self, cx: &mut Context<'_, Self>) {
        self.bootstrap_core_data(cx);
        self.bootstrap_calendar_data(cx);
    }

    fn bootstrap_core_data(&mut self, cx: &mut Context<'_, Self>) {
        let epoch = self.next_tasks_epoch();
        let project_repo = self.project_repo.clone();
        let task_repo = self.task_repo.clone();
        let preferred_id = self.state.last_project_id.map(ProjectId);

        // Stream 1: Core first-paint data (projects, releases, active project's tasks & members).
        cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move {
                    let projects = project_repo.list()?;
                    let summaries = project_repo.list_task_summaries()?;
                    let releases_by_project = project_repo.list_all_releases()?;
                    let selected_id = preferred_id
                        .filter(|id| projects.iter().any(|p| p.id == *id))
                        .or_else(|| projects.first().map(|p| p.id));
                    let (tasks, groups, members, releases) = match selected_id {
                        Some(id) => {
                            let releases =
                                releases_by_project.get(&id).cloned().unwrap_or_default();
                            (
                                task_repo.list_by_project(id)?,
                                task_repo.list_groups_by_project(id)?,
                                project_repo.list_members(id)?,
                                releases,
                            )
                        }
                        None => (Vec::new(), Vec::new(), Vec::new(), Vec::new()),
                    };
                    Ok::<_, flux_storage::StorageError>((
                        projects,
                        summaries,
                        releases_by_project,
                        selected_id,
                        tasks,
                        groups,
                        members,
                        releases,
                    ))
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                if this.tasks_epoch != epoch {
                    return;
                }
                match loaded {
                    Ok((
                        projects,
                        summaries,
                        releases_by_project,
                        selected_id,
                        tasks,
                        groups,
                        members,
                        releases,
                    )) => {
                        this.projects = projects;
                        this.project_summaries = summaries;
                        this.releases_by_project = releases_by_project;
                        this.project_members = members;
                        this.project_releases = releases;
                        this.bump_sidebar_version();
                        this.selected_project_id = selected_id;
                        this.undo_stack.reset_for_project(selected_id);
                        this.tasks = tasks;
                        this.task_groups = groups;
                        this.bump_tasks_version();
                        this.sync_inspector_inputs(cx);
                        this.set_single_selected_task(None);
                        this.scroll_timeline_for_loaded_project(cx);
                        this.scroll_releases_to_current_version(cx);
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

    fn bootstrap_calendar_data(&mut self, cx: &mut Context<'_, Self>) {
        let cal_epoch = self.next_calendar_epoch();
        let calendar_repo = self.calendar_repo.clone();
        let calendar_config = self.config.clone();

        // Stream 2: Calendar events & overrides loaded asynchronously so they never block first paint.
        cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move {
                    let events = calendar_repo.load_events()?;
                    let overrides = calendar_repo.load_overrides()?;
                    let sync_states = calendar_repo.load_sync_states()?;
                    let filtered = filter_calendar_events(events, &calendar_config);
                    let calendar = WorkCalendar::new(filtered, overrides.clone());
                    Ok::<_, flux_storage::StorageError>((calendar, overrides, sync_states))
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                if this.calendar_epoch != cal_epoch {
                    return;
                }
                match loaded {
                    Ok((calendar, overrides, sync_states)) => {
                        this.calendar = Arc::new(calendar);
                        this.calendar_overrides = overrides;
                        this.calendar_sync_states =
                            super::calendar::filter_calendar_sync_states(sync_states, &this.config);
                        this.calendar_sync_version = this.calendar_sync_version.wrapping_add(1);
                        this.sync_calendars(false, cx);
                    }
                    Err(err) => {
                        error!(error = %err, "failed to load calendar cache from sqlite");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn next_projects_epoch(&mut self) -> u64 {
        self.projects_epoch = self.projects_epoch.wrapping_add(1);
        self.projects_epoch
    }

    pub(crate) fn next_calendar_epoch(&mut self) -> u64 {
        self.calendar_epoch = self.calendar_epoch.wrapping_add(1);
        self.calendar_epoch
    }

    pub(crate) fn next_members_epoch(&mut self) -> u64 {
        self.members_epoch = self.members_epoch.wrapping_add(1);
        self.members_epoch
    }

    pub(crate) fn next_releases_epoch(&mut self) -> u64 {
        self.releases_epoch = self.releases_epoch.wrapping_add(1);
        self.releases_epoch
    }

    pub(crate) fn selected_project(&self) -> Option<&Project> {
        let id = self.selected_project_id?;
        self.projects.iter().find(|p| p.id == id)
    }

    pub(super) fn reset_project_view_state(&mut self) {
        self.tasks.clear();
        self.bump_tasks_version();
        self.task_groups.clear();
        self.project_members.clear();
        self.project_releases.clear();
        self.markdown_cache.clear();
        self.clear_project_ephemeral_state();
    }

    pub(super) fn clear_project_ephemeral_state(&mut self) {
        self.selected_task_id = None;
        self.selected_task_ids.clear();
        self.selected_group_id = None;
        self.markdown_edit = None;
        self.assignee_picker = None;
        self.release_picker = None;
        self.timeline_release_editor = None;
        self.publish_release_dialog = None;
        self.retained_history_tasks.clear();
        self.retained_history_revision = self.retained_history_revision.wrapping_add(1);
        self.cached_history_view_range = None;
        self.history_zoom_lock = None;
        self.history_partition_cache.borrow_mut().take();
        self.history_fade_in.clear();
        self.history_fade_task = None;
        self.history_prune_task = None;
        self.history_anchor_row.set(None);
        self.history_mode_active.set(false);
        self.inspector_member_rename = None;
        self.inspector_release_rename = None;
        self.inspector_release_notes_edit = None;
        self.inspector_released_expanded = false;
        self.inspector_released_toggled_months.clear();
        self.inspector_release_link_edit = None;
        self.inspector_highlighted_release_id = None;
        self.inspector_new_release_date = None;
        self.inspector_link_error = None;
        self.inspector_error = None;
        self.inspector_project_name_error = None;
        self.inspector_task_space_error = None;
        self.inspector_adding_release = false;
        self.inspector_adding_member = false;
        self.member_draft_token = self.member_draft_token.wrapping_add(1);
        self.inspector_adding_link = false;
        self.inspector_link_edit_index = None;
        self.inspector_link_custom_mode = false;
        self.filter_release = None;
        self.inspector_color_picker_open = false;
        self.inspector_group_picker_open = false;
        self.hovered_timeline_task = None;
        self.bar_hovered_task = None;
        self.hovered_stage = None;
        self.hovered_wait_stage = None;
        self.hovered_expected_stage = None;
        self.hovered_release_ids.clear();
        self.hovered_release_date = None;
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
    }

    pub(crate) fn select_project(&mut self, project_id: ProjectId, cx: &mut Context<'_, Self>) {
        if self.selected_project_id == Some(project_id) {
            return;
        }
        if !self.flush_inspector_drafts(cx) {
            return;
        }
        self.selected_project_id = Some(project_id);
        self.project_switch_epoch = self.project_switch_epoch.wrapping_add(1);
        self.clear_project_ephemeral_state();
        self.reset_project_inspector_transient_state(cx);
        self.persist_selected_project(project_id, cx);
        cx.notify();
        let task_repo = self.task_repo.clone();
        let project_repo = self.project_repo.clone();
        let epoch = self.next_tasks_epoch();
        let _ = self.next_members_epoch();
        let _ = self.next_releases_epoch();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let tasks = task_repo.list_by_project(project_id)?;
                    let groups = task_repo.list_groups_by_project(project_id)?;
                    let members = project_repo.list_members(project_id)?;
                    let releases = project_repo.list_releases(project_id)?;
                    Ok::<_, flux_storage::StorageError>((tasks, groups, members, releases))
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                if this.selected_project_id != Some(project_id) || this.tasks_epoch != epoch {
                    return;
                }
                match result {
                    Ok((tasks, groups, members, releases)) => {
                        this.tasks = tasks
                            .into_iter()
                            .filter(|t| !this.deleting_task_ids.contains(&t.id))
                            .map(|task| this.reapply_pending_task_ops(task))
                            .collect();
                        this.task_groups = groups;
                        this.project_members = members;
                        this.releases_by_project
                            .insert(project_id, releases.clone());
                        this.project_releases = releases;
                        this.markdown_cache.clear();
                        this.bump_tasks_version();
                        this.project_meta_version = this.project_meta_version.wrapping_add(1);
                        this.bump_sidebar_version();
                        this.task_v_scroll.set_offset(point(px(0.0), px(0.0)));
                        this.scroll_timeline_for_loaded_project(cx);
                        this.scroll_releases_to_current_version(cx);
                        this.sync_inspector_inputs(cx);
                    }
                    Err(err) => {
                        error!(error = %err, "failed to load project data");
                        this.status_message = Some("加载项目数据失败，请重试".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn flush_before_close(&mut self, cx: &mut Context<'_, Self>) {
        if !self.flush_inspector_drafts(cx) {
            tracing::warn!("inspector draft validation prevented flush before close");
        }
        self.drain_write_queue_sync();
        self.flush_pending_persistence();
    }

    pub(crate) fn window_height(&self) -> f32 {
        self.state.window.height
    }

    pub(crate) fn bump_tasks_version(&mut self) {
        self.tasks_version = self.tasks_version.wrapping_add(1);
    }

    pub(crate) fn bump_sidebar_version(&mut self) {
        self.sidebar_version = self.sidebar_version.wrapping_add(1);
    }

    pub(crate) fn bump_filter_version(&mut self) {
        self.filter_version = self.filter_version.wrapping_add(1);
        self.clear_timeline_hover();
    }

    pub(crate) fn next_tasks_epoch(&mut self) -> u64 {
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
                        this.tasks = tasks
                            .into_iter()
                            .filter(|t| !this.deleting_task_ids.contains(&t.id))
                            .map(|task| this.reapply_pending_task_ops(task))
                            .collect();
                        this.task_groups = groups;
                        this.bump_tasks_version();
                        this.set_single_selected_task(None);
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

    /// Reloads tasks/groups without clearing selection or resetting timeline scroll.
    pub(crate) fn resync_tasks_preserving_view(
        &mut self,
        project_id: ProjectId,
        cx: &mut Context<'_, Self>,
    ) {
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
                        this.tasks = tasks
                            .into_iter()
                            .map(|task| this.reapply_pending_task_ops(task))
                            .collect();
                        this.task_groups = groups;
                        this.bump_tasks_version();
                        this.selected_task_ids
                            .retain(|id| this.tasks.iter().any(|task| task.id == *id));
                        if this
                            .selected_task_id
                            .is_none_or(|id| !this.tasks.iter().any(|task| task.id == id))
                        {
                            this.selected_task_id = this.selected_task_ids.last().copied();
                        }
                        if let Some(group_id) = this.selected_group_id
                            && !this.task_groups.iter().any(|group| group.id == group_id)
                        {
                            this.selected_group_id = None;
                        }
                        this.prune_stale_task_overlays();
                        this.sync_inspector_inputs(cx);
                    }
                    Err(err) => {
                        error!(error = %err, "failed to reload project tasks");
                        this.status_message = Some("刷新任务列表失败，请重试".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn prune_stale_task_overlays(&mut self) {
        let live_task_ids: std::collections::HashSet<TaskId> =
            self.tasks.iter().map(|task| task.id).collect();
        let task_exists = |id: TaskId| live_task_ids.contains(&id);
        if self
            .assignee_picker
            .as_ref()
            .is_some_and(|p| !task_exists(p.task_id))
        {
            self.assignee_picker = None;
        }
        if self
            .release_picker
            .as_ref()
            .is_some_and(|p| !task_exists(p.task_id))
        {
            self.release_picker = None;
        }
        if self
            .stage_editor()
            .is_some_and(|editor| !task_exists(editor.task_id))
        {
            self.set_stage_editor(None);
        }
        if self
            .stage_wait_editor()
            .is_some_and(|editor| !task_exists(editor.task_id))
        {
            self.set_stage_wait_editor(None);
        }
        if self.active_cell_edit().is_some_and(|edit| {
            matches!(
                edit.target,
                super::CellEditTarget::Existing(id, _) if !task_exists(id)
            )
        }) {
            self.set_active_cell_edit(None);
        }
        if self
            .date_cell_menu()
            .is_some_and(|menu| !task_exists(menu.task_id))
        {
            self.set_date_cell_menu(None);
        }
        if self
            .context_menu()
            .is_some_and(|menu| !task_exists(menu.task_id))
        {
            self.set_context_menu(None);
        }
        if self
            .task_links_popover()
            .is_some_and(|pop| !task_exists(pop.task_id))
        {
            self.active_overlay = None;
        }
        if self
            .active_dropdown()
            .is_some_and(|dd| !task_exists(dd.task_id))
        {
            self.set_active_dropdown(None);
        }
        if self.active_date_picker().is_some_and(|dp| {
            matches!(
                dp.target,
                super::DatePickerTarget::TaskField { task_id, .. }
                    if !task_exists(task_id)
            )
        }) {
            self.set_active_date_picker(None);
        }
        if self.markdown_edit.as_ref().is_some_and(|edit| {
            matches!(
                edit.target,
                super::MarkdownTarget::Task(id) if !task_exists(id)
            )
        }) {
            self.markdown_edit = None;
        }
        if self
            .duplicate_prompt()
            .is_some_and(|p| !task_exists(p.existing_task_id))
        {
            self.set_duplicate_prompt(None);
        }
        self.prune_stale_task_drag_and_hover(&live_task_ids);
    }

    fn prune_stale_task_drag_and_hover(
        &mut self,
        live_task_ids: &std::collections::HashSet<TaskId>,
    ) {
        let task_exists = |id: TaskId| live_task_ids.contains(&id);
        let stale_drag = match &self.active_drag {
            Some(super::ActiveDrag::TaskBar(d)) => !task_exists(d.task_id),
            Some(super::ActiveDrag::StageSegment(d)) => !task_exists(d.task_id),
            Some(super::ActiveDrag::ExpectedMarker(d)) => !task_exists(d.task_id),
            _ => false,
        };
        if stale_drag {
            self.active_drag = None;
        }
        if self
            .hovered_timeline_task
            .is_some_and(|id| !task_exists(id))
        {
            self.hovered_timeline_task = None;
        }
        if self.bar_hovered_task.is_some_and(|id| !task_exists(id)) {
            self.bar_hovered_task = None;
        }
        if self.hover_pending_task.is_some_and(|id| !task_exists(id)) {
            self.hover_pending_task = None;
            self.hover_task_timer = None;
        }
        if self.hovered_stage.is_some_and(|(id, _)| !task_exists(id)) {
            self.hovered_stage = None;
        }
        if self
            .hovered_wait_stage
            .is_some_and(|(id, _)| !task_exists(id))
        {
            self.hovered_wait_stage = None;
        }
        if self
            .hovered_expected_stage
            .is_some_and(|(id, _)| !task_exists(id))
        {
            self.hovered_expected_stage = None;
        }
    }

    pub(super) fn load_project_metadata(
        &mut self,
        project_id: ProjectId,
        cx: &mut Context<'_, Self>,
    ) {
        let members_epoch = self.next_members_epoch();
        let releases_epoch = self.next_releases_epoch();
        let project_repo = self.project_repo.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let members = project_repo.list_members(project_id)?;
                    let releases = project_repo.list_releases(project_id)?;
                    let all = project_repo.list_all_releases()?;
                    Ok::<_, flux_storage::StorageError>((members, releases, all))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Ok((members, releases, all)) = result {
                    let members_fresh = this.members_epoch == members_epoch;
                    let releases_fresh = this.releases_epoch == releases_epoch;
                    if releases_fresh {
                        this.releases_by_project = all;
                    }
                    if this.selected_project_id == Some(project_id)
                        && (members_fresh || releases_fresh)
                    {
                        if members_fresh {
                            this.project_members = members;
                        }
                        if releases_fresh {
                            this.apply_project_releases_and_preserve_scroll(releases);
                            this.scroll_releases_to_current_version(cx);
                        }
                        this.project_meta_version = this.project_meta_version.wrapping_add(1);
                        this.sync_inspector_inputs(cx);
                        this.bump_sidebar_version();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn refresh_project_members_for(
        &mut self,
        project_id: ProjectId,
        cx: &mut Context<'_, Self>,
    ) {
        let members_epoch = self.next_members_epoch();
        let project_repo = self.project_repo.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { project_repo.list_members(project_id) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.selected_project_id == Some(project_id)
                    && this.members_epoch == members_epoch
                    && let Ok(members) = result
                {
                    this.project_members = members;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn refresh_project_releases_for(
        &mut self,
        project_id: ProjectId,
        cx: &mut Context<'_, Self>,
    ) {
        let releases_epoch = self.next_releases_epoch();
        let projects_epoch = self.projects_epoch;
        let project_repo = self.project_repo.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let releases = project_repo.list_releases(project_id)?;
                    let all = project_repo.list_all_releases()?;
                    let projects = project_repo.list()?;
                    Ok::<_, flux_storage::StorageError>((releases, all, projects))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.releases_epoch != releases_epoch {
                    return;
                }
                if let Ok((releases, all, projects)) = result {
                    this.releases_by_project = all;
                    if this.projects_epoch == projects_epoch {
                        this.projects = projects;
                    }
                    if this.selected_project_id == Some(project_id) {
                        if let Some(super::ReleaseFilter::Release(filtered_rid)) =
                            this.filter_release
                            && !releases.iter().any(|r| r.id == filtered_rid)
                        {
                            this.filter_release = None;
                            this.bump_filter_version();
                        }
                        this.apply_project_releases_and_preserve_scroll(releases);
                        this.sync_inspector_inputs(cx);
                    }
                    this.project_meta_version = this.project_meta_version.wrapping_add(1);
                    this.bump_sidebar_version();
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
        if !self.sidebar_visible {
            self.project_form = None;
        }
        self.persist_ui_state(cx);
        cx.notify();
    }

    /// Switches the timeline density using a today-first, viewport-center fallback anchor,
    /// decoupling zoom-induced viewport widening from automatic historical task expansion.
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    pub(crate) fn set_timeline_scale(&mut self, scale: TimelineScale, cx: &mut Context<'_, Self>) {
        if self.timeline_scale == scale {
            return;
        }
        self.clear_timeline_hover();
        let today = CivilDate::today();
        let (timeline_start, total_days) = self.compute_timeline_window_at(today);
        let old_width = self.day_width();
        let viewport_w = f32::from(self.timeline_h_scroll.bounds().size.width).max(240.0);
        let old_scroll = (-f32::from(self.timeline_h_scroll.offset().x)).max(0.0);
        let prev_view_start = timeline_start.add_days((old_scroll / old_width).floor() as i64);
        let history_floor = self
            .history_zoom_lock
            .map_or(prev_view_start, |(floor, _)| floor.max(prev_view_start));
        let today_offset_days = timeline_start.days_between(today) as f32;
        let today_old_x = today_offset_days * old_width;
        let today_in_viewport = today_old_x >= old_scroll && today_old_x <= old_scroll + viewport_w;

        self.timeline_scale = scale;
        let new_width = self.day_width();
        let total_w = (total_days as f32) * new_width;
        let max_scroll = (total_w - viewport_w).max(0.0);
        let next_scroll = if today_in_viewport {
            let today_rel_x = today_old_x - old_scroll;
            (today_offset_days * new_width - today_rel_x).clamp(0.0, max_scroll)
        } else {
            let center_days = (old_scroll + viewport_w * 0.5) / old_width;
            (center_days * new_width - viewport_w * 0.5).clamp(0.0, max_scroll)
        };
        let (new_view_start, new_view_end) = self.timeline_viewport_date_range(today, -next_scroll);
        if new_view_start < history_floor {
            self.history_zoom_lock = Some((history_floor, new_view_start));
        } else {
            self.history_zoom_lock = None;
        }
        self.cached_history_view_range = Some((
            self.history_zoom_lock
                .map_or(new_view_start, |(floor, _)| new_view_start.max(floor)),
            new_view_end,
        ));
        self.history_partition_cache.borrow_mut().take();
        self.apply_timeline_horizontal_scroll(next_scroll, cx);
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

    /// Maximum width allowed for a column while dragging its divider: only the
    /// task title column (index 0) reserves 20% manual headroom beyond its
    /// auto-fitted width; all other columns lock to their fitted width.
    pub(crate) fn max_col_width(&self, col_index: usize) -> f32 {
        let cap = if col_index == 0 {
            super::MAX_TITLE_COL_WIDTH
        } else {
            super::MAX_COL_WIDTH
        };
        let min_w = MIN_COL_WIDTHS.get(col_index).copied().unwrap_or(cap);
        let fitted = self.compute_fitted_column_width(col_index);
        let allowed = if col_index == 0 {
            fitted * 1.20
        } else {
            fitted
        };
        allowed.clamp(min_w, cap)
    }

    /// Ensures the derived Gantt cache matches the current workspace inputs.
    pub(crate) fn ensure_gantt_cache(&mut self, today: CivilDate) {
        let is_current = self.derived_gantt_cache.as_ref().is_some_and(|cache| {
            cache.tasks_version == self.tasks_version
                && cache.filter_version == self.filter_version
                && cache.timeline_scale == self.timeline_scale
                && cache.selected_project_id == self.selected_project_id
                && cache.project_meta_version == self.project_meta_version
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
                .filter(|(_, task)| {
                    !task.is_in_backlog()
                        && self.task_matches_filters(task, &query, group_names.as_ref())
                })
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
        let status_bar_stats = crate::gantt::StatusBarStats::compute(
            &self.tasks,
            &self.project_releases,
            today,
            &self.calendar,
        );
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
            project_meta_version: self.project_meta_version,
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
        let stage_dates = self
            .tasks
            .iter()
            .filter(|task| !task.is_in_backlog())
            .flat_map(|task| {
                task.stages.iter().flat_map(|stage| {
                    [
                        stage.planned_end,
                        stage.ready_date(),
                        stage.started_date(),
                        stage.completed_date(),
                    ]
                })
            });
        let milestone_dates = self
            .tasks
            .iter()
            .filter(|task| !task.is_in_backlog())
            .flat_map(|task| {
                task.milestones
                    .iter()
                    .filter_map(|m| m.actual_date().or(m.planned_date))
            });
        let release_dates: Vec<CivilDate> = self
            .project_releases
            .iter()
            .filter_map(|release| release.release_date)
            .collect();
        let earliest_start = self
            .tasks
            .iter()
            .filter(|task| !task.is_in_backlog())
            .filter_map(flux_core::Task::start_date)
            .chain(stage_dates.clone().flatten())
            .chain(release_dates.iter().copied())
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

        let latest_tail = self
            .tasks
            .iter()
            .filter(|task| !task.is_in_backlog())
            .filter_map(flux_core::Task::end_date)
            .chain(stage_dates.flatten())
            .chain(milestone_dates)
            .chain(release_dates)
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

    /// Returns `true` when `date` falls within the currently visible timeline viewport.
    pub(crate) fn is_date_visible_in_timeline(&self, date: CivilDate) -> bool {
        let (timeline_start, total_days) = self.compute_timeline_window();
        let day_width = self.timeline_scale.day_width();
        let offset = timeline_start.days_between(date);
        if offset < 0 || usize::try_from(offset).ok().is_none_or(|o| o >= total_days) {
            return false;
        }
        #[allow(clippy::cast_precision_loss)]
        let target_x = (offset as f32) * day_width;
        let scroll_left = (-f32::from(self.timeline_h_scroll.offset().x)).max(0.0);
        let viewport_w = f32::from(self.timeline_h_scroll.bounds().size.width).max(320.0);
        target_x >= scroll_left && target_x <= scroll_left + viewport_w
    }

    /// Lands the timeline on the latest release when a project has 0 active/cooling
    /// tasks (E12), or otherwise on the default today-anchored left edge.
    pub(crate) fn scroll_timeline_for_loaded_project(&mut self, cx: &mut Context<'_, Self>) {
        let today = CivilDate::today();
        let has_active_or_cooling = self.tasks.iter().any(|task| {
            !task.is_in_backlog()
                && task.lifecycle_tier(&self.project_releases, today)
                    != flux_core::TaskLifecycleTier::Historical
        });
        if self.tasks.iter().any(|task| !task.is_in_backlog()) && !has_active_or_cooling {
            let latest_date = self
                .project_releases
                .iter()
                .filter(|r| r.released)
                .filter_map(|r| r.release_date)
                .max()
                .or_else(|| {
                    self.tasks
                        .iter()
                        .filter(|task| !task.is_in_backlog())
                        .filter_map(flux_core::Task::end_date)
                        .max()
                });
            if let Some(date) = latest_date {
                self.scroll_timeline_to_date(date, cx);
                return;
            }
        }
        self.scroll_timeline_to_default();
    }

    /// Scrolls the timeline horizontally so `date` is comfortably centered in view.
    pub(crate) fn scroll_timeline_to_date(&mut self, date: CivilDate, cx: &mut Context<'_, Self>) {
        let (timeline_start, total_days) = self.compute_timeline_window();
        let day_width = self.timeline_scale.day_width();
        let offset = timeline_start.days_between(date).max(0);
        #[allow(clippy::cast_precision_loss)]
        let max_offset = (total_days as f32 * day_width
            - f32::from(self.timeline_h_scroll.bounds().size.width))
        .max(0.0);
        let viewport_w = f32::from(self.timeline_h_scroll.bounds().size.width).max(day_width);
        #[allow(clippy::cast_precision_loss)]
        let desired =
            ((offset as f32 + 0.5) * day_width - viewport_w * 0.45).clamp(0.0, max_offset);
        self.apply_timeline_horizontal_scroll(desired, cx);
        cx.notify();
    }

    /// Replaces `self.tasks`, refreshes the active project's sidebar summary,
    /// and adapts the horizontal scroll offset cleanly.
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    pub(crate) fn apply_tasks_and_adapt_timeline(&mut self, new_tasks: Vec<Task>) {
        let viewed_date = self.capture_timeline_anchor();
        self.tasks = new_tasks;
        self.finish_tasks_change_and_adapt_timeline(viewed_date);
    }

    /// Replaces a single task in place, refreshes summaries, and adapts the timeline.
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    pub(crate) fn apply_task_update_and_adapt_timeline(&mut self, updated: Task) {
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
        let viewed_days = (old_scroll_x / self.day_width().max(1.0)).round() as i64;
        old_start.add_days(viewed_days)
    }

    #[allow(clippy::cast_precision_loss)]
    pub(crate) fn apply_project_releases_and_preserve_scroll(
        &mut self,
        new_releases: Vec<flux_core::ProjectRelease>,
    ) {
        let (old_start, _) = self.compute_timeline_window();
        let old_scroll_x = (-f32::from(self.timeline_h_scroll.offset().x)).max(0.0);
        self.project_releases = new_releases;
        let (new_start, new_total_days) = self.compute_timeline_window();
        let delta_days = old_start.days_between(new_start);
        if delta_days != 0 {
            let day_w = self.day_width();
            let new_total_w = (new_total_days as f32) * day_w;
            let max_scroll = (new_total_w - 240.0).max(0.0);
            let next_scroll = (old_scroll_x - (delta_days as f32) * day_w).clamp(0.0, max_scroll);
            self.set_timeline_horizontal_scroll(next_scroll);
        }
    }

    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    pub(crate) fn adapt_timeline_window(&mut self) {
        let viewed_date = self.capture_timeline_anchor();
        let (new_start, new_total_days) = self.compute_timeline_window();
        let new_offset_days = new_start.days_between(viewed_date).max(0);
        let new_total_w = (new_total_days as f32) * self.day_width();
        let max_scroll = (new_total_w - 240.0).max(0.0);
        let next_scroll = ((new_offset_days as f32) * self.day_width()).clamp(0.0, max_scroll);
        self.set_timeline_horizontal_scroll(next_scroll);
    }

    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    fn finish_tasks_change_and_adapt_timeline(&mut self, viewed_date: CivilDate) {
        self.bump_tasks_version();
        self.cached_history_view_range = None;
        self.hovered_stage = None;
        self.hovered_wait_stage = None;
        self.hovered_expected_stage = None;
        self.hovered_release_ids.clear();
        self.hovered_release_date = None;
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
