use flux_core::{CivilDate, ProjectId, ProjectReleaseId};
use flux_storage::UnfinishedReleasePolicy;
use gpui::{
    Context, Focusable, FontWeight, MouseButton, Pixels, Point, SharedString, Window, anchored,
    deferred, div, point, prelude::*, px,
};

use crate::Theme;
use crate::text_input::{TextInput, TextInputEvent};
use crate::workspace::{
    ActiveOverlay, DatePickerTarget, PublishReleaseDialogState, PublishUnfinishedChoice,
    TimelineReleaseEditor, TimelineReleaseMenu, WorkspaceView,
};

impl WorkspaceView {
    /// Opens the right-click context menu on the timeline header / release track.
    pub(crate) fn open_timeline_release_menu(
        &mut self,
        date: CivilDate,
        release_ids: Vec<ProjectReleaseId>,
        position: Point<Pixels>,
        cx: &mut Context<'_, Self>,
    ) {
        if self.selected_project_id.is_none() {
            return;
        }
        self.clear_all_popovers();
        self.active_overlay = Some(ActiveOverlay::TimelineReleaseMenu(TimelineReleaseMenu {
            position,
            date,
            release_ids,
        }));
        cx.notify();
    }

    pub(crate) fn timeline_release_menu(&self) -> Option<&TimelineReleaseMenu> {
        match self.active_overlay.as_ref() {
            Some(ActiveOverlay::TimelineReleaseMenu(menu)) => Some(menu),
            _ => None,
        }
    }

    /// Opens the compact inline popover for creating or editing a release near `position`.
    pub(crate) fn open_timeline_release_editor(
        &mut self,
        editing_release_id: Option<ProjectReleaseId>,
        default_date: Option<CivilDate>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.selected_project_id.is_none() {
            return;
        }
        let existing = editing_release_id
            .and_then(|id| self.project_releases.iter().find(|r| r.id == id).cloned());
        let initial_version = existing
            .as_ref()
            .map_or_else(String::new, |r| r.version.clone());
        let initial_notes = existing
            .as_ref()
            .map_or_else(String::new, |r| r.notes.clone());
        let release_date = existing.as_ref().map_or(default_date, |r| r.release_date);
        let released = existing.as_ref().is_some_and(|r| r.released);

        self.clear_all_popovers();
        let return_focus = self.focus_handle.clone();
        let version_input = cx.new(|cx| {
            let mut input =
                TextInput::new("如 v2.5 或 v2.4.1", cx).with_return_focus(return_focus.clone());
            if !initial_version.is_empty() {
                input.set_value(&initial_version, cx);
                input.select_all_text(cx);
            }
            input
        });
        let notes_input = cx.new(|cx| {
            let mut input =
                TextInput::new("里程碑说明（可选）", cx).with_return_focus(return_focus);
            if !initial_notes.is_empty() {
                input.set_value(&initial_notes, cx);
            }
            input
        });

        let v_sub = cx.subscribe_in(
            &version_input,
            window,
            |this, _, event, window, cx| match event {
                TextInputEvent::Submit => this.submit_timeline_release_editor(window, cx),
                TextInputEvent::Cancel => {
                    if this.active_date_picker().is_some() {
                        this.set_active_date_picker(None);
                        cx.notify();
                        return;
                    }
                    this.close_timeline_release_editor(cx);
                    window.focus(&this.focus_handle, cx);
                }
                _ => {}
            },
        );
        let n_sub = cx.subscribe_in(
            &notes_input,
            window,
            |this, _, event, window, cx| match event {
                TextInputEvent::Submit => this.submit_timeline_release_editor(window, cx),
                TextInputEvent::Cancel => {
                    if this.active_date_picker().is_some() {
                        this.set_active_date_picker(None);
                        cx.notify();
                        return;
                    }
                    this.close_timeline_release_editor(cx);
                    window.focus(&this.focus_handle, cx);
                }
                _ => {}
            },
        );

        let handle = version_input.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        self.bump_popover_gen();
        self.timeline_release_editor = Some(TimelineReleaseEditor {
            position,
            editing_release_id,
            version_input,
            notes_input,
            release_date,
            released,
            error: None,
            submitting: false,
            _subscriptions: vec![v_sub, n_sub],
        });
        cx.notify();
    }

    pub(crate) fn close_timeline_release_editor(&mut self, cx: &mut Context<'_, Self>) {
        if self.timeline_release_editor.take().is_some() {
            if self
                .active_date_picker()
                .is_some_and(|p| p.target == DatePickerTarget::TimelineReleaseEditorDraft)
            {
                self.set_active_date_picker(None);
            }
            cx.notify();
        }
    }

