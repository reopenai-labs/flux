use super::ConfirmAction;
use super::ConfirmDialog;
use super::WorkspaceView;
use flux_core::ProjectId;
use flux_core::StageAction;
use flux_core::StageId;
use flux_core::TaskId;
use gpui::Context;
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

    pub(super) fn open_confirm_dialog(
        &mut self,
        dialog: ConfirmDialog,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.clear_all_popovers();
        self.set_stage_adjust_prompt(None);
        self.set_context_menu(None);
        self.set_confirm_dialog(Some(dialog));
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(crate) fn cancel_confirm_dialog(&mut self, cx: &mut Context<'_, Self>) {
        if self.take_confirm_dialog().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn accept_confirm_dialog(&mut self, cx: &mut Context<'_, Self>) {
        let Some(dialog) = self.take_confirm_dialog() else {
            return;
        };
        match dialog.action {
            ConfirmAction::DeleteProject(project_id) => self.delete_project(project_id, cx),
            ConfirmAction::DeleteTask(task_id) => self.delete_task(task_id, cx),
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
        }
        cx.notify();
    }
}
