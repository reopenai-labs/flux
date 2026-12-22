use super::ConfirmAction;
use super::ConfirmButton;
use super::ConfirmDialog;
use super::WorkspaceView;
use flux_core::ProjectId;
use flux_core::StageAction;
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
            "确定删除任务「{}」？其交付阶段记录将一并删除（删除后可按 Cmd+Z 撤销）。",
            task.title
        );
        self.open_confirm_dialog(
            ConfirmDialog {
                title: "删除任务".into(),
                message,
                confirm_label: "删除任务".into(),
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
                format!(
                    "确定删除任务「{title}」？其交付阶段记录将一并删除（删除后可按 Cmd+Z 撤销）。"
                ),
                "删除任务".to_string(),
            )
        } else {
            (
                "删除任务".to_string(),
                format!(
                    "确定删除选中的 {count} 个任务？其交付阶段记录将一并删除（删除后可按 Cmd+Z 撤销）。"
                ),
                format!("删除 {count} 个任务"),
            )
        };
        self.open_confirm_dialog(
            ConfirmDialog {
                title,
                message,
                confirm_label,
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
                title: format!("跳过「{stage_label}」阶段？"),
                message: format!(
                    "将清空任务「{task_title}」中「{stage_label}」阶段的进度，可在阶段面板中恢复为未开始。"
                ),
                confirm_label: "跳过阶段".into(),
                destructive: true,
                action: ConfirmAction::DeleteStage { task_id, stage_id },
            },
            window,
            cx,
        );
    }

    pub(crate) fn open_confirm_dialog(
        &mut self,
        dialog: ConfirmDialog,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.clear_all_popovers();
        self.set_context_menu(None);
        self.confirm_focus = if dialog.destructive {
            ConfirmButton::Cancel
        } else {
            ConfirmButton::Confirm
        };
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
            ConfirmAction::DeleteRelease {
                project_id,
                release_id,
            } => self.delete_project_release(project_id, release_id, cx),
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
                self.cycle_confirm_focus(!modifiers.shift, cx);
                true
            }
            "left" | "right" if !modifiers.modified() => {
                self.cycle_confirm_focus(key == "right", cx);
                true
            }
            _ => false,
        }
    }

    fn cycle_confirm_focus(&mut self, forward: bool, cx: &mut Context<'_, Self>) {
        let order = [ConfirmButton::Cancel, ConfirmButton::Confirm];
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
