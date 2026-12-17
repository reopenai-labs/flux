use super::ProjectFormMode;
use super::ProjectFormState;
use super::WorkspaceView;
use crate::text_input::TextInput;
use crate::text_input::TextInputEvent;
use flux_core::CivilDate;
use flux_core::NewProject;
use flux_core::PROJECT_COLORS;
use flux_core::ProjectId;
use flux_core::UpdateProject;
use gpui::Context;
use gpui::Focusable;
use gpui::Window;
use gpui::point;
use gpui::prelude::*;
use gpui::px;
use tracing::error;

impl WorkspaceView {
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
    pub(super) fn open_project_form(
        &mut self,
        mode: ProjectFormMode,
        name: &str,
        description: &str,
        current_version: &str,
        next_version: &str,
        next_release_date: Option<CivilDate>,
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
        self.set_project_form(Some(ProjectFormState {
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
        }));
        cx.notify();
    }

    pub(super) fn focus_project_form_field(
        &self,
        field_index: usize,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(form) = self.project_form() else {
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
        if let Some(form) = self.project_form_mut() {
            if form.release_picker_month.is_some() {
                form.release_picker_month = None;
            } else {
                let base = form
                    .next_release_date
                    .unwrap_or_else(CivilDate::today)
                    .first_of_month();
                form.release_picker_month = Some(base);
            }
            cx.notify();
        }
    }

    pub(crate) fn shift_project_release_month(&mut self, delta: i32, cx: &mut Context<'_, Self>) {
        if let Some(form) = self.project_form_mut()
            && let Some(month) = &mut form.release_picker_month
        {
            *month = month.add_months(delta).first_of_month();
            cx.notify();
        }
    }

    pub(crate) fn pick_project_release_date(
        &mut self,
        date: Option<CivilDate>,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(form) = self.project_form_mut() {
            form.next_release_date = date;
            form.release_picker_month = None;
            cx.notify();
        }
    }

    pub(crate) fn set_project_form_color(&mut self, color_hex: u32, cx: &mut Context<'_, Self>) {
        if let Some(form) = self.project_form_mut() {
            form.color_hex = color_hex;
            cx.notify();
        }
    }

    pub(crate) fn close_project_form(&mut self, cx: &mut Context<'_, Self>) {
        self.set_project_form(None);
        cx.notify();
    }

    #[allow(clippy::too_many_lines)]
    pub(crate) fn submit_project_form(&mut self, cx: &mut Context<'_, Self>) {
        let Some(form) = self.project_form() else {
            return;
        };
        let name = form.name_input.read(cx).value().trim().to_string();
        if name.is_empty() {
            if let Some(form) = self.project_form_mut() {
                form.error = Some("项目名称不能为空".into());
            }
            cx.notify();
            return;
        }
        if let Some(form) = self.project_form_mut() {
            form.error = None;
        }
        let Some(form) = self.project_form() else {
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
        let editing_id = match form.mode {
            ProjectFormMode::Create => None,
            ProjectFormMode::Edit(project_id) => Some(project_id),
        };
        let project_repo = self.project_repo.clone();

        if let Some(project_id) = editing_id {
            let payload = UpdateProject {
                name,
                description,
                color_hex,
                current_version,
                next_version,
                next_release_date,
            };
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
                            this.bump_sidebar_version();
                            this.set_project_form(None);
                            this.status_message = None;
                        }
                        Err(err) => {
                            error!(error = %err, "failed to update project");
                            let message = "更新项目失败，请重试".to_string();
                            if let Some(form) = this.project_form_mut() {
                                form.error = Some(message);
                            } else {
                                this.status_message = Some(message);
                            }
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        } else {
            let payload = NewProject {
                name,
                description,
                color_hex,
                current_version,
                next_version,
                next_release_date,
            };
            cx.spawn(async move |this, cx| {
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        let created = project_repo.create(&payload)?;
                        let list = project_repo.list()?;
                        let summaries = project_repo.list_task_summaries()?;
                        Ok::<_, flux_storage::StorageError>((created, list, summaries))
                    })
                    .await;

                let _ = this.update(cx, |this, cx| {
                    match result {
                        Ok((created, list, summaries)) => {
                            this.projects = list;
                            this.project_summaries = summaries;
                            this.bump_sidebar_version();
                            this.selected_project_id = Some(created.id);
                            this.set_project_form(None);
                            this.reset_project_view_state();
                            this.persist_selected_project(created.id, cx);
                            this.reload_calendar(cx);
                        }
                        Err(err) => {
                            error!(error = %err, "failed to create project");
                            let message = "创建项目失败，请重试".to_string();
                            if let Some(form) = this.project_form_mut() {
                                form.error = Some(message);
                            } else {
                                this.status_message = Some(message);
                            }
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    pub(crate) fn delete_project(&mut self, project_id: ProjectId, cx: &mut Context<'_, Self>) {
        let was_selected = self.selected_project_id == Some(project_id);
        let project_repo = self.project_repo.clone();
        let task_repo = self.task_repo.clone();

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    project_repo.delete(project_id)?;
                    let list = project_repo.list()?;
                    let summaries = project_repo.list_task_summaries()?;
                    let next_id = if was_selected {
                        list.first().map(|p| p.id)
                    } else {
                        None
                    };
                    let (tasks, groups) = match next_id {
                        Some(id) => (
                            task_repo.list_by_project(id)?,
                            task_repo.list_groups_by_project(id)?,
                        ),
                        None => (Vec::new(), Vec::new()),
                    };
                    Ok::<_, flux_storage::StorageError>((list, summaries, next_id, tasks, groups))
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok((list, summaries, next_id, tasks, groups)) => {
                        this.projects = list;
                        this.project_summaries = summaries;
                        this.bump_sidebar_version();
                        this.set_project_form(None);
                        if was_selected {
                            this.selected_project_id = next_id;
                            this.reset_project_view_state();
                            this.tasks = tasks;
                            this.task_groups = groups;
                            this.bump_tasks_version();
                            this.task_v_scroll.set_offset(point(px(0.0), px(0.0)));
                            if let Some(id) = next_id {
                                this.persist_selected_project(id, cx);
                            } else {
                                this.state.last_project_id = None;
                                this.persist_ui_state(cx);
                            }
                        } else {
                            this.status_message = None;
                        }
                        this.reload_calendar(cx);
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

    pub(super) fn reload_projects_async(&mut self, cx: &mut Context<'_, Self>) {
        let project_repo = self.project_repo.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let list = project_repo.list()?;
                    let summaries = project_repo.list_task_summaries()?;
                    Ok::<_, flux_storage::StorageError>((list, summaries))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Ok((list, summaries)) = result {
                    this.projects = list;
                    this.project_summaries = summaries;
                    this.bump_sidebar_version();
                }
                cx.notify();
            });
        })
        .detach();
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
        self.bump_sidebar_version();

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
                    this.reload_projects_async(cx);
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }
}