    #[allow(clippy::too_many_lines)]
    pub(crate) fn submit_timeline_release_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let Some((editing_id, version, notes, release_date, released, submitting)) =
            self.timeline_release_editor.as_ref().map(|ed| {
                (
                    ed.editing_release_id,
                    ed.version_input.read(cx).value().trim().to_string(),
                    ed.notes_input.read(cx).value().trim().to_string(),
                    ed.release_date,
                    ed.released,
                    ed.submitting,
                )
            })
        else {
            return;
        };
        if submitting {
            return;
        }
        if version.is_empty() {
            if let Some(ed) = self.timeline_release_editor.as_mut() {
                ed.error = Some("里程碑名称不能为空".into());
            }
            cx.notify();
            return;
        }
        if let Some(ed) = self.timeline_release_editor.as_mut() {
            ed.submitting = true;
            ed.error = None;
        }
        let previous_date = editing_id.and_then(|id| {
            self.project_releases
                .iter()
                .find(|r| r.id == id)
                .and_then(|r| r.release_date)
        });
        let project_repo = self.project_repo.clone();
        let focus = self.focus_handle.clone();
        let switch_epoch = self.project_switch_epoch;
        let window_handle = window.window_handle();
        self.enqueue_workspace_write(
            Some(project_id),
            move || {
                if let Some(release_id) = editing_id {
                    project_repo.update_release(
                        project_id,
                        release_id,
                        &version,
                        release_date,
                        released,
                        &notes,
                    )
                } else {
                    project_repo.create_release(project_id, &version, release_date, &notes)
                }
            },
            move |this, result, cx| {
                let same_project = this.selected_project_id == Some(project_id)
                    && this.project_switch_epoch == switch_epoch;
                match result {
                    Ok(saved) => {
                        if same_project {
                            this.close_timeline_release_editor(cx);
                            this.inspector_highlighted_release_id = Some(saved.id);
                            if editing_id.is_some()
                                && previous_date != saved.release_date
                                && let Some(date) = saved.release_date
                                && !this.is_date_visible_in_timeline(date)
                            {
                                this.status_message = Some(format!(
                                    "已将 {} 调整至 {}月{}日",
                                    saved.version,
                                    date.month(),
                                    date.day()
                                ));
                            }
                            cx.spawn(async move |_, cx| {
                                let _ = window_handle.update(cx, |_, window, cx| {
                                    window.focus(&focus, cx);
                                });
                            })
                            .detach();
                        }
                        this.refresh_project_releases_for(project_id, cx);
                    }
                    Err(err) => {
                        if same_project
                            && let Some(ed) = this.timeline_release_editor.as_mut()
                            && ed.editing_release_id == editing_id
                        {
                            ed.submitting = false;
                            ed.error = Some(err.to_string());
                        }
                    }
                }
            },
            cx,
        );
        cx.notify();
    }
}

