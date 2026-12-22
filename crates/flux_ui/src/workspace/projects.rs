use super::InspectorTab;
use super::ProjectFormState;
use super::WorkspaceView;
use crate::text_input::TextInput;
use crate::text_input::TextInputEvent;
use flux_core::NewProject;
use flux_core::PROJECT_COLORS;
use flux_core::ProjectId;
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
        self.open_project_form("", "", color, window, cx);
    }

    pub(crate) fn open_project_inspector(
        &mut self,
        project_id: ProjectId,
        cx: &mut Context<'_, Self>,
    ) {
        if self.selected_project_id != Some(project_id) {
            self.select_project(project_id, cx);
        }
        self.inspector_tab = Some(InspectorTab::Project);
        self.scroll_releases_to_current_version(cx);
        self.persist_ui_state(cx);
        self.schedule_timeline_scroll_clamp(cx);
        cx.notify();
    }

    pub(crate) fn toggle_project_inspector_for(
        &mut self,
        project_id: ProjectId,
        cx: &mut Context<'_, Self>,
    ) {
        if self.selected_project_id == Some(project_id)
            && self.inspector_tab == Some(InspectorTab::Project)
        {
            self.close_inspector_drawer(cx);
            return;
        }
        self.open_project_inspector(project_id, cx);
    }

    pub(super) fn open_project_form(
        &mut self,
        name: &str,
        description: &str,
        color_hex: u32,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let return_focus = self.focus_handle.clone();
        let name_input = cx.new(|cx| {
            let mut input =
                TextInput::new("输入项目名称…", cx).with_return_focus(return_focus.clone());
            input.set_value(name, cx);
            input
        });
        let desc_input = cx.new(|cx| {
            let mut input = TextInput::new("项目简介（可选）", cx).with_return_focus(return_focus);
            input.set_value(description, cx);
            input
        });
        let subs = vec![
            cx.subscribe_in(
                &name_input,
                window,
                |this, _, event, window, cx| match event {
                    TextInputEvent::Submit => {
                        this.submit_project_form(cx);
                        if this.project_form.is_none() {
                            window.focus(&this.focus_handle, cx);
                        }
                    }
                    TextInputEvent::Cancel => {
                        this.close_project_form(cx);
                        window.focus(&this.focus_handle, cx);
                    }
                    TextInputEvent::NextField | TextInputEvent::PrevField => {
                        this.focus_project_form_field(1, window, cx);
                    }
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &desc_input,
                window,
                |this, _, event, window, cx| match event {
                    TextInputEvent::Submit => {
                        this.submit_project_form(cx);
                        if this.project_form.is_none() {
                            window.focus(&this.focus_handle, cx);
                        }
                    }
                    TextInputEvent::Cancel => {
                        this.close_project_form(cx);
                        window.focus(&this.focus_handle, cx);
                    }
                    TextInputEvent::NextField | TextInputEvent::PrevField => {
                        this.focus_project_form_field(0, window, cx);
                    }
                    _ => {}
                },
            ),
        ];

        let focus_handle = name_input.read(cx).focus_handle(cx);
        name_input.update(cx, TextInput::select_all_text);
        window.focus(&focus_handle, cx);
        self.set_project_form(Some(ProjectFormState {
            name_input,
            desc_input,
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
        let target = if field_index == 0 {
            &form.name_input
        } else {
            &form.desc_input
        };
        let handle = target.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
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
        let Some(write_guard) = self.acquire_data_write_token() else {
            return;
        };
        let description = form.desc_input.read(cx).value().to_string();
        let color_hex = form.color_hex;
        let project_repo = self.project_repo.clone();
        let payload = NewProject {
            name,
            description,
            color_hex,
            current_version: String::new(),
        };
        let projects_epoch = self.next_projects_epoch();
        let _ = self.next_releases_epoch();
        let _ = self.next_members_epoch();
        cx.spawn(async move |this, cx| {
            let _guard = write_guard;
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
                        if this.projects_epoch == projects_epoch {
                            this.projects = list;
                            this.project_summaries = summaries;
                            this.bump_sidebar_version();
                        }
                        let _ = this.next_tasks_epoch();
                        let _ = this.next_releases_epoch();
                        let _ = this.next_members_epoch();
                        this.selected_project_id = Some(created.id);
                        this.set_project_form(None);
                        this.reset_project_view_state();
                        this.sync_inspector_inputs(cx);
                        this.persist_selected_project(created.id, cx);
                        this.reload_calendar(cx);
                        this.load_project_metadata(created.id, cx);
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
        cx.notify();
    }

    pub(crate) fn delete_project(&mut self, project_id: ProjectId, cx: &mut Context<'_, Self>) {
        let Some(write_guard) = self.acquire_data_write_token() else {
            return;
        };
        let project_repo = self.project_repo.clone();
        let task_repo = self.task_repo.clone();
        let projects_epoch = self.next_projects_epoch();
        let _ = self.next_releases_epoch();
        let _ = self.next_members_epoch();

        cx.spawn(async move |this, cx| {
            let _guard = write_guard;
            let result = cx
                .background_executor()
                .spawn(async move {
                    project_repo.delete(project_id)?;
                    let list = project_repo.list()?;
                    let summaries = project_repo.list_task_summaries()?;
                    let all_releases = project_repo.list_all_releases()?;
                    let fallback_id = list.first().map(|p| p.id);
                    let (tasks, groups, members, releases) = match fallback_id {
                        Some(id) => (
                            task_repo.list_by_project(id)?,
                            task_repo.list_groups_by_project(id)?,
                            project_repo.list_members(id)?,
                            project_repo.list_releases(id)?,
                        ),
                        None => (Vec::new(), Vec::new(), Vec::new(), Vec::new()),
                    };
                    Ok::<_, flux_storage::StorageError>((
                        list,
                        summaries,
                        all_releases,
                        fallback_id,
                        tasks,
                        groups,
                        members,
                        releases,
                    ))
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok((
                        list,
                        summaries,
                        all_releases,
                        fallback_id,
                        tasks,
                        groups,
                        members,
                        releases,
                    )) => {
                        let currently_selected = this.selected_project_id == Some(project_id);
                        if this.projects_epoch == projects_epoch {
                            this.projects = list;
                            this.project_summaries = summaries;
                            this.releases_by_project = all_releases;
                            this.project_meta_version = this.project_meta_version.wrapping_add(1);
                            this.bump_sidebar_version();
                        }
                        let _ = this.next_releases_epoch();
                        let _ = this.next_members_epoch();
                        if currently_selected {
                            this.set_project_form(None);
                            let _ = this.next_tasks_epoch();
                            this.selected_project_id = fallback_id;
                            this.reset_project_view_state();
                            this.project_members = members;
                            this.project_releases = releases;
                            this.tasks = tasks;
                            this.task_groups = groups;
                            this.bump_tasks_version();
                            this.sync_inspector_inputs(cx);
                            this.task_v_scroll.set_offset(point(px(0.0), px(0.0)));
                            this.scroll_releases_to_current_version(cx);
                            if let Some(id) = fallback_id {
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

    pub(crate) fn reload_projects_async(&mut self, cx: &mut Context<'_, Self>) {
        let project_repo = self.project_repo.clone();
        let projects_epoch = self.next_projects_epoch();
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
                if this.projects_epoch != projects_epoch {
                    return;
                }
                match result {
                    Ok((list, summaries)) => {
                        this.projects = list;
                        this.project_summaries = summaries;
                        this.bump_sidebar_version();
                    }
                    Err(err) => {
                        error!(error = %err, "failed to reload projects");
                        this.status_message = Some("刷新项目列表失败，请重试".into());
                    }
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
        let Some(write_guard) = self.acquire_data_write_token() else {
            return;
        };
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
        let _ = self.next_projects_epoch();

        cx.spawn(async move |this, cx| {
            let _guard = write_guard;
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
