use super::ActiveCellEdit;
use super::CellEditTarget;
use super::ColumnHeaderContextMenu;
use super::ColumnResizeState;
use super::DuplicateTaskPrompt;
use super::EditableField;
use super::MAX_TABLE_PANE_WIDTH;
use super::MIN_COL_WIDTHS;
use super::MIN_TABLE_PANE_WIDTH;
use super::WorkspaceView;
use super::estimate_text_width;
use super::undo::UndoOp;
use crate::actions::register_app_menus;
use crate::text_input::TextInput;
use crate::text_input::TextInputEvent;
use flux_core::CivilDate;
use flux_core::NewTask;
use flux_core::ProjectId;
use flux_core::TaskId;
use flux_core::TaskPatch;
use flux_core::TaskPriority;
use flux_core::TaskStatus;
use flux_core::format_assignees;
use gpui::Context;
use gpui::Focusable;
use gpui::Pixels;
use gpui::Point;
use gpui::Window;
use gpui::point;
use gpui::prelude::*;
use gpui::px;
use tracing::error;

impl WorkspaceView {
    pub(crate) fn toggle_column_visibility(
        &mut self,
        col_index: usize,
        cx: &mut Context<'_, Self>,
    ) {
        // Column 0 (`任务名称`) is always kept visible; column 7 (`备注`) is retired.
        if col_index == 0
            || col_index == super::REMARKS_COL_INDEX
            || col_index >= self.col_visible.len()
        {
            return;
        }
        let was_visible = self.col_visible[col_index];
        self.col_visible[col_index] = !was_visible;
        let col_w = self.col_widths[col_index];
        let total = self.total_table_columns_width();
        if was_visible {
            self.table_pane_width = self.table_pane_width.min(total).max(MIN_TABLE_PANE_WIDTH);
        } else {
            let next_pane = (self.table_pane_width + col_w).min(total);
            self.table_pane_width = next_pane.clamp(MIN_TABLE_PANE_WIDTH, MAX_TABLE_PANE_WIDTH);
        }
        let max_scroll = (total - self.table_pane_width).max(0.0);
        let cur_scroll = (-f32::from(self.table_h_scroll.offset().x)).clamp(0.0, max_scroll);
        self.table_h_scroll
            .set_offset(point(px(-cur_scroll), px(0.0)));
        self.persist_ui_state(cx);
        register_app_menus(cx, Some(self.col_visible), self.show_inspector_rail_labels);
        cx.notify();
    }

    /// Starts inline editing directly inside an existing task cell.
    pub(crate) fn begin_task_cell_edit(
        &mut self,
        task_id: TaskId,
        field: EditableField,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.flush_inspector_drafts(cx) {
            return;
        }
        if self.active_cell_edit().is_some() {
            self.commit_cell_edit(cx);
        }
        if self.group_name_edit().is_some() {
            self.commit_group_name_edit(cx);
        }
        self.clear_all_popovers();
        self.set_single_selected_task(Some(task_id));
        self.sync_inspector_inputs(cx);

        let Some(task) = self.tasks.iter().find(|t| t.id == task_id).cloned() else {
            return;
        };
        self.commit_markdown_edit(cx);
        let EditableField::Title = field;
        self.activate_cell_input(
            CellEditTarget::Existing(task_id, field),
            &task.title,
            "任务名称",
            window,
            cx,
        );
    }

    /// Starts inline editing directly inside one of the two reserved blank rows
    /// at the end of the active iteration section.
    pub(crate) fn begin_blank_row_edit(
        &mut self,
        blank_row_index: usize,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.flush_inspector_drafts(cx) {
            return;
        }
        if self.filters_active() {
            self.status_message =
                Some("当前处于筛选模式，新建任务若不匹配条件可清除筛选查看".into());
        }
        if self.history_mode_active.get() {
            self.jump_timeline_to_today(cx);
        }
        if self.active_cell_edit().is_some() {
            self.commit_cell_edit(cx);
        }
        if self.group_name_edit().is_some() {
            self.commit_group_name_edit(cx);
        }
        self.clear_all_popovers();
        self.clear_task_selection(cx);

        self.activate_cell_input(
            CellEditTarget::NewRowTitle(blank_row_index.min(2)),
            "",
            "",
            window,
            cx,
        );
    }