type MenuClickHandler = Box<
    dyn Fn(&mut WorkspaceView, &gpui::MouseDownEvent, &mut Window, &mut Context<'_, WorkspaceView>),
>;

/// Renders the timeline header / release track right-click context menu.
#[allow(clippy::too_many_lines)]
pub(super) fn render_timeline_release_menu(
    view: &WorkspaceView,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Option<gpui::AnyElement> {
    let menu = view.timeline_release_menu()?;
    let position = menu.position;
    let date = menu.date;
    let release_ids = menu.release_ids.clone();

    let mut card = div()
        .w(px(236.0))
        .p_1()
        .rounded(px(10.0))
        .bg(theme.surface_elevated)
        .border_1()
        .border_color(theme.border)
        .shadow_lg()
        .flex()
        .flex_col()
        .gap_0p5()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _event, _window, cx| {
                cx.stop_propagation();
                if this.active_date_picker().is_some() {
                    this.set_active_date_picker(None);
                    cx.notify();
                }
            }),
        )
        .on_mouse_down_out(cx.listener({
            let popover_gen = view.popover_gen;
            move |this, _event, window, cx| {
                this.schedule_popover_dismiss_on_outside_click(popover_gen, false, window, cx);
            }
        }));

    let menu_item = |id: &'static str,
                     label: String,
                     danger: bool,
                     on_click: MenuClickHandler,
                     cx: &mut Context<'_, WorkspaceView>| {
        div()
            .id(id)
            .h(px(28.0))
            .px_2p5()
            .rounded(px(6.0))
            .flex()
            .items_center()
            .cursor_pointer()
            .text_size(theme.font_px(12.0))
            .text_color(if danger {
                theme.danger
            } else {
                theme.text_primary
            })
            .hover(move |s| {
                if danger {
                    s.bg(theme.danger.opacity(0.12))
                } else {
                    s.bg(theme.surface_hover)
                }
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev, window, cx| {
                    cx.stop_propagation();
                    on_click(this, ev, window, cx);
                }),
            )
            .child(label)
    };

    if release_ids.is_empty() {
        // Scenario A: blank header / track right-click
        card = card.child(menu_item(
            "timeline-ctx-new-release",
            format!("在 {}月{}日 新增里程碑…", date.month(), date.day()),
            false,
            Box::new(move |this, _ev, window, cx| {
                this.open_timeline_release_editor(None, Some(date), position, window, cx);
            }),
            cx,
        ));
    } else if release_ids.len() == 1 {
        // Scenario B: single release flag right-click
        let rid = release_ids[0];
        let release = view
            .project_releases
            .iter()
            .find(|r| r.id == rid)
            .cloned()?;
        let version = release.version.clone();
        let released = release.released;
        let rel_date = release.release_date;
        card = card
            .child(menu_item(
                "timeline-ctx-edit-release",
                format!("编辑 {version}…"),
                false,
                Box::new(move |this, _ev, window, cx| {
                    this.open_timeline_release_editor(Some(rid), rel_date, position, window, cx);
                }),
                cx,
            ))
            .child(menu_item(
                "timeline-ctx-toggle-release",
                if released {
                    "取消已上线标记".to_string()
                } else {
                    "标记为已上线…".to_string()
                },
                false,
                Box::new(move |this, _ev, window, cx| {
                    this.clear_all_popovers();
                    if released {
                        this.unpublish_project_release(rid, cx);
                    } else {
                        this.request_publish_release(rid, window, cx);
                    }
                }),
                cx,
            ))
            .child(menu_item(
                "timeline-ctx-open-drawer",
                "在里程碑抽屉中查看".to_string(),
                false,
                Box::new(move |this, _ev, _window, cx| {
                    this.clear_all_popovers();
                    this.open_releases_drawer(Some(rid), cx);
                }),
                cx,
            ))
            .child(div().h(px(1.0)).my_0p5().bg(theme.grid_line))
            .child(menu_item(
                "timeline-ctx-delete-release",
                format!("删除 {version}…"),
                true,
                Box::new(move |this, _ev, window, cx| {
                    this.request_delete_project_release(rid, window, cx);
                }),
                cx,
            ));
    } else {
        // Scenario C: merged multi-release flag right-click
        let live_releases: Vec<_> = release_ids
            .into_iter()
            .filter_map(|rid| view.project_releases.iter().find(|r| r.id == rid).cloned())
            .collect();
        if live_releases.is_empty() {
            return None;
        }
        let count = live_releases.len();
        card = card.child(
            div()
                .px_2p5()
                .py_1()
                .text_size(theme.font_px(11.0))
                .text_color(theme.text_muted)
                .child(format!("该位置包含 {count} 个里程碑")),
        );
        for (idx, release) in live_releases.into_iter().enumerate() {
            let rid = release.id;
            {
                let date_str = release
                    .release_date
                    .map_or_else(|| "待定".to_string(), CivilDate::format_short);
                let released = release.released;
                let rel_date = release.release_date;
                card = card.child(
                    div()
                        .id(("timeline-ctx-cluster-row", idx))
                        .h(px(28.0))
                        .px_2()
                        .rounded(px(6.0))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_1p5()
                        .hover(move |s| s.bg(theme.surface_hover))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(theme.font_px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text_primary)
                                .child(format!("{} ({date_str})", release.version)),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .id(("timeline-ctx-cluster-edit", idx))
                                        .px_1()
                                        .py_0p5()
                                        .rounded(px(4.0))
                                        .cursor_pointer()
                                        .text_size(theme.font_px(10.5))
                                        .text_color(theme.accent_text)
                                        .hover(move |s| s.bg(theme.accent.opacity(0.14)))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _ev, window, cx| {
                                                cx.stop_propagation();
                                                this.open_timeline_release_editor(
                                                    Some(rid),
                                                    rel_date,
                                                    position,
                                                    window,
                                                    cx,
                                                );
                                            }),
                                        )
                                        .child("编辑"),
                                )
                                .child(
                                    div()
                                        .id(("timeline-ctx-cluster-pub", idx))
                                        .px_1()
                                        .py_0p5()
                                        .rounded(px(4.0))
                                        .cursor_pointer()
                                        .text_size(theme.font_px(10.5))
                                        .text_color(if released {
                                            theme.success
                                        } else {
                                            theme.text_secondary
                                        })
                                        .hover(move |s| s.bg(theme.surface_selected))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _ev, window, cx| {
                                                cx.stop_propagation();
                                                this.clear_all_popovers();
                                                if released {
                                                    this.unpublish_project_release(rid, cx);
                                                } else {
                                                    this.request_publish_release(rid, window, cx);
                                                }
                                            }),
                                        )
                                        .child(if released { "取消" } else { "上线" }),
                                )
                                .child(
                                    div()
                                        .id(("timeline-ctx-cluster-del", idx))
                                        .px_1()
                                        .py_0p5()
                                        .rounded(px(4.0))
                                        .cursor_pointer()
                                        .text_size(theme.font_px(10.5))
                                        .text_color(theme.danger_text)
                                        .hover(move |s| s.bg(theme.danger.opacity(0.14)))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _ev, window, cx| {
                                                cx.stop_propagation();
                                                this.request_delete_project_release(
                                                    rid, window, cx,
                                                );
                                            }),
                                        )
                                        .child("删"),
                                ),
                        ),
                );
            }
        }
        card = card
            .child(div().h(px(1.0)).my_0p5().bg(theme.grid_line))
            .child(menu_item(
                "timeline-ctx-cluster-add",
                format!("在 {}月{}日 新增里程碑…", date.month(), date.day()),
                false,
                Box::new(move |this, _ev, window, cx| {
                    this.open_timeline_release_editor(None, Some(date), position, window, cx);
                }),
                cx,
            ));
    }

    Some(
        deferred(
            anchored()
                .position(position)
                .snap_to_window_with_margin(px(8.0))
                .child(card),
        )
        .with_priority(3)
        .into_any_element(),
    )
}

