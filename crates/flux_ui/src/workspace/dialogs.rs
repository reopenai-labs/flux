use super::ConfirmAction;
use super::ConfirmButton;
use super::ConfirmDialog;
use super::WorkspaceView;
use flux_core::MilestoneKey;
use flux_core::ProjectId;
use flux_core::StageAction;
use flux_core::StageId;
use flux_core::StageKey;
use flux_core::StageState;
use flux_core::TaskId;
use gpui::Context;
use gpui::KeyDownEvent;
use gpui::Window;

impl WorkspaceView {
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
                secondary_label: None,
                secondary_action: None,
                destructive: true,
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
                secondary_label: None,
                secondary_action: None,
                destructive: true,
                action: ConfirmAction::DeleteTask(task_id),
            },
            window,
            cx,
        );
    }

    pub(crate) fn request_delete_selected_tasks(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let selected_ids: Vec<TaskId> = self
            .selected_task_ids
            .iter()
            .copied()
            .filter(|id| self.tasks.iter().any(|task| task.id == *id))
            .collect();
        if selected_ids.is_empty() {
            return;
        }
        let count = selected_ids.len();
        let (title, message, confirm_label) = if count == 1 {
            let title = self
                .tasks
                .iter()
                .find(|task| task.id == selected_ids[0])
                .map_or_else(|| "任务".to_string(), |task| task.title.clone());
            (
                "删除任务".to_string(),
                format!("确定删除任务「{title}」？其交付阶段记录将一并删除，此操作无法撤销。"),
                "删除任务".to_string(),
            )
        } else {
            (
                "删除任务".to_string(),
                format!(
                    "确定删除选中的 {count} 个任务？其交付阶段记录将一并删除，此操作无法撤销。"
                ),
                format!("删除 {count} 个任务"),
            )
        };
        self.open_confirm_dialog(
            ConfirmDialog {
                title,
                message,
                confirm_label,
                secondary_label: None,
                secondary_action: None,
                destructive: true,
                action: ConfirmAction::DeleteTasks(selected_ids),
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
        let Some(editor) = self.stage_editor() else {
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
                secondary_label: None,
                secondary_action: None,
                destructive: true,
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
        let target_key = (target.sort_order, target.id.as_i64());
        let is_restore = target.state() == StageState::Skipped;
        let target_label = target.stage_key.label();
        let mut details: Vec<String> = Vec::new();
        let cleared_labels: Vec<&str> = task
            .stages
            .iter()
            .filter(|stage| {
                let key = (stage.sort_order, stage.id.as_i64());
                key > target_key && stage.state() != StageState::NotStarted
            })
            .map(|stage| stage.stage_key.label())
            .collect();
        if !cleared_labels.is_empty() {
            details.push(format!(
                "将清空后续阶段「{}」的进度",
                cleared_labels.join("、")
            ));
        }
        let cleared_milestones: Vec<&str> = MilestoneKey::ALL
            .iter()
            .copied()
            .filter(|milestone| {
                let stage_key = match milestone {
                    MilestoneKey::TestSubmit => StageKey::Dev,
                    MilestoneKey::UatDelivery => StageKey::Test,
                    MilestoneKey::Release => StageKey::Release,
                };
                task.stages.iter().any(|stage| {
                    let key = (stage.sort_order, stage.id.as_i64());
                    stage.stage_key == stage_key
                        && stage.state() == StageState::Done
                        && (stage.id == target.id || key > target_key)
                })
            })
            .map(flux_core::MilestoneKey::label)
            .collect();
        if !cleared_milestones.is_empty() {
            details.push(format!("并重置里程碑「{}」", cleared_milestones.join("、")));
        }
        details.push("此操作无法撤销。".into());
        let title = if is_restore {
            format!("恢复「{target_label}」？")
        } else {
            format!("回退到「{target_label}」？")
        };
        let confirm_label = if is_restore {
            "恢复阶段"
        } else {
            "回退阶段"
        };
        self.open_confirm_dialog(
            ConfirmDialog {
                title,
                message: details.join("，"),
                confirm_label: confirm_label.into(),
                secondary_label: None,
                secondary_action: None,
                destructive: true,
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
        let stage_key = (stage.sort_order, stage.id.as_i64());
        let has_previous_done = task.stages.iter().any(|candidate| {
            let key = (candidate.sort_order, candidate.id.as_i64());
            key < stage_key && candidate.state() == StageState::Done
        });
        let label = stage.stage_key.label();
        let (title, message, confirm_label) = if has_previous_done {
            (
                format!("撤回「{label}」开始？"),
                "将清空开始日期并恢复为等待中，此操作无法撤销。",
                "撤回开始",
            )
        } else {
            (
                format!("重置「{label}」为未开始？"),
                "当前进度将丢失，此操作无法撤销。",
                "重置为未开始",
            )
        };
        self.open_confirm_dialog(
            ConfirmDialog {
                title,
                message: message.into(),
                confirm_label: confirm_label.into(),
                secondary_label: None,
                secondary_action: None,
                destructive: true,
                action: ConfirmAction::ResetStage { task_id, stage_id },
            },
            window,
            cx,
        );
    }

    pub(crate) fn request_jump_to_task_stage(
        &mut self,
        task_id: TaskId,
        target_stage_id: StageId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(task) = self.tasks.iter().find(|task| task.id == task_id).cloned() else {
            return;
        };
        let Some(current) = task.current_stage() else {
            return;
        };
        let Some(target) = task.stages.iter().find(|stage| stage.id == target_stage_id) else {
            return;
        };
        let current_key = (current.sort_order, current.id.as_i64());
        let target_key = (target.sort_order, target.id.as_i64());
        let intermediate: Vec<&str> = task
            .stages
            .iter()
            .filter(|stage| {
                let key = (stage.sort_order, stage.id.as_i64());
                key > current_key
                    && key < target_key
                    && !matches!(stage.state(), StageState::Done | StageState::Skipped)
            })
            .map(|stage| stage.stage_key.label())
            .collect();
        let current_label = current.stage_key.label();
        let target_label = target.stage_key.label();
        let message = if current.state() == StageState::InProgress {
            let skipped = if intermediate.is_empty() {
                String::new()
            } else {
                format!("、跳过「{}」", intermediate.join("、"))
            };
            format!("将完成「{current_label}」{skipped}，并推进到「{target_label}」。")
        } else {
            let skipped = if intermediate.is_empty() {
                String::new()
            } else {
                format!("、「{}」", intermediate.join("、"))
            };
            format!("将跳过「{current_label}」{skipped}，并推进到「{target_label}」。")
        };
        let waits_after_jump = current.state() == StageState::InProgress
            || task.stages.iter().any(|stage| {
                let key = (stage.sort_order, stage.id.as_i64());
                key < current_key && stage.state() == StageState::Done
            });
        let secondary_label = if waits_after_jump {
            format!("等待「{target_label}」")
        } else {
            "暂不开始".to_string()
        };
        self.open_confirm_dialog(
            ConfirmDialog {
                title: format!("跳至「{target_label}」阶段？"),
                message,
                confirm_label: format!("开始「{target_label}」"),
                secondary_label: Some(secondary_label),
                secondary_action: Some(ConfirmAction::JumpToStage {
                    task_id,
                    target_stage_id,
                    start_immediately: false,
                }),
                destructive: false,
                action: ConfirmAction::JumpToStage {
                    task_id,
                    target_stage_id,
                    start_immediately: true,
                },
            },
            window,
            cx,
        );
    }

    pub(super) fn open_confirm_dialog(
        &mut self,
        dialog: ConfirmDialog,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.clear_all_popovers();
        self.set_context_menu(None);
        self.confirm_focus = ConfirmButton::Confirm;
        self.set_confirm_dialog(Some(dialog));
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(crate) fn cancel_confirm_dialog(&mut self, cx: &mut Context<'_, Self>) {
        if self.take_confirm_dialog().is_some() {
            self.confirm_focus = ConfirmButton::Confirm;
            cx.notify();
        }
    }

    pub(crate) fn accept_confirm_dialog(&mut self, cx: &mut Context<'_, Self>) {
        let Some(dialog) = self.take_confirm_dialog() else {
            return;
        };
        self.confirm_focus = ConfirmButton::Confirm;
        self.perform_confirm_action(dialog.action, cx);
        cx.notify();
    }

    pub(crate) fn accept_secondary_confirm_dialog(&mut self, cx: &mut Context<'_, Self>) {
        let Some(dialog) = self.take_confirm_dialog() else {
            return;
        };
        self.confirm_focus = ConfirmButton::Confirm;
        if let Some(action) = dialog.secondary_action {
            self.perform_confirm_action(action, cx);
        }
        cx.notify();
    }

    fn perform_confirm_action(&mut self, action: ConfirmAction, cx: &mut Context<'_, Self>) {
        match action {
            ConfirmAction::DeleteProject(project_id) => self.delete_project(project_id, cx),
            ConfirmAction::DeleteTask(task_id) => self.delete_task(task_id, cx),
            ConfirmAction::DeleteTasks(task_ids) => self.delete_tasks(task_ids, cx),
            ConfirmAction::DeleteStage { task_id, stage_id } => {
                let matches_editor = self
                    .stage_editor()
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
            ConfirmAction::JumpToStage {
                task_id,
                target_stage_id,
                start_immediately,
            } => self.jump_to_task_stage(task_id, target_stage_id, start_immediately, cx),
        }
    }

    /// Handles keyboard navigation while a confirmation dialog is open.
    ///
    /// The primary button is focused by default; `Enter` activates the focused
    /// button, `Tab` / `Shift+Tab` and arrow keys cycle focus, and `Esc` cancels.
    pub(super) fn handle_confirm_dialog_key(
        &mut self,
        event: &KeyDownEvent,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let has_secondary = self.confirm_dialog().is_some_and(|dialog| {
            dialog.secondary_label.is_some() && dialog.secondary_action.is_some()
        });
        if self.confirm_dialog().is_none() {
            return false;
        }
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        match key {
            "escape" if !modifiers.modified() => {
                self.cancel_confirm_dialog(cx);
                true
            }
            "enter" if !modifiers.modified() => {
                match self.confirm_focus {
                    ConfirmButton::Cancel => self.cancel_confirm_dialog(cx),
                    ConfirmButton::Secondary => self.accept_secondary_confirm_dialog(cx),
                    ConfirmButton::Confirm => self.accept_confirm_dialog(cx),
                }
                true
            }
            "tab"
                if !modifiers.control
                    && !modifiers.alt
                    && !modifiers.platform
                    && !modifiers.function =>
            {
                self.cycle_confirm_focus(!modifiers.shift, has_secondary, cx);
                true
            }
            "left" | "right" if !modifiers.modified() => {
                self.cycle_confirm_focus(key == "right", has_secondary, cx);
                true
            }
            _ => false,
        }
    }

    fn cycle_confirm_focus(
        &mut self,
        forward: bool,
        has_secondary: bool,
        cx: &mut Context<'_, Self>,
    ) {
        let mut order = vec![ConfirmButton::Cancel];
        if has_secondary {
            order.push(ConfirmButton::Secondary);
        }
        order.push(ConfirmButton::Confirm);
        let len = order.len();
        let current = order
            .iter()
            .position(|button| *button == self.confirm_focus)
            .unwrap_or(len.saturating_sub(1));
        let next = if forward {
            (current + 1) % len
        } else {
            (current + len - 1) % len
        };
        if let Some(button) = order.get(next) {
            self.confirm_focus = *button;
            cx.notify();
        }
    }
}