    /// Starts inline editing inside one of the two blank rows at the bottom of
    /// the expanded Planning Backlog (规划事项) section.
    pub(crate) fn begin_backlog_row_edit(
        &mut self,
        blank_row_index: usize,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.flush_inspector_drafts(cx) {
            return;
        }
        if self.active_cell_edit().is_some() {
            self.commit_cell_edit(cx);
        }
        if self.group_name_edit().is_some() {
            self.commit_group_name_edit(cx);
        }
        self.clear_all_popovers();
        self.clear_task_selection(cx);

        self.activate_cell_input(
            CellEditTarget::NewBacklogRowTitle(blank_row_index.min(1)),
            "",
            "",
            window,
            cx,
        );
    }

    pub(super) fn activate_cell_input(
        &mut self,
        target: CellEditTarget,
        initial: &str,
        placeholder: &'static str,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let return_focus = self.focus_handle.clone();
        let input = cx.new(|cx| {
            let mut field = TextInput::new_in_cell(placeholder, cx).with_return_focus(return_focus);
            field.set_value(initial, cx);
            field
        });
        let subscription =
            cx.subscribe_in(
                &input,
                window,
                move |this, _, event, window, cx| match event {
                    TextInputEvent::Submit => {
                        this.commit_cell_edit(cx);
                        window.focus(&this.focus_handle, cx);
                    }
                    TextInputEvent::Blur => {
                        this.commit_cell_edit(cx);
                    }
                    TextInputEvent::Cancel => {
                        this.cancel_cell_edit(cx);
                        window.focus(&this.focus_handle, cx);
                    }
                    TextInputEvent::NextField => this.advance_cell_edit(true, window, cx),
                    TextInputEvent::PrevField => this.advance_cell_edit(false, window, cx),
                    _ => {}
                },
            );
        let focus_handle = input.read(cx).focus_handle(cx);
        window.focus(&focus_handle, cx);

        self.set_active_cell_edit(Some(ActiveCellEdit {
            target,
            input,
            _subscription: subscription,
        }));
        self.status_message = None;
        cx.notify();
    }

    pub(crate) fn cancel_cell_edit(&mut self, cx: &mut Context<'_, Self>) {
        self.set_active_cell_edit(None);
        self.status_message = None;
        cx.notify();
    }

    fn advance_backlog_row_edit(
        &mut self,
        blank_idx: usize,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let raw_value = self
            .active_cell_edit()
            .map_or_default(|e| e.input.read(cx).value().trim().to_string());
        if raw_value.is_empty() {
            self.set_active_cell_edit(None);
            if forward && blank_idx + 1 < 2 {
                self.begin_backlog_row_edit(blank_idx + 1, window, cx);
            } else if !forward && blank_idx > 0 {
                self.begin_backlog_row_edit(blank_idx - 1, window, cx);
            } else {
                cx.notify();
            }
            return;
        }
        self.commit_cell_edit(cx);
        if forward && blank_idx + 1 < 2 {
            self.begin_backlog_row_edit(blank_idx + 1, window, cx);
        }
    }