impl WorkspaceView {
    /// Initiates the "Publish Release" workflow (PRD Module 4).
    ///
    /// - 0 bound tasks: publishes immediately in one step with a status notice.
    /// - N > 0 bound tasks: opens the confirmation / unfinished-task closure dialog.
    pub(crate) fn request_publish_release(
        &mut self,
        release_id: ProjectReleaseId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let Some(release) = self
            .project_releases
            .iter()
            .find(|r| r.id == release_id)
            .cloned()
        else {
            return;
        };
        if release.released {
            return;
        }
        let mut done_count = 0usize;
        let mut unfinished_titles = Vec::new();
        for task in &self.tasks {
            if task.release_id == Some(release_id) {
                if task.has_unfinished_pre_release_stages() {
                    unfinished_titles.push(task.title.clone());
                } else {
                    done_count += 1;
                }
            }
        }
        if done_count == 0 && unfinished_titles.is_empty() {
            self.execute_publish_release(
                project_id,
                release_id,
                UnfinishedReleasePolicy::KeepBound,
                cx,
            );
            return;
        }

        let today = CivilDate::today();
        let other_unreleased: Vec<_> = self
            .project_releases
            .iter()
            .filter(|r| !r.released && r.id != release_id)
            .cloned()
            .collect();
        let default_next = flux_core::upcoming_release(&other_unreleased, today).map(|r| r.id);
        let choice = match default_next {
            Some(next_id) => PublishUnfinishedChoice::MoveToExisting(next_id),
            None => PublishUnfinishedChoice::MoveToNew,
        };
        let return_focus = self.focus_handle.clone();
        let new_version_input = cx
            .new(|cx| TextInput::new("新里程碑名称，如 v2.5", cx).with_return_focus(return_focus));
        let sub =
            cx.subscribe_in(
                &new_version_input,
                window,
                |this, _, event, window, cx| match event {
                    TextInputEvent::Submit => this.confirm_publish_release_dialog(window, cx),
                    TextInputEvent::Cancel => {
                        if this.active_date_picker().is_some() {
                            this.set_active_date_picker(None);
                            cx.notify();
                            return;
                        }
                        this.close_publish_release_dialog(cx);
                        window.focus(&this.focus_handle, cx);
                    }
                    _ => {}
                },
            );
        let focus_new_version =
            !unfinished_titles.is_empty() && choice == PublishUnfinishedChoice::MoveToNew;
        let new_version_focus = new_version_input.read(cx).focus_handle(cx);
        self.clear_all_popovers();
        self.publish_release_dialog = Some(PublishReleaseDialogState {
            project_id,
            release_id,
            version: release.version,
            done_count,
            unfinished_titles,
            choice,
            last_selected_existing_id: default_next,
            new_version_input,
            new_release_date: None,
            error: None,
            submitting: false,
            _subscriptions: vec![sub],
        });
        if focus_new_version {
            window.focus(&new_version_focus, cx);
        } else {
            window.focus(&self.focus_handle, cx);
        }
        cx.notify();
    }

    pub(crate) fn close_publish_release_dialog(&mut self, cx: &mut Context<'_, Self>) {
        if self.publish_release_dialog.take().is_some() {
            if self
                .active_date_picker()
                .is_some_and(|p| p.target == DatePickerTarget::PublishDialogDraft)
            {
                self.set_active_date_picker(None);
            }
            cx.notify();
        }
    }

