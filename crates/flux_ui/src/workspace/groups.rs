use super::GroupContextMenu;
use super::GroupNameEditState;
use super::WorkspaceView;
use super::undo::UndoOp;
use crate::text_input::TextInput;
use crate::text_input::TextInputEvent;
use flux_core::GROUP_COLORS;
use flux_core::TaskGroupId;
use flux_core::TaskId;
use gpui::Context;
use gpui::Focusable;
use gpui::Pixels;
use gpui::Point;
use gpui::Window;
use gpui::prelude::*;
use tracing::error;

impl WorkspaceView {
    pub(crate) fn open_group_context_menu(
        &mut self,
        group_id: TaskGroupId,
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
        self.set_group_context_menu(Some(GroupContextMenu { group_id, position }));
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
        let Some(write_guard) = self.acquire_data_write_token() else {
            self.clear_all_popovers();
            self.status_message = Some("正在执行其他操作，请稍后重试".into());
            cx.notify();
            return;
        };
        self.clear_all_popovers();
        self.commit_or_cancel_inspector_inline_edits(cx);

        let color_hex = self.next_group_color();
        let insert_at = self
            .tasks
            .iter()
            .position(|t| member_ids.contains(&t.id))
            .unwrap_or(0);
        let before_organization = self.capture_organization_snapshot();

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
        self.reindex_task_sort_orders();
        self.bump_filter_version();
        self.bump_tasks_version();

        let ordered_ids: Vec<TaskId> = self.tasks.iter().map(|t| t.id).collect();
        let epoch = self.next_tasks_epoch();
        let task_repo = self.task_repo.clone();
        let member_ids_bg = member_ids.clone();
        self.selected_task_ids.clear();
        self.selected_task_id = None;

        cx.spawn_in(window, async move |this, cx| {
            let _guard = write_guard;
            let result = cx
                .background_executor()
                .spawn(async move {
                    let created = task_repo.create_group(
                        project_id,
                        "未命名分组",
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
                if this.selected_project_id != Some(project_id) || this.tasks_epoch != epoch {
                    return;
                }
                match result {
                    Ok((created, tasks, groups)) => {
                        this.tasks = tasks;
                        this.bump_tasks_version();
                        this.task_groups = groups;
                        this.push_organization_undo("创建分组", before_organization);
                        this.status_message = None;
                        this.begin_rename_group(created.id, window, cx);
                    }
                    Err(err) => {
                        error!(error = %err, "failed to create task group");
                        this.status_message = Some("创建任务分组失败，请重试".into());
                        this.reload_tasks_for(project_id, cx);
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
        if self.active_cell_edit().is_some() {
            self.commit_cell_edit(cx);
        }
        self.clear_all_popovers();
        self.clear_task_selection(cx);
        let current_name = self
            .task_groups
            .iter()
            .find(|g| g.id == group_id)
            .map_or_default(|g| g.name.clone());
        let return_focus = self.focus_handle.clone();
        let input = cx.new(|cx| {
            let mut ti = TextInput::new("输入分组名称…", cx).with_return_focus(return_focus);
            ti.set_value(&current_name, cx);
            ti
        });
        let focus_handle = input.read(cx).focus_handle(cx);
        let sub = cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
            TextInputEvent::Submit | TextInputEvent::NextField | TextInputEvent::PrevField => {
                this.commit_group_name_edit(cx);
                if this.group_name_edit().is_none() {
                    window.focus(&this.focus_handle, cx);
                }
            }
            TextInputEvent::Blur => {
                this.commit_group_name_edit(cx);
            }
            TextInputEvent::Cancel => {
                this.cancel_group_name_edit(cx);
                window.focus(&this.focus_handle, cx);
            }
            _ => {}
        });
        window.focus(&focus_handle, cx);
        self.set_group_name_edit(Some(GroupNameEditState {
            group_id,
            input,
            _subscription: sub,
        }));
        cx.notify();
    }

    pub(crate) fn commit_group_name_edit(&mut self, cx: &mut Context<'_, Self>) {
        if self.undo_stack.is_in_flight() {
            return;
        }
        let Some(edit) = self.take_group_name_edit() else {
            return;
        };
        let group_id = edit.group_id;
        let new_name = edit.input.read(cx).value().trim().to_string();
        self.rename_group_guarded(group_id, new_name, cx);
    }

    pub(crate) fn rename_group_guarded(
        &mut self,
        group_id: TaskGroupId,
        new_name: String,
        cx: &mut Context<'_, Self>,
    ) {
        if self.undo_stack.is_in_flight() {
            return;
        }
        let new_name = if new_name.trim().len() == new_name.len() {
            new_name
        } else {
            new_name.trim().to_string()
        };
        if new_name.is_empty() {
            self.status_message = Some("分组名称不能为空".into());
            cx.notify();
            return;
        }
        let Some(previous) = self.task_groups.iter().find(|g| g.id == group_id).cloned() else {
            cx.notify();
            return;
        };
        if previous.name == new_name {
            cx.notify();
            return;
        }
        let Some(write_guard) = self.acquire_data_write_token() else {
            self.clear_all_popovers();
            self.status_message = Some("正在执行其他操作，请稍后重试".into());
            cx.notify();
            return;
        };
        if let Some(group) = self.task_groups.iter_mut().find(|g| g.id == group_id) {
            group.name.clone_from(&new_name);
        }
        self.bump_filter_version();
        self.bump_tasks_version();
        self.sync_inspector_inputs(cx);
        let project_id = self.selected_project_id;
        let epoch = self.next_tasks_epoch();
        let task_repo = self.task_repo.clone();
        cx.spawn(async move |this, cx| {
            let _guard = write_guard;
            let result = cx
                .background_executor()
                .spawn(async move { task_repo.rename_group(group_id, &new_name) })
                .await;
            match result {
                Ok(updated) => {
                    let _ = this.update(cx, |this, cx| {
                        if this.selected_project_id != project_id || this.tasks_epoch != epoch {
                            return;
                        }
                        this.push_undo(
                            "重命名分组",
                            UndoOp::GroupMeta {
                                group_id,
                                before_name: previous.name.clone(),
                                after_name: updated.name.clone(),
                                before_color: previous.color_hex,
                                after_color: updated.color_hex,
                            },
                        );
                        this.sync_inspector_inputs(cx);
                        this.trigger_inspector_save_feedback(cx);
                        cx.notify();
                    });
                }
                Err(err) => {
                    error!(error = %err, "failed to rename task group");
                    let _ = this.update(cx, |this, cx| {
                        if this.selected_project_id != project_id || this.tasks_epoch != epoch {
                            return;
                        }
                        this.status_message = Some("更新分组名称失败，请重试".into());
                        if let Some(project_id) = project_id {
                            this.reload_tasks_for(project_id, cx);
                        }
                        cx.notify();
                    });
                }
            }
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn cancel_group_name_edit(&mut self, cx: &mut Context<'_, Self>) {
        if self.take_group_name_edit().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn set_group_color(
        &mut self,
        group_id: TaskGroupId,
        color_hex: u32,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(write_guard) = self.acquire_data_write_token() else {
            self.clear_all_popovers();
            self.status_message = Some("正在执行其他操作，请稍后重试".into());
            cx.notify();
            return;
        };
        self.clear_all_popovers();
        let previous = self.task_groups.iter().find(|g| g.id == group_id).cloned();
        if let Some(group) = self.task_groups.iter_mut().find(|g| g.id == group_id) {
            group.color_hex = color_hex;
        }
        self.bump_tasks_version();
        let project_id = self.selected_project_id;
        let epoch = self.next_tasks_epoch();
        let task_repo = self.task_repo.clone();
        cx.spawn(async move |this, cx| {
            let _guard = write_guard;
            let result = cx
                .background_executor()
                .spawn(async move { task_repo.update_group_color(group_id, color_hex) })
                .await;
            match result {
                Ok(updated) => {
                    let _ = this.update(cx, |this, cx| {
                        if this.selected_project_id != project_id || this.tasks_epoch != epoch {
                            return;
                        }
                        if let Some(previous) = previous
                            && previous.color_hex != updated.color_hex
                        {
                            this.push_undo(
                                "修改分组颜色",
                                UndoOp::GroupMeta {
                                    group_id,
                                    before_name: previous.name.clone(),
                                    after_name: updated.name.clone(),
                                    before_color: previous.color_hex,
                                    after_color: updated.color_hex,
                                },
                            );
                        }
                        cx.notify();
                    });
                }
                Err(err) => {
                    error!(error = %err, "failed to update task group color");
                    let _ = this.update(cx, |this, cx| {
                        if this.selected_project_id != project_id || this.tasks_epoch != epoch {
                            return;
                        }
                        this.status_message = Some("更新分组颜色失败，请重试".into());
                        if let Some(project_id) = project_id {
                            this.reload_tasks_for(project_id, cx);
                        }
                        cx.notify();
                    });
                }
            }
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn dissolve_group(&mut self, group_id: TaskGroupId, cx: &mut Context<'_, Self>) {
        let Some(write_guard) = self.acquire_data_write_token() else {
            self.clear_all_popovers();
            self.status_message = Some("正在执行其他操作，请稍后重试".into());
            cx.notify();
            return;
        };
        self.clear_all_popovers();
        if self
            .group_name_edit()
            .is_some_and(|e| e.group_id == group_id)
        {
            self.set_group_name_edit(None);
        }
        let before_organization = self.capture_organization_snapshot();
        self.task_groups.retain(|g| g.id != group_id);
        for task in &mut self.tasks {
            if task.group_id == Some(group_id) {
                task.group_id = None;
            }
        }
        if self.selected_group_id == Some(group_id) {
            self.selected_group_id = None;
        }
        self.bump_filter_version();
        self.bump_tasks_version();
        self.sync_inspector_inputs(cx);
        let project_id = self.selected_project_id;
        let epoch = self.next_tasks_epoch();
        let task_repo = self.task_repo.clone();
        cx.spawn(async move |this, cx| {
            let _guard = write_guard;
            let result = cx
                .background_executor()
                .spawn(async move { task_repo.dissolve_group(group_id) })
                .await;
            match result {
                Ok(()) => {
                    let _ = this.update(cx, |this, cx| {
                        if this.selected_project_id != project_id || this.tasks_epoch != epoch {
                            return;
                        }
                        this.push_organization_undo("解散分组", before_organization);
                        cx.notify();
                    });
                }
                Err(err) => {
                    error!(error = %err, "failed to dissolve task group");
                    let _ = this.update(cx, |this, cx| {
                        if this.selected_project_id != project_id || this.tasks_epoch != epoch {
                            return;
                        }
                        this.status_message = Some("解散分组失败，请重试".into());
                        if let Some(project_id) = project_id {
                            this.reload_tasks_for(project_id, cx);
                        }
                        cx.notify();
                    });
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// Dissolves any in-memory task groups that have fewer than 2 remaining tasks.
    pub(super) fn prune_small_groups_in_memory(&mut self) {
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
        if self
            .selected_group_id
            .is_some_and(|gid| small_groups.contains(&gid))
        {
            self.selected_group_id = None;
        }
        if self
            .group_name_edit()
            .is_some_and(|edit| small_groups.contains(&edit.group_id))
        {
            self.set_group_name_edit(None);
        }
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
        let Some(write_guard) = self.acquire_data_write_token() else {
            self.clear_all_popovers();
            self.status_message = Some("正在执行其他操作，请稍后重试".into());
            cx.notify();
            return;
        };
        self.clear_all_popovers();
        let before_organization = self.capture_organization_snapshot();

        let mut remaining = Vec::with_capacity(self.tasks.len());
        let mut removed_by_group: std::collections::HashMap<TaskGroupId, Vec<flux_core::Task>> =
            std::collections::HashMap::new();
        let mut group_order: Vec<TaskGroupId> = Vec::new();
        for mut task in self.tasks.drain(..) {
            if target_ids.contains(&task.id)
                && let Some(orig_gid) = task.group_id.take()
            {
                if !removed_by_group.contains_key(&orig_gid) {
                    group_order.push(orig_gid);
                }
                removed_by_group.entry(orig_gid).or_default().push(task);
            } else {
                remaining.push(task);
            }
        }
        // Re-insert each group's detached tasks right after their original group
        // so cross-group removals preserve local proximity.
        for orig_gid in group_order {
            if let Some(detached) = removed_by_group.remove(&orig_gid) {
                let insert_pos = remaining
                    .iter()
                    .rposition(|t| t.group_id == Some(orig_gid))
                    .map_or(remaining.len(), |last| last + 1);
                remaining.splice(insert_pos..insert_pos, detached);
            }
        }
        self.tasks = remaining;
        self.reindex_task_sort_orders();

        self.prune_small_groups_in_memory();
        self.selected_task_ids.clear();
        self.selected_task_id = None;
        self.sync_inspector_inputs(cx);
        self.bump_filter_version();
        self.bump_tasks_version();

        let ordered_ids: Vec<TaskId> = self.tasks.iter().map(|t| t.id).collect();
        let epoch = self.next_tasks_epoch();
        let task_repo = self.task_repo.clone();
        cx.spawn(async move |this, cx| {
            let _guard = write_guard;
            let result = cx
                .background_executor()
                .spawn(async move {
                    task_repo.remove_tasks_from_group(project_id, &target_ids, &ordered_ids)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.selected_project_id != Some(project_id) || this.tasks_epoch != epoch {
                    return;
                }
                match result {
                    Ok(()) => {
                        this.push_organization_undo("退出分组", before_organization);
                        cx.notify();
                    }
                    Err(err) => {
                        error!(error = %err, "failed to remove selected tasks from group");
                        this.status_message = Some("退出分组失败，请重试".into());
                        this.reload_tasks_for(project_id, cx);
                        cx.notify();
                    }
                }
            });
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
        let Some(write_guard) = self.acquire_data_write_token() else {
            self.clear_all_popovers();
            self.status_message = Some("正在执行其他操作，请稍后重试".into());
            cx.notify();
            return;
        };
        self.clear_all_popovers();
        let before_organization = self.capture_organization_snapshot();

        // Move the task right after the last remaining task of its old group so the group stays contiguous.
        let mut task = self.tasks.remove(idx);
        task.group_id = None;
        let insert_pos = self
            .tasks
            .iter()
            .rposition(|t| t.group_id == Some(old_group_id))
            .map_or(idx.min(self.tasks.len()), |last| last + 1);
        self.tasks.insert(insert_pos, task);
        self.reindex_task_sort_orders();
        self.prune_small_groups_in_memory();
        self.bump_filter_version();
        self.bump_tasks_version();

        let ordered_ids: Vec<TaskId> = self.tasks.iter().map(|t| t.id).collect();
        let epoch = self.next_tasks_epoch();
        let task_repo = self.task_repo.clone();
        cx.spawn(async move |this, cx| {
            let _guard = write_guard;
            let result = cx
                .background_executor()
                .spawn(async move {
                    task_repo.set_task_group_and_reorder(project_id, task_id, None, &ordered_ids)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.selected_project_id != Some(project_id) || this.tasks_epoch != epoch {
                    return;
                }
                match result {
                    Ok(()) => {
                        this.push_organization_undo("移出分组", before_organization);
                        cx.notify();
                    }
                    Err(err) => {
                        error!(error = %err, "failed to remove task from group");
                        this.status_message = Some("移出分组失败，请重试".into());
                        this.reload_tasks_for(project_id, cx);
                        cx.notify();
                    }
                }
            });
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
        if self.undo_stack.is_in_flight() {
            return;
        }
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
        let Some(write_guard) = self.acquire_data_write_token() else {
            self.clear_all_popovers();
            self.status_message = Some("正在执行其他操作，请稍后重试".into());
            cx.notify();
            return;
        };
        let before_organization = self.capture_organization_snapshot();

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
        self.reindex_task_sort_orders();
        self.prune_small_groups_in_memory();
        self.bump_filter_version();
        self.bump_tasks_version();

        let ordered_ids: Vec<TaskId> = self.tasks.iter().map(|t| t.id).collect();
        let epoch = self.next_tasks_epoch();
        let task_repo = self.task_repo.clone();

        cx.spawn(async move |this, cx| {
            let _guard = write_guard;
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

            let _ = this.update(cx, |this, cx| {
                if this.selected_project_id != Some(project_id) || this.tasks_epoch != epoch {
                    return;
                }
                match result {
                    Ok(()) => {
                        this.push_organization_undo("移动任务", before_organization);
                        cx.notify();
                    }
                    Err(err) => {
                        error!(error = %err, "failed to persist task move");
                        this.status_message = Some("保存任务排序失败，请重试".into());
                        this.reload_tasks_for(project_id, cx);
                        cx.notify();
                    }
                }
            });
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
        let Some(write_guard) = self.acquire_data_write_token() else {
            self.clear_all_popovers();
            self.status_message = Some("正在执行其他操作，请稍后重试".into());
            cx.notify();
            return;
        };
        let before_organization = self.capture_organization_snapshot();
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
        self.reindex_task_sort_orders();
        self.prune_small_groups_in_memory();
        self.bump_filter_version();
        self.bump_tasks_version();

        let ordered_ids: Vec<TaskId> = self.tasks.iter().map(|t| t.id).collect();
        let epoch = self.next_tasks_epoch();
        let task_repo = self.task_repo.clone();
        cx.spawn(async move |this, cx| {
            let _guard = write_guard;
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
            let _ = this.update(cx, |this, cx| {
                if this.selected_project_id != Some(project_id) || this.tasks_epoch != epoch {
                    return;
                }
                match result {
                    Ok(()) => {
                        this.push_organization_undo("移出分组", before_organization);
                        cx.notify();
                    }
                    Err(err) => {
                        error!(error = %err, "failed to persist task ungroup drop");
                        this.status_message = Some("移出分组失败，请重试".into());
                        this.reload_tasks_for(project_id, cx);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Moves an entire task group to the end of the project's task list.
    pub(crate) fn move_group_to_end(&mut self, group_id: TaskGroupId, cx: &mut Context<'_, Self>) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let Some(write_guard) = self.acquire_data_write_token() else {
            self.clear_all_popovers();
            self.status_message = Some("正在执行其他操作，请稍后重试".into());
            cx.notify();
            return;
        };
        let before_organization = self.capture_organization_snapshot();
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
        self.reindex_task_sort_orders();
        self.bump_tasks_version();

        let ordered_ids: Vec<TaskId> = self.tasks.iter().map(|t| t.id).collect();
        let epoch = self.next_tasks_epoch();
        let task_repo = self.task_repo.clone();
        cx.spawn(async move |this, cx| {
            let _guard = write_guard;
            let result = cx
                .background_executor()
                .spawn(async move { task_repo.reorder(project_id, &ordered_ids) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.selected_project_id != Some(project_id) || this.tasks_epoch != epoch {
                    return;
                }
                match result {
                    Ok(()) => {
                        this.push_organization_undo("调整分组顺序", before_organization);
                        cx.notify();
                    }
                    Err(err) => {
                        error!(error = %err, "failed to persist group move to end");
                        this.status_message = Some("保存分组排序失败，请重试".into());
                        this.reload_tasks_for(project_id, cx);
                        cx.notify();
                    }
                }
            });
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
        let Some(write_guard) = self.acquire_data_write_token() else {
            self.clear_all_popovers();
            self.status_message = Some("正在执行其他操作，请稍后重试".into());
            cx.notify();
            return;
        };
        let before_organization = self.capture_organization_snapshot();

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
        self.reindex_task_sort_orders();
        self.bump_tasks_version();

        let ordered_ids: Vec<TaskId> = self.tasks.iter().map(|t| t.id).collect();
        let epoch = self.next_tasks_epoch();
        let task_repo = self.task_repo.clone();
        cx.spawn(async move |this, cx| {
            let _guard = write_guard;
            let result = cx
                .background_executor()
                .spawn(async move { task_repo.reorder(project_id, &ordered_ids) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.selected_project_id != Some(project_id) || this.tasks_epoch != epoch {
                    return;
                }
                match result {
                    Ok(()) => {
                        this.push_organization_undo("调整分组顺序", before_organization);
                        cx.notify();
                    }
                    Err(err) => {
                        error!(error = %err, "failed to persist group order");
                        this.status_message = Some("保存分组排序失败，请重试".into());
                        this.reload_tasks_for(project_id, cx);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Re-synchronizes in-memory `task.sort_order` with the current `self.tasks`
    /// ordering so organization undo/redo snapshots always capture consistent orders.
    pub(crate) fn reindex_task_sort_orders(&mut self) {
        for (idx, task) in self.tasks.iter_mut().enumerate() {
            task.sort_order = i64::try_from(idx).unwrap_or(i64::MAX);
        }
    }
}