    /// Commits the current cell edit and moves focus to the next/previous editable cell via Tab/Shift+Tab.
    pub(super) fn advance_cell_edit(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(current_target) = self.active_cell_edit().map(|e| e.target) else {
            return;
        };

        match current_target {
            CellEditTarget::NewBacklogRowTitle(blank_idx) => {
                self.advance_backlog_row_edit(blank_idx, forward, window, cx);
            }
            CellEditTarget::NewRowTitle(blank_idx) => {
                let raw_value = self
                    .active_cell_edit()
                    .map_or_default(|e| e.input.read(cx).value().trim().to_string());

                if raw_value.is_empty() {
                    self.set_active_cell_edit(None);
                    if forward {
                        let next_blank = blank_idx + 1;
                        if next_blank < 3 {
                            self.begin_blank_row_edit(next_blank, window, cx);
                        } else {
                            cx.notify();
                        }
                    } else {
                        let visible_ids: Vec<TaskId> =
                            self.visible_tasks().iter().map(|task| task.id).collect();
                        if let Some(last) = visible_ids.last().copied() {
                            self.begin_task_cell_edit(last, EditableField::Title, window, cx);
                        } else {
                            cx.notify();
                        }
                    }
                    return;
                }

                let Some(project_id) = self.selected_project_id else {
                    self.set_active_cell_edit(None);
                    cx.notify();
                    return;
                };
                let payload = self.build_default_new_task(project_id, raw_value.clone());

                if let Some((existing_task_id, existing_title)) = self
                    .tasks
                    .iter()
                    .find(|t| t.title.trim().eq_ignore_ascii_case(&raw_value))
                    .map(|existing| (existing.id, existing.title.clone()))
                {
                    self.set_active_cell_edit(None);
                    self.set_duplicate_prompt(Some(DuplicateTaskPrompt {
                        project_id,
                        payload,
                        existing_task_id,
                        existing_title,
                    }));
                    cx.notify();
                    return;
                }

                self.set_active_cell_edit(None);
                self.create_task_and_maybe_focus_next(project_id, payload, forward, window, cx);
            }
            CellEditTarget::Existing(task_id, _) => {
                self.commit_cell_edit(cx);
                let visible_ids: Vec<TaskId> =
                    self.visible_tasks().iter().map(|task| task.id).collect();
                let Some(row_idx) = visible_ids.iter().position(|id| *id == task_id) else {
                    cx.notify();
                    return;
                };
                if forward {
                    if let Some(next_task) = visible_ids.get(row_idx + 1).copied() {
                        self.begin_task_cell_edit(next_task, EditableField::Title, window, cx);
                    } else {
                        self.begin_blank_row_edit(0, window, cx);
                    }
                } else if row_idx > 0
                    && let Some(prev_task) = visible_ids.get(row_idx - 1).copied()
                {
                    self.begin_task_cell_edit(prev_task, EditableField::Title, window, cx);
                } else {
                    cx.notify();
                }
            }
        }
    }

    /// Resolves the default milestone to bind to a newly created task (UX-5):
    /// 1. Currently active unreleased milestone filter (so the created task is not hidden).
    /// 2. Nearest upcoming unreleased milestone of the active project.
    /// 3. `None` when no unreleased milestone exists.
    pub(crate) fn default_new_task_release(&self) -> Option<&flux_core::ProjectRelease> {
        if let Some(super::ReleaseFilter::Release(rid)) = self.filter_release
            && let Some(rel) = self
                .project_releases
                .iter()
                .find(|r| r.id == rid && !r.released)
        {
            return Some(rel);
        }
        flux_core::upcoming_release(&self.project_releases, CivilDate::today())
    }

    pub(super) fn build_default_new_task(&self, project_id: ProjectId, title: String) -> NewTask {
        let today = CivilDate::today();
        let release_id = match self.filter_release {
            Some(super::ReleaseFilter::Release(rid)) => Some(rid),
            Some(super::ReleaseFilter::Unassigned) => None,
            None => self.default_new_task_release().map(|r| r.id),
        };
        let priority = self.filter_priority.unwrap_or(TaskPriority::P1);
        let assignees = self
            .filter_assignee
            .as_ref()
            .map_or_default(|name| vec![name.clone()]);
        NewTask {
            project_id,
            title,
            priority,
            assignees,
            release_id,
            start_date: today,
            end_date: today.add_days(3),
            status: TaskStatus::Pending,
        }
    }