    pub(crate) fn confirm_publish_release_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some((project_id, release_id, has_unfinished, choice, new_ver, new_date)) =
            self.publish_release_dialog.as_ref().map(|dialog| {
                (
                    dialog.project_id,
                    dialog.release_id,
                    !dialog.unfinished_titles.is_empty(),
                    dialog.choice,
                    dialog.new_version_input.read(cx).value().trim().to_string(),
                    dialog.new_release_date,
                )
            })
        else {
            return;
        };
        let policy = if has_unfinished {
            match choice {
                PublishUnfinishedChoice::MoveToExisting(target_id) => {
                    let valid_target = self
                        .project_releases
                        .iter()
                        .any(|r| r.id == target_id && !r.released && r.id != release_id);
                    if !valid_target {
                        if let Some(dialog) = self.publish_release_dialog.as_mut() {
                            dialog.error = Some("目标里程碑已不存在或已上线，请重新选择".into());
                        }
                        cx.notify();
                        return;
                    }
                    UnfinishedReleasePolicy::MoveToExisting(target_id)
                }
                PublishUnfinishedChoice::MoveToNew => {
                    if new_ver.is_empty() {
                        if let Some(dialog) = self.publish_release_dialog.as_mut() {
                            dialog.error = Some("请输入新里程碑名称".into());
                        }
                        cx.notify();
                        return;
                    }
                    UnfinishedReleasePolicy::MoveToNew {
                        version: new_ver,
                        release_date: new_date,
                    }
                }
                PublishUnfinishedChoice::Unbind => UnfinishedReleasePolicy::Unbind,
            }
        } else {
            UnfinishedReleasePolicy::KeepBound
        };
        if self.execute_publish_release(project_id, release_id, policy, cx) {
            window.focus(&self.focus_handle, cx);
        }
    }

    fn execute_publish_release(
        &mut self,
        project_id: ProjectId,
        release_id: ProjectReleaseId,
        policy: UnfinishedReleasePolicy,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        if self
            .publish_release_dialog
            .as_ref()
            .is_some_and(|dialog| dialog.submitting)
        {
            return false;
        }
        if let Some(dialog) = self.publish_release_dialog.as_mut() {
            dialog.submitting = true;
            dialog.error = None;
        }
        let project_repo = self.project_repo.clone();
        let task_repo = self.task_repo.clone();
        let switch_epoch = self.project_switch_epoch;
        self.enqueue_workspace_write(
            Some(project_id),
            move || {
                let outcome = project_repo.publish_release(project_id, release_id, &policy)?;
                let tasks = task_repo.list_by_project(project_id)?;
                Ok::<_, flux_storage::StorageError>((outcome, tasks))
            },
            move |this, result, cx| {
                let same_project = this.selected_project_id == Some(project_id)
                    && this.project_switch_epoch == switch_epoch;
                let dialog_matches = this
                    .publish_release_dialog
                    .as_ref()
                    .is_some_and(|d| d.project_id == project_id && d.release_id == release_id);
                match result {
                    Ok((_, tasks)) => {
                        if dialog_matches {
                            this.close_publish_release_dialog(cx);
                        }
                        if same_project {
                            let _ = this.next_tasks_epoch();
                            let merged: Vec<_> = tasks
                                .into_iter()
                                .map(|task| this.reapply_pending_task_ops(task))
                                .collect();
                            this.apply_tasks_and_adapt_timeline(merged);
                            this.clear_undo_stack();
                            this.trigger_inspector_save_feedback(cx);
                        }
                        this.refresh_project_releases_for(project_id, cx);
                    }
                    Err(err) => {
                        if dialog_matches && let Some(dialog) = this.publish_release_dialog.as_mut()
                        {
                            dialog.submitting = false;
                            dialog.error = Some(err.to_string());
                        } else if same_project {
                            this.status_message = Some(err.to_string());
                        }
                    }
                }
            },
            cx,
        );
        cx.notify();
        true
    }

    pub(crate) fn unpublish_project_release(
        &mut self,
        release_id: ProjectReleaseId,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        if !self.project_releases.iter().any(|r| r.id == release_id) {
            return;
        }
        let project_repo = self.project_repo.clone();
        let switch_epoch = self.project_switch_epoch;
        self.enqueue_workspace_write(
            Some(project_id),
            move || project_repo.unpublish_release(project_id, release_id),
            move |this, result, cx| {
                let same_project = this.selected_project_id == Some(project_id)
                    && this.project_switch_epoch == switch_epoch;
                match result {
                    Ok(_) => {
                        this.refresh_project_releases_for(project_id, cx);
                        if same_project {
                            this.bump_tasks_version();
                            this.trigger_inspector_save_feedback(cx);
                        }
                    }
                    Err(err) => {
                        if same_project {
                            this.status_message = Some(err.to_string());
                        }
                    }
                }
            },
            cx,
        );
        cx.notify();
    }
}

