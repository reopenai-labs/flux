use super::ActiveCellEdit;
use super::CellEditTarget;
use super::ColumnHeaderContextMenu;
use super::ColumnResizeState;
use super::DuplicateTaskPrompt;
use super::EditableField;
use super::MAX_COL_WIDTH;
use super::MAX_TABLE_PANE_WIDTH;
use super::MIN_COL_WIDTHS;
use super::MIN_TABLE_PANE_WIDTH;
use super::WorkspaceView;
use super::estimate_text_width;
use super::undo::UndoOp;
use super::update_payload_from;
use crate::actions::register_app_menus;
use crate::text_input::TextInput;
use crate::text_input::TextInputEvent;
use flux_core::CivilDate;
use flux_core::NewTask;
use flux_core::ProjectId;
use flux_core::TaskId;
use flux_core::TaskPriority;
use flux_core::TaskStatus;
use flux_core::format_assignees;
use flux_core::parse_assignees;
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
        // Column 0 (`任务名称`) is always kept visible.
        if col_index == 0 || col_index >= self.col_visible.len() {
            return;
        }
        let was_visible = self.col_visible[col_index];
        self.col_visible[col_index] = !was_visible;
        let col_w = self.col_widths[col_index];
        let total = self.total_table_columns_width();
        let remarks_last = self.last_visible_is_remarks();
        if was_visible {
            let next_pane = if remarks_last {
                self.table_pane_width
            } else {
                self.table_pane_width.min(total)
            };
            self.table_pane_width = next_pane.max(MIN_TABLE_PANE_WIDTH);
        } else {
            let next_pane = self.table_pane_width + col_w;
            let next_pane = if remarks_last {
                next_pane
            } else {
                next_pane.min(total)
            };
            self.table_pane_width = next_pane.clamp(MIN_TABLE_PANE_WIDTH, MAX_TABLE_PANE_WIDTH);
        }
        let max_scroll = (total - self.table_pane_width).max(0.0);
        let cur_scroll = (-f32::from(self.table_h_scroll.offset().x)).clamp(0.0, max_scroll);
        self.table_h_scroll
            .set_offset(point(px(-cur_scroll), px(0.0)));
        self.persist_ui_state(cx);
        register_app_menus(cx, Some(self.col_visible));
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
        if self.active_cell_edit().is_some() {
            self.commit_cell_edit(cx);
        }
        if self.group_name_edit().is_some() {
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
            EditableField::Remarks => (task.remarks.join(", "), ""),
        };

        self.activate_cell_input(
            CellEditTarget::Existing(task_id, field),
            &initial,
            placeholder,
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
        let committing_new_row = self.active_cell_edit().is_some_and(|edit| {
            matches!(edit.target, CellEditTarget::NewRowTitle(_))
                && !edit.input.read(cx).value().trim().is_empty()
        });

        if self.active_cell_edit().is_some() {
            self.commit_cell_edit(cx);
        }
        if self.group_name_edit().is_some() {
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

    /// Commits the current cell edit and moves focus to the next/previous editable cell via Tab/Shift+Tab.
    #[allow(clippy::too_many_lines)]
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
            CellEditTarget::NewRowTitle(blank_idx) => {
                let raw_value = self
                    .active_cell_edit()
                    .map_or_default(|e| e.input.read(cx).value().trim().to_string());

                if raw_value.is_empty() {
                    self.set_active_cell_edit(None);
                    if forward {
                        self.begin_blank_row_edit(blank_idx + 1, window, cx);
                    } else {
                        let visible_ids: Vec<TaskId> =
                            self.visible_tasks().iter().map(|task| task.id).collect();
                        if let Some(last) = visible_ids.last().copied() {
                            let field = if self.col_visible[7] {
                                EditableField::Remarks
                            } else if self.col_visible[2] {
                                EditableField::Assignees
                            } else {
                                EditableField::Title
                            };
                            self.begin_task_cell_edit(last, field, window, cx);
                        } else {
                            cx.notify();
                        }
                    }
                    return;
                }

                // Commit the new task and, if Tab was pressed forward, jump into its Assignees cell.
                self.set_active_cell_edit(None);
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
                    self.set_duplicate_prompt(Some(DuplicateTaskPrompt {
                        project_id,
                        payload,
                        existing_task_id: existing.id,
                        existing_title: existing.title.clone(),
                    }));
                    cx.notify();
                    return;
                }

                self.create_task_and_maybe_focus_next(project_id, payload, forward, window, cx);
            }
            CellEditTarget::Existing(task_id, field) => {
                self.commit_cell_edit(cx);
                let visible_ids: Vec<TaskId> =
                    self.visible_tasks().iter().map(|task| task.id).collect();
                let Some(row_idx) = visible_ids.iter().position(|id| *id == task_id) else {
                    cx.notify();
                    return;
                };

                if forward {
                    match field {
                        EditableField::Title => {
                            if self.col_visible[2] {
                                self.begin_task_cell_edit(
                                    task_id,
                                    EditableField::Assignees,
                                    window,
                                    cx,
                                );
                            } else if self.col_visible[7] {
                                self.begin_task_cell_edit(
                                    task_id,
                                    EditableField::Remarks,
                                    window,
                                    cx,
                                );
                            } else if let Some(next_task) = visible_ids.get(row_idx + 1).copied() {
                                self.begin_task_cell_edit(
                                    next_task,
                                    EditableField::Title,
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
                                    EditableField::Remarks,
                                    window,
                                    cx,
                                );
                            } else if let Some(next_task) = visible_ids.get(row_idx + 1).copied() {
                                self.begin_task_cell_edit(
                                    next_task,
                                    EditableField::Title,
                                    window,
                                    cx,
                                );
                            } else {
                                self.begin_blank_row_edit(0, window, cx);
                            }
                        }
                        EditableField::Remarks => {
                            if let Some(next_task) = visible_ids.get(row_idx + 1).copied() {
                                self.begin_task_cell_edit(
                                    next_task,
                                    EditableField::Title,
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
                        EditableField::Remarks => {
                            if self.col_visible[2] {
                                self.begin_task_cell_edit(
                                    task_id,
                                    EditableField::Assignees,
                                    window,
                                    cx,
                                );
                            } else {
                                self.begin_task_cell_edit(
                                    task_id,
                                    EditableField::Title,
                                    window,
                                    cx,
                                );
                            }
                        }
                        EditableField::Assignees => {
                            self.begin_task_cell_edit(task_id, EditableField::Title, window, cx);
                        }
                        EditableField::Title => {
                            if row_idx > 0
                                && let Some(prev_task) = visible_ids.get(row_idx - 1).copied()
                            {
                                let prev_field = if self.col_visible[7] {
                                    EditableField::Remarks
                                } else if self.col_visible[2] {
                                    EditableField::Assignees
                                } else {
                                    EditableField::Title
                                };
                                self.begin_task_cell_edit(prev_task, prev_field, window, cx);
                            } else {
                                cx.notify();
                            }
                        }
                    }
                }
            }
        }
    }

    pub(super) fn build_default_new_task(project_id: ProjectId, title: String) -> NewTask {
        let today = CivilDate::today();
        NewTask {
            project_id,
            title,
            priority: TaskPriority::P1,
            assignees: Vec::new(),
            remarks: Vec::new(),
            expected_launch_date: None,
            start_date: today,
            end_date: today.add_days(3),
            status: TaskStatus::Pending,
        }
    }

    pub(super) fn create_task_and_maybe_focus_next(
        &mut self,
        project_id: ProjectId,
        payload: NewTask,
        focus_assignees: bool,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let task_repo = self.task_repo.clone();
        let epoch = self.next_tasks_epoch();
        self.status_message = None;

        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let created = task_repo.create(&payload)?;
                    let tasks = task_repo.list_by_project(project_id)?;
                    Ok::<_, flux_storage::StorageError>((created, tasks))
                })
                .await;

            let _ = this.update_in(cx, |this, window, cx| {
                if this.selected_project_id != Some(project_id) || this.tasks_epoch != epoch {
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
                        this.apply_tasks_and_adapt_timeline(tasks);
                        this.status_message = None;
                        if focus_assignees {
                            let field = if this.col_visible[2] {
                                EditableField::Assignees
                            } else {
                                EditableField::Title
                            };
                            this.begin_task_cell_edit(created_id, field, window, cx);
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
        let Some(edit) = self.active_cell_edit() else {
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

        let Some(existing) = self.tasks.iter().find(|t| t.id == task_id).cloned() else {
            return;
        };
        let mut updated = existing;
        let list = match field {
            EditableField::Assignees => &mut updated.assignees,
            EditableField::Remarks => &mut updated.remarks,
            EditableField::Title => return,
        };
        if *list == parsed {
            cx.notify();
            return;
        }
        *list = parsed;
        let payload = update_payload_from(&updated);
        self.update_task_async(task_id, payload, "编辑标签", cx);
    }

    /// Removes a single tag from `负责人` or `备注` and persists immediately.
    pub(crate) fn remove_task_tag(
        &mut self,
        task_id: TaskId,
        field: EditableField,
        index: usize,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(existing) = self.tasks.iter().find(|t| t.id == task_id).cloned() else {
            return;
        };
        let mut updated = existing;
        let list = match field {
            EditableField::Assignees => &mut updated.assignees,
            EditableField::Remarks => &mut updated.remarks,
            EditableField::Title => return,
        };
        if index >= list.len() {
            return;
        }
        list.remove(index);
        let updated_text = list.join(", ");
        let payload = update_payload_from(&updated);
        if let Some(edit) = self.active_cell_edit()
            && edit.target == CellEditTarget::Existing(task_id, field)
        {
            let input_entity = edit.input.clone();
            input_entity.update(cx, |input, cx| {
                input.set_value(updated_text, cx);
            });
        }
        self.update_task_async(task_id, payload, "移除标签", cx);
    }

    pub(super) fn compute_fitted_column_widths(&self) -> [f32; 8] {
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
            let remarks_str = format_assignees(&task.remarks);
            fitted[7] = fitted[7].max(estimate_text_width(&remarks_str) + 26.0);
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
        let next_pane = self.table_pane_width + delta;
        self.table_pane_width = if self.last_visible_is_remarks() {
            next_pane.clamp(MIN_TABLE_PANE_WIDTH, MAX_TABLE_PANE_WIDTH)
        } else {
            next_pane
                .min(total)
                .clamp(MIN_TABLE_PANE_WIDTH, MAX_TABLE_PANE_WIDTH)
        };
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
        self.clear_task_selection();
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
            if !self.last_visible_is_remarks() {
                let total = self.total_table_columns_width();
                self.table_pane_width = self.table_pane_width.min(total).max(MIN_TABLE_PANE_WIDTH);
            }
            self.persist_ui_state(cx);
            cx.notify();
        }
    }

    pub(crate) fn commit_cell_edit(&mut self, cx: &mut Context<'_, Self>) {
        let Some(edit) = self.take_active_cell_edit() else {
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
                    self.set_duplicate_prompt(Some(DuplicateTaskPrompt {
                        project_id,
                        payload,
                        existing_task_id: existing.id,
                        existing_title: existing.title.clone(),
                    }));
                    cx.notify();
                    return;
                }

                self.create_task_async(project_id, payload, "新建任务", cx);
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
                    EditableField::Remarks => {
                        payload.remarks = parse_assignees(&raw_value);
                    }
                }

                self.update_task_async(task_id, payload, "编辑任务", cx);
            }
        }
    }

    /// Confirms adding a duplicate-named task anyway.
    pub(crate) fn confirm_duplicate_task(&mut self, cx: &mut Context<'_, Self>) {
        let Some(prompt) = self.take_duplicate_prompt() else {
            return;
        };
        self.create_task_async(prompt.project_id, prompt.payload, "新建任务", cx);
    }

    /// Cancels adding a duplicate task and locates + highlights the existing task.
    #[allow(clippy::cast_precision_loss)]
    pub(crate) fn cancel_duplicate_and_locate(&mut self, cx: &mut Context<'_, Self>) {
        let Some(prompt) = self.take_duplicate_prompt() else {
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