    pub(super) fn create_task_and_maybe_focus_next(
        &mut self,
        project_id: ProjectId,
        payload: NewTask,
        focus_created_title: bool,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let task_repo = self.task_repo.clone();
        let switch_epoch = self.project_switch_epoch;
        let window_handle = window.window_handle();
        self.status_message = None;

        self.enqueue_workspace_write(
            Some(project_id),
            move || {
                let created = task_repo.create(&payload)?;
                let tasks = task_repo.list_by_project(project_id)?;
                Ok::<_, flux_storage::StorageError>((created, tasks))
            },
            move |this, result, cx| {
                if this.selected_project_id != Some(project_id)
                    || this.project_switch_epoch != switch_epoch
                {
                    return;
                }
                match result {
                    Ok((created, tasks)) => {
                        let created_id = created.id;
                        this.push_undo(
                            "新建任务",
                            UndoOp::CreateTask {
                                snapshot: Box::new(created),
                            },
                        );
                        let merged: Vec<_> = tasks
                            .into_iter()
                            .map(|task| this.reapply_pending_task_ops(task))
                            .collect();
                        this.apply_tasks_and_adapt_timeline(merged);
                        this.status_message = None;
                        if focus_created_title {
                            cx.spawn(async move |this, cx| {
                                let _ = window_handle.update(cx, |_, window, cx| {
                                    let _ = this.update(cx, |this, cx| {
                                        this.begin_task_cell_edit(
                                            created_id,
                                            EditableField::Title,
                                            window,
                                            cx,
                                        );
                                    });
                                });
                            })
                            .detach();
                        }
                    }
                    Err(err) => {
                        error!(error = %err, "failed to create task");
                        this.status_message = Some("创建任务失败，请重试".into());
                    }
                }
            },
            cx,
        );
        cx.notify();
    }