/// Renders the centered modal dialog for publishing a release with bound tasks.
#[allow(clippy::too_many_lines)]
pub(super) fn render_publish_release_dialog(
    view: &WorkspaceView,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Option<gpui::AnyElement> {
    let dialog = view.publish_release_dialog.as_ref()?;
    if view.selected_project_id != Some(dialog.project_id) {
        return None;
    }
    let release_id = dialog.release_id;
    let version = dialog.version.clone();
    let done_count = dialog.done_count;
    let unfinished_count = dialog.unfinished_titles.len();
    let unfinished_preview: Vec<String> =
        dialog.unfinished_titles.iter().take(4).cloned().collect();
    let choice = dialog.choice;
    let new_version_input = dialog.new_version_input.clone();
    let new_date_label: SharedString = dialog
        .new_release_date
        .map_or_else(|| "选择日期（可选）".into(), |d| d.format_iso().into());
    let error = dialog.error.clone();

    let other_unreleased: Vec<(ProjectReleaseId, String)> = view
        .project_releases
        .iter()
        .filter(|r| !r.released && r.id != release_id)
        .map(|r| {
            let suffix = r
                .release_date
                .map_or_else(String::new, |d| format!(" ({})", d.format_short()));
            (r.id, format!("{}{suffix}", r.version))
        })
        .collect();

    let radio_dot = |selected: bool| {
        div()
            .size(px(14.0))
            .rounded_full()
            .border_1()
            .border_color(if selected { theme.accent } else { theme.border })
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .when(selected, |el| {
                el.child(div().size(px(7.0)).rounded_full().bg(theme.accent))
            })
    };

    let mut card = div()
        .w(px(420.0))
        .p_4()
        .rounded(px(12.0))
        .bg(theme.surface_elevated)
        .border_1()
        .border_color(theme.border)
        .shadow_lg()
        .flex()
        .flex_col()
        .gap_3()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|_this, _ev, _window, cx| cx.stop_propagation()),
        )
        .child(
            div()
                .text_size(theme.font_px(15.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_primary)
                .child(format!("上线里程碑 {version}")),
        );

    if done_count > 0 {
        card = card.child(
            div()
                .p_2p5()
                .rounded(px(8.0))
                .bg(theme.success.opacity(0.08))
                .border_1()
                .border_color(theme.success.opacity(0.22))
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .text_size(theme.font_px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.success_text)
                        .child(format!("{done_count} 项待上线 / 已完成")),
                )
                .child(
                    div()
                        .text_size(theme.font_px(11.5))
                        .text_color(theme.text_secondary)
                        .child(format!(
                            "标记上线后将自动归入时间轴历史演进层（随 {version} 归档）。"
                        )),
                ),
        );
    }

    if unfinished_count > 0 {
        let mut unfinished_box = div()
            .p_2p5()
            .rounded(px(8.0))
            .bg(theme.surface)
            .border_1()
            .border_color(theme.grid_line)
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_size(theme.font_px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.warning.text)
                    .child(format!("{unfinished_count} 项未完成，请选择处置方式")),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .children(unfinished_preview.into_iter().map(|title| {
                        div()
                            .text_size(theme.font_px(11.5))
                            .text_color(theme.text_secondary)
                            .truncate()
                            .child(format!("· {title}"))
                    }))
                    .when(unfinished_count > 4, |el| {
                        el.child(
                            div()
                                .text_size(theme.font_px(11.0))
                                .text_color(theme.text_muted)
                                .child(format!("等共 {unfinished_count} 项")),
                        )
                    }),
            );

        if !other_unreleased.is_empty() {
            let selected_existing = match choice {
                PublishUnfinishedChoice::MoveToExisting(id) => Some(id),
                _ => None,
            };
            let first_id = other_unreleased[0].0;
            unfinished_box = unfinished_box.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .id("publish-choice-existing")
                            .flex()
                            .items_center()
                            .gap_2()
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _ev, _window, cx| {
                                    cx.stop_propagation();
                                    this.set_active_date_picker(None);
                                    if let Some(d) = this.publish_release_dialog.as_mut() {
                                        let target = d
                                            .last_selected_existing_id
                                            .filter(|id| {
                                                this.project_releases.iter().any(|r| {
                                                    r.id == *id
                                                        && !r.released
                                                        && r.id != d.release_id
                                                })
                                            })
                                            .unwrap_or(first_id);
                                        d.last_selected_existing_id = Some(target);
                                        d.choice = PublishUnfinishedChoice::MoveToExisting(target);
                                        d.error = None;
                                    }
                                    cx.notify();
                                }),
                            )
                            .child(radio_dot(selected_existing.is_some()))
                            .child(
                                div()
                                    .text_size(theme.font_px(12.0))
                                    .text_color(theme.text_primary)
                                    .child("顺延至下一个待上线里程碑"),
                            ),
                    )
                    .when(selected_existing.is_some(), |el| {
                        el.child(
                            div().pl_6().flex().flex_wrap().gap_1().children(
                                other_unreleased.into_iter().enumerate().map(
                                    |(idx, (rid, label))| {
                                        let is_cur = selected_existing == Some(rid);
                                        div()
                                            .id(("publish-target-rel", idx))
                                            .h(px(22.0))
                                            .px_2()
                                            .rounded(px(5.0))
                                            .border_1()
                                            .border_color(if is_cur {
                                                theme.accent
                                            } else {
                                                theme.grid_line
                                            })
                                            .bg(if is_cur {
                                                theme.accent.opacity(0.14)
                                            } else {
                                                theme.surface_elevated
                                            })
                                            .flex()
                                            .items_center()
                                            .cursor_pointer()
                                            .text_size(theme.font_px(11.0))
                                            .text_color(if is_cur {
                                                theme.accent_text
                                            } else {
                                                theme.text_secondary
                                            })
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _ev, _window, cx| {
                                                    cx.stop_propagation();
                                                    if let Some(d) =
                                                        this.publish_release_dialog.as_mut()
                                                    {
                                                        d.last_selected_existing_id = Some(rid);
                                                        d.choice =
                                                            PublishUnfinishedChoice::MoveToExisting(
                                                                rid,
                                                            );
                                                    }
                                                    cx.notify();
                                                }),
                                            )
                                            .child(label)
                                    },
                                ),
                            ),
                        )
                    }),
            );
        }

        let is_new = choice == PublishUnfinishedChoice::MoveToNew;
        unfinished_box = unfinished_box
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .id("publish-choice-new")
                            .flex()
                            .items_center()
                            .gap_2()
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _ev, window, cx| {
                                    cx.stop_propagation();
                                    this.set_active_date_picker(None);
                                    if let Some(d) = this.publish_release_dialog.as_mut() {
                                        d.choice = PublishUnfinishedChoice::MoveToNew;
                                        d.error = None;
                                        let handle = d.new_version_input.read(cx).focus_handle(cx);
                                        window.focus(&handle, cx);
                                    }
                                    cx.notify();
                                }),
                            )
                            .child(radio_dot(is_new))
                            .child(
                                div()
                                    .text_size(theme.font_px(12.0))
                                    .text_color(theme.text_primary)
                                    .child("新建下一个里程碑并顺延"),
                            ),
                    )
                    .when(is_new, |el| {
                        el.child(
                            div()
                                .pl_6()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .child(div().flex_1().min_w_0().child(new_version_input))
                                .child(
                                    div()
                                        .id("publish-dialog-new-date")
                                        .h(px(28.0))
                                        .px_2()
                                        .rounded(px(6.0))
                                        .bg(theme.surface_elevated)
                                        .border_1()
                                        .border_color(theme.grid_line)
                                        .flex()
                                        .items_center()
                                        .cursor_pointer()
                                        .text_size(theme.font_px(11.0))
                                        .text_color(theme.text_secondary)
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(
                                                |this, ev: &gpui::MouseDownEvent, _window, cx| {
                                                    cx.stop_propagation();
                                                    let pos = point(
                                                        ev.position.x - px(140.0),
                                                        ev.position.y + px(14.0),
                                                    );
                                                    this.open_publish_dialog_date_picker(pos, cx);
                                                },
                                            ),
                                        )
                                        .child(new_date_label),
                                ),
                        )
                    }),
            )
            .child(
                div()
                    .id("publish-choice-unbind")
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev, _window, cx| {
                            cx.stop_propagation();
                            this.set_active_date_picker(None);
                            if let Some(d) = this.publish_release_dialog.as_mut() {
                                d.choice = PublishUnfinishedChoice::Unbind;
                                d.error = None;
                            }
                            cx.notify();
                        }),
                    )
                    .child(radio_dot(choice == PublishUnfinishedChoice::Unbind))
                    .child(
                        div()
                            .text_size(theme.font_px(12.0))
                            .text_color(theme.text_primary)
                            .child("取消关联里程碑（留在活跃区待规划）"),
                    ),
            );

        card = card.child(unfinished_box);
    }

    if let Some(err) = error {
        card = card.child(
            div()
                .text_size(theme.font_px(11.5))
                .text_color(theme.danger_text)
                .child(err),
        );
    }

    card = card.child(
        div()
            .text_size(theme.font_px(11.0))
            .text_color(theme.text_muted)
            .child(format!(
                "上线后已完成任务将归入历史演进，项目当前里程碑将同步更新为 {version}"
            )),
    );

    card = card.child(
        div()
            .pt_1()
            .flex()
            .items_center()
            .justify_end()
            .gap_2()
            .child({
                let submitting = dialog.submitting;
                div()
                    .id("publish-dialog-cancel")
                    .h(px(30.0))
                    .px_3()
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(theme.border)
                    .flex()
                    .items_center()
                    .text_size(theme.font_px(12.5))
                    .text_color(theme.text_secondary)
                    .when(submitting, |el| el.opacity(0.5))
                    .when(!submitting, |el| {
                        el.cursor_pointer()
                            .hover(move |s| s.bg(theme.surface_hover))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _ev, window, cx| {
                                    cx.stop_propagation();
                                    this.close_publish_release_dialog(cx);
                                    window.focus(&this.focus_handle, cx);
                                }),
                            )
                    })
                    .child("取消")
            })
            .child({
                let submitting = dialog.submitting;
                div()
                    .id("publish-dialog-confirm")
                    .h(px(30.0))
                    .px_3p5()
                    .rounded(px(6.0))
                    .bg(theme.accent_fill)
                    .flex()
                    .items_center()
                    .text_size(theme.font_px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.on_accent)
                    .when(submitting, |el| el.opacity(0.55))
                    .when(!submitting, |el| {
                        el.cursor_pointer()
                            .hover(move |s| s.bg(theme.accent_fill_hover))
                            .active(move |s| s.bg(theme.accent_fill_active))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _ev, window, cx| {
                                    cx.stop_propagation();
                                    this.confirm_publish_release_dialog(window, cx);
                                }),
                            )
                    })
                    .child(if submitting {
                        "处理中…".to_string()
                    } else {
                        format!("确认上线 {version}")
                    })
            }),
    );

    Some(
        deferred(
            div()
                .id("publish-release-backdrop")
                .absolute()
                .inset_0()
                .bg(gpui::black().opacity(0.32))
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _ev, window, cx| {
                        cx.stop_propagation();
                        if this
                            .publish_release_dialog
                            .as_ref()
                            .is_some_and(|d| d.submitting)
                        {
                            return;
                        }
                        if this.active_date_picker().is_some() {
                            this.set_active_date_picker(None);
                            cx.notify();
                            return;
                        }
                        this.close_publish_release_dialog(cx);
                        window.focus(&this.focus_handle, cx);
                    }),
                )
                .child(card),
        )
        .with_priority(4)
        .into_any_element(),
    )
}

/// Renders the compact floating create/edit release popover launched from the timeline header.
#[allow(clippy::too_many_lines)]
pub(super) fn render_timeline_release_editor(
    view: &WorkspaceView,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Option<gpui::AnyElement> {
    let editor = view.timeline_release_editor.as_ref()?;
    let position = editor.position;
    let is_edit = editor.editing_release_id.is_some();
    let version_input = editor.version_input.clone();
    let notes_input = editor.notes_input.clone();
    let date_label: SharedString = editor
        .release_date
        .map_or_else(|| "选择日期（待定）".into(), |d| d.format_iso().into());
    let has_date = editor.release_date.is_some();
    let submitting = editor.submitting;
    let error = editor.error.clone();

    let card = div()
        .w(px(252.0))
        .p_2p5()
        .rounded(px(10.0))
        .bg(theme.surface_elevated)
        .border_1()
        .border_color(theme.border)
        .shadow_lg()
        .flex()
        .flex_col()
        .gap_2()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _event, _window, cx| {
                cx.stop_propagation();
                if this.active_date_picker().is_some() {
                    this.set_active_date_picker(None);
                    cx.notify();
                }
            }),
        )
        .on_mouse_down_out(cx.listener({
            let popover_gen = view.popover_gen;
            move |this, _event, window, cx| {
                this.schedule_popover_dismiss_on_outside_click(popover_gen, false, window, cx);
            }
        }))
        .child(
            div()
                .text_size(theme.font_px(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_primary)
                .child(if is_edit {
                    "编辑里程碑"
                } else {
                    "新增里程碑"
                }),
        )
        .child(version_input)
        .child(
            div()
                .id("timeline-release-editor-date")
                .h(px(28.0))
                .px_2()
                .rounded(px(6.0))
                .bg(theme.surface)
                .border_1()
                .border_color(theme.grid_line)
                .flex()
                .items_center()
                .justify_between()
                .cursor_pointer()
                .text_size(theme.font_px(12.0))
                .text_color(if has_date {
                    theme.text_primary
                } else {
                    theme.text_muted
                })
                .hover(move |s| s.bg(theme.surface_hover))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, event: &gpui::MouseDownEvent, _window, cx| {
                        cx.stop_propagation();
                        let pos = point(event.position.x - px(120.0), event.position.y + px(14.0));
                        this.open_timeline_release_editor_date_picker(pos, cx);
                    }),
                )
                .child(date_label),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_size(theme.font_px(11.0))
                        .text_color(theme.text_secondary)
                        .child("备注"),
                )
                .child(notes_input),
        )
        .when_some(error, |el, err| {
            el.child(
                div()
                    .text_size(theme.font_px(11.0))
                    .text_color(theme.danger_text)
                    .child(err),
            )
        })
        .child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap_1p5()
                .child(
                    div()
                        .id("timeline-release-editor-cancel")
                        .h(px(24.0))
                        .px_2()
                        .rounded(px(5.0))
                        .flex()
                        .items_center()
                        .text_size(theme.font_px(11.5))
                        .text_color(theme.text_muted)
                        .when(submitting, |el| el.opacity(0.5))
                        .when(!submitting, |el| {
                            el.cursor_pointer()
                                .hover(move |s| {
                                    s.bg(theme.surface_hover).text_color(theme.text_primary)
                                })
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _ev, window, cx| {
                                        cx.stop_propagation();
                                        this.close_timeline_release_editor(cx);
                                        window.focus(&this.focus_handle, cx);
                                    }),
                                )
                        })
                        .child("取消"),
                )
                .child(
                    div()
                        .id("timeline-release-editor-save")
                        .h(px(24.0))
                        .px_2p5()
                        .rounded(px(5.0))
                        .bg(theme.accent_fill)
                        .flex()
                        .items_center()
                        .text_size(theme.font_px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.on_accent)
                        .when(submitting, |el| el.opacity(0.6))
                        .when(!submitting, |el| {
                            el.cursor_pointer()
                                .hover(move |s| s.bg(theme.accent_fill_hover))
                                .active(move |s| s.bg(theme.accent_fill_active))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _ev, window, cx| {
                                        cx.stop_propagation();
                                        this.submit_timeline_release_editor(window, cx);
                                    }),
                                )
                        })
                        .child(if submitting { "保存中…" } else { "保存" }),
                ),
        );

    Some(
        deferred(
            anchored()
                .position(position)
                .snap_to_window_with_margin(px(8.0))
                .child(card),
        )
        .with_priority(3)
        .into_any_element(),
    )
}