    fn measure_text_width(
        &self,
        text: &str,
        base_font_px: f32,
        weight: gpui::FontWeight,
        window: Option<&Window>,
    ) -> f32 {
        let font_size_px = (base_font_px + self.config.font_size.delta_px()).max(10.0);
        if text.is_empty() {
            return 0.0;
        }
        if let Some(window) = window {
            let mut style = window.text_style();
            style.font_weight = weight;
            let run = gpui::TextRun {
                len: text.len(),
                font: style.font(),
                color: gpui::Hsla::default(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let shaped = window.text_system().shape_line(
                gpui::SharedString::from(text.to_string()),
                px(font_size_px),
                &[run],
                None,
            );
            return f32::from(shaped.width).ceil();
        }
        let scale = (font_size_px / 13.0).max(0.8);
        estimate_text_width(text) * scale
    }

    fn measure_task_cell_width(
        &self,
        task: &flux_core::Task,
        col_index: usize,
        scale: f32,
        today: CivilDate,
        window: Option<&Window>,
    ) -> f32 {
        match col_index {
            0 => {
                let link_width = match task.links.len() {
                    0 => 0.0,
                    1 => 24.0,
                    _ => 38.0,
                };
                self.measure_text_width(&task.title, 13.0, gpui::FontWeight::MEDIUM, window)
                    + 38.0
                    + link_width
                    + 16.0
            }
            1 => 64.0 * scale,
            2 => {
                let assignees_str = format_assignees(&task.assignees);
                self.measure_text_width(&assignees_str, 12.5, gpui::FontWeight::NORMAL, window)
                    + 28.0
            }
            3 => {
                self.measure_text_width(
                    &task.stage_display_label(),
                    12.0,
                    gpui::FontWeight::MEDIUM,
                    window,
                ) + 54.0
            }
            4 => {
                let label_w = task
                    .release_id
                    .and_then(|rid| self.project_releases.iter().find(|r| r.id == rid))
                    .map_or(48.0, |rel| {
                        let extra = if rel.released {
                            34.0
                        } else if task.is_release_overdue(rel.release_date) {
                            52.0
                        } else if task.status != flux_core::TaskStatus::Done
                            && rel.release_date.is_some_and(|d| {
                                let days = today.days_between(d);
                                (0..=3).contains(&days)
                            })
                        {
                            48.0
                        } else {
                            22.0
                        };
                        self.measure_text_width(
                            &rel.version,
                            12.0,
                            gpui::FontWeight::MEDIUM,
                            window,
                        ) + extra
                    });
                label_w.max(76.0 * scale)
            }
            5 | 6 => 102.0 * scale,
            _ => MIN_COL_WIDTHS[col_index],
        }
    }

    pub(super) fn compute_fitted_column_width(&self, col_index: usize) -> f32 {
        self.compute_fitted_column_width_in_window(col_index, None)
    }

    pub(super) fn compute_fitted_column_width_in_window(
        &self,
        col_index: usize,
        window: Option<&Window>,
    ) -> f32 {
        const HEADERS: [&str; 8] = [
            "任务名称",
            "优先级",
            "负责人",
            "当前阶段",
            "里程碑",
            "开始日期",
            "结束日期",
            "",
        ];
        if col_index >= HEADERS.len() || col_index == super::REMARKS_COL_INDEX {
            return MIN_COL_WIDTHS
                .get(col_index)
                .copied()
                .unwrap_or(super::MAX_COL_WIDTH);
        }
        let scale = ((13.0 + self.config.font_size.delta_px()) / 13.0).max(0.8);
        let mut fitted =
            (self.measure_text_width(HEADERS[col_index], 12.0, gpui::FontWeight::MEDIUM, window)
                + 22.0)
                .max(MIN_COL_WIDTHS[col_index]);

        // Fit against the rows actually displayed in the current table view:
        // - With active search/filters: all matched rows (including matched historical releases).
        // - In history-focused mode (active rows collapsed to the sticky bar): the visible historical rows.
        // - In normal active mode: active/cooling rows plus any historical rows currently mounted in view.
        let today = CivilDate::today();
        let visible = self.visible_tasks();
        let mut display_subset: Vec<&flux_core::Task> = if self.filters_active() {
            visible.clone()
        } else if self.history_mode_active.get() {
            visible
                .iter()
                .copied()
                .filter(|task| self.retained_history_tasks.contains(&task.id))
                .collect()
        } else {
            visible
                .iter()
                .copied()
                .filter(|task| {
                    task.lifecycle_tier(&self.project_releases, today)
                        != flux_core::TaskLifecycleTier::Historical
                        || self.retained_history_tasks.contains(&task.id)
                })
                .collect()
        };
        if self.backlog_expanded {
            display_subset.extend(self.backlog_tasks());
        }
        let sample: &[&flux_core::Task] = if display_subset.is_empty() {
            &visible
        } else {
            &display_subset
        };

        for task in sample {
            let cell_w = self.measure_task_cell_width(task, col_index, scale, today, window);
            fitted = fitted.max(cell_w);
        }

        let cap = if col_index == 0 {
            super::MAX_TITLE_COL_WIDTH
        } else {
            super::MAX_COL_WIDTH
        };
        fitted.clamp(MIN_COL_WIDTHS[col_index], cap)
    }

    pub(super) fn compute_fitted_column_widths(&self, window: Option<&Window>) -> [f32; 8] {
        let mut fitted = [0.0_f32; 8];
        for (idx, w) in fitted.iter_mut().enumerate() {
            *w = self.compute_fitted_column_width_in_window(idx, window);
        }
        fitted
    }

    /// Auto-fits all 8 data columns to the optimal width for their headers and cell contents.
    pub(crate) fn auto_fit_column_widths(&mut self, window: &Window, cx: &mut Context<'_, Self>) {
        self.clear_all_popovers();
        self.col_widths = self.compute_fitted_column_widths(Some(window));
        let total = self.total_table_columns_width();
        self.table_pane_width = total.clamp(MIN_TABLE_PANE_WIDTH, MAX_TABLE_PANE_WIDTH);
        self.table_h_scroll.set_offset(point(px(0.0), px(0.0)));
        self.persist_ui_state(cx);
        cx.notify();
    }

    /// Auto-fits a single column to the optimal width for its header and cell contents.
    pub(crate) fn auto_fit_single_column(
        &mut self,
        col_index: usize,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) {
        if col_index >= self.col_widths.len() {
            return;
        }
        self.clear_all_popovers();
        let fitted = self.compute_fitted_column_widths(Some(window));
        let old_w = self.col_widths[col_index];
        let new_w = fitted[col_index];
        self.col_widths[col_index] = new_w;
        let delta = new_w - old_w;
        let total = self.total_table_columns_width();
        let next_pane = self.table_pane_width + delta;
        self.table_pane_width = next_pane
            .min(total)
            .clamp(MIN_TABLE_PANE_WIDTH, MAX_TABLE_PANE_WIDTH);
        let max_h = (total - self.table_pane_width).max(0.0);
        let cur_x = f32::from(self.table_h_scroll.offset().x);
        let clamped_x = cur_x.clamp(-max_h, 0.0);
        if (clamped_x - cur_x).abs() > f32::EPSILON {
            self.table_h_scroll
                .set_offset(point(px(clamped_x), px(0.0)));
        }
        self.persist_ui_state(cx);
        cx.notify();
    }

    /// Opens the right-click context menu for a data-table column header.
    pub(crate) fn open_header_context_menu(
        &mut self,
        col_index: usize,
        position: Point<Pixels>,
        cx: &mut Context<'_, Self>,
    ) {
        if self.active_cell_edit().is_some() {
            self.commit_cell_edit(cx);
        }
        if self.group_name_edit().is_some() {
            self.commit_group_name_edit(cx);
        }
        self.clear_all_popovers();
        self.clear_task_selection(cx);
        self.set_header_context_menu(Some(ColumnHeaderContextMenu {
            col_index,
            position,
        }));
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
            let total = self.total_table_columns_width();
            self.table_pane_width = self.table_pane_width.min(total).max(MIN_TABLE_PANE_WIDTH);
            self.persist_ui_state(cx);
            cx.notify();
        }
    }

    pub(crate) fn commit_cell_edit(&mut self, cx: &mut Context<'_, Self>) {
        let Some((target, raw_value)) = self
            .active_cell_edit()
            .map(|edit| (edit.target, edit.input.read(cx).value().trim().to_string()))
        else {
            return;
        };

        match target {
            CellEditTarget::NewBacklogRowTitle(_) => {
                if raw_value.is_empty() {
                    let _ = self.take_active_cell_edit();
                    cx.notify();
                    return;
                }
                let Some(project_id) = self.selected_project_id else {
                    let _ = self.take_active_cell_edit();
                    cx.notify();
                    return;
                };
                let payload = flux_core::NewBacklogTask {
                    project_id,
                    title: raw_value,
                    priority: self.filter_priority.unwrap_or(TaskPriority::P1),
                    assignees: self
                        .filter_assignee
                        .clone()
                        .map_or_default(|name| vec![name]),
                    release_id: None,
                };
                self.create_backlog_task_async(project_id, payload, "新建需求", cx);
                let _ = self.take_active_cell_edit();
                cx.notify();
            }
            CellEditTarget::NewRowTitle(_) => {
                if raw_value.is_empty() {
                    let _ = self.take_active_cell_edit();
                    cx.notify();
                    return;
                }
                let Some(project_id) = self.selected_project_id else {
                    let _ = self.take_active_cell_edit();
                    cx.notify();
                    return;
                };
                let payload = self.build_default_new_task(project_id, raw_value.clone());

                if let Some((existing_task_id, existing_title)) = self
                    .tasks
                    .iter()
                    .find(|t| t.title.trim().eq_ignore_ascii_case(&raw_value))
                    .map(|existing| (existing.id, existing.title.clone()))
                {
                    let _ = self.take_active_cell_edit();
                    self.set_duplicate_prompt(Some(DuplicateTaskPrompt {
                        project_id,
                        payload,
                        existing_task_id,
                        existing_title,
                    }));
                    cx.notify();
                    return;
                }

                if self.create_task_async(project_id, payload, "新建任务", cx) {
                    let _ = self.take_active_cell_edit();
                } else {
                    self.status_message = Some("正在执行其他操作，请稍后重试".into());
                    cx.notify();
                }
            }
            CellEditTarget::Existing(task_id, _) => {
                if raw_value.is_empty() {
                    let _ = self.take_active_cell_edit();
                    self.status_message = Some("任务名称不能为空".into());
                    cx.notify();
                    return;
                }
                let Some(existing) = self.tasks.iter().find(|t| t.id == task_id).cloned() else {
                    let _ = self.take_active_cell_edit();
                    cx.notify();
                    return;
                };
                if existing.title == raw_value {
                    let _ = self.take_active_cell_edit();
                    cx.notify();
                    return;
                }
                if self.queue_task_patch(
                    task_id,
                    TaskPatch {
                        title: Some(raw_value),
                        ..TaskPatch::default()
                    },
                    "编辑任务",
                    cx,
                ) {
                    let _ = self.take_active_cell_edit();
                }
            }
        }
    }

    /// Confirms adding a duplicate-named task anyway.
    pub(crate) fn confirm_duplicate_task(&mut self, cx: &mut Context<'_, Self>) {
        let Some(prompt) = self.take_duplicate_prompt() else {
            return;
        };
        if self.selected_project_id != Some(prompt.project_id) {
            cx.notify();
            return;
        }
        let _ = self.create_task_async(prompt.project_id, prompt.payload, "新建任务", cx);
    }

    /// Cancels adding a duplicate task and locates + highlights the existing task.
    #[allow(clippy::cast_precision_loss)]
    pub(crate) fn cancel_duplicate_and_locate(&mut self, cx: &mut Context<'_, Self>) {
        if !self.flush_inspector_drafts(cx) {
            return;
        }
        let Some(prompt) = self.take_duplicate_prompt() else {
            return;
        };
        let target_id = prompt.existing_task_id;
        if self.filters_active() && !self.visible_tasks().iter().any(|task| task.id == target_id) {
            self.clear_task_filters(cx);
        }
        self.set_single_selected_task(Some(target_id));
        self.sync_inspector_inputs(cx);

        if let Some(task) = self.tasks.iter().find(|t| t.id == target_id).cloned() {
            if task.is_backlog() {
                self.backlog_expanded = true;
                cx.notify();
                return;
            }
            let visible = self.visible_tasks();
            let blocks = crate::gantt::layout::build_visual_blocks(&visible, &self.task_groups);
            let mut row_y = 0.0_f32;
            'find_row: for block in &blocks {
                match block {
                    crate::gantt::layout::VisualBlock::Solo(t) => {
                        if t.id == target_id {
                            break 'find_row;
                        }
                        row_y += crate::gantt::layout::ROW_HEIGHT;
                    }
                    crate::gantt::layout::VisualBlock::Group { tasks, .. } => {
                        row_y += crate::gantt::layout::GROUP_HEADER_HEIGHT;
                        for t in tasks {
                            if t.id == target_id {
                                break 'find_row;
                            }
                            row_y += crate::gantt::layout::ROW_HEIGHT;
                        }
                    }
                    crate::gantt::layout::VisualBlock::ActiveQuickAddRow(_) => {
                        row_y += crate::gantt::layout::ROW_HEIGHT;
                    }
                    crate::gantt::layout::VisualBlock::HistoryReleaseHeader { .. } => {
                        row_y += crate::gantt::layout::HISTORY_RELEASE_HEADER_HEIGHT;
                    }
                }
            }
            self.task_v_scroll.set_offset(point(px(0.0), px(-row_y)));

            if let Some(start_date) = task.start_date() {
                let (timeline_start, _) = self.compute_timeline_window();
                let focus_date = start_date.add_days(-1);
                let offset_days = timeline_start.days_between(focus_date).max(0);
                let scroll_x = (offset_days as f32) * self.day_width();
                self.set_timeline_horizontal_scroll(scroll_x);
            }
        }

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
        self.set_resizing_col(Some(ColumnResizeState {
            col_index,
            start_x,
            start_width: self.col_widths[col_index],
        }));
        cx.notify();
    }
}
