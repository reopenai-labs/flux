use flux_core::{CivilDate, ProjectRelease, ProjectReleaseId, TaskId, TaskPatch};
use gpui::{
    Context, Focusable, FontWeight, MouseButton, Pixels, Point, SharedString, Window, anchored,
    deferred, div, prelude::*, px,
};

use crate::Theme;
use crate::text_input::{TextInput, TextInputEvent};
use crate::workspace::{DatePickerTarget, ReleasePickerState, WorkspaceView};

impl WorkspaceView {
    /// Opens the floating release picker for `task_id` anchored at `anchor`.
    pub(crate) fn open_release_picker(
        &mut self,
        task_id: TaskId,
        anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.is_undo_in_flight() || !self.tasks.iter().any(|task| task.id == task_id) {
            return;
        }
        if !self.flush_inspector_drafts(cx) {
            return;
        }
        let default_date = self
            .tasks
            .iter()
            .find(|task| task.id == task_id)
            .and_then(flux_core::Task::end_date)
            .unwrap_or_else(CivilDate::today);
        self.clear_all_popovers();
        self.dismiss_inspector_transient_state(cx);
        self.set_single_selected_task(Some(task_id));
        self.sync_inspector_inputs(cx);

        let return_focus = self.focus_handle.clone();
        let filter_input = cx.new(|cx| {
            let mut input =
                TextInput::new("搜索里程碑…", cx).with_return_focus(return_focus.clone());
            input.set_list_navigation(true);
            input
        });
        let new_version_input =
            cx.new(|cx| TextInput::new("如 v2.4.1", cx).with_return_focus(return_focus));

        let filter_sub = cx.subscribe_in(
            &filter_input,
            window,
            move |this, _, event, window, cx| match event {
                TextInputEvent::Submit => this.submit_release_picker_filter(task_id, window, cx),
                TextInputEvent::Cancel => {
                    this.close_release_picker(cx);
                    window.focus(&this.focus_handle, cx);
                }
                TextInputEvent::MoveUp => this.move_release_picker_selection(-1, cx),
                TextInputEvent::MoveDown => this.move_release_picker_selection(1, cx),
                _ => {}
            },
        );
        let filter_obs = cx.observe(&filter_input, |this, input, cx| {
            let current_query = input.read(cx).value().trim().to_lowercase();
            if let Some(picker) = this.release_picker.as_mut()
                && picker.last_query != current_query
            {
                picker.last_query = current_query;
                picker.active_index = 0;
                picker.error = None;
                cx.notify();
            }
        });
        let create_sub = cx.subscribe_in(
            &new_version_input,
            window,
            move |this, _, event, window, cx| match event {
                TextInputEvent::Submit => this.submit_release_picker_create(task_id, window, cx),
                TextInputEvent::Cancel => {
                    if this.active_date_picker().is_some() {
                        this.set_active_date_picker(None);
                        cx.notify();
                        return;
                    }
                    if let Some(picker) = this.release_picker.as_mut() {
                        picker.creating = false;
                        picker.error = None;
                        let handle = picker.filter_input.read(cx).focus_handle(cx);
                        window.focus(&handle, cx);
                    }
                    cx.notify();
                }
                _ => {}
            },
        );

        let focus_handle = filter_input.read(cx).focus_handle(cx);
        window.focus(&focus_handle, cx);

        self.bump_popover_gen();
        self.release_picker = Some(ReleasePickerState {
            task_id,
            anchor,
            filter_input,
            active_index: 0,
            last_query: String::new(),
            show_all: false,
            creating: false,
            new_version_input,
            new_release_date: Some(default_date),
            error: None,
            submitting: false,
            _subscriptions: vec![filter_sub, filter_obs, create_sub],
        });
        cx.notify();
    }

    pub(crate) fn close_release_picker(&mut self, cx: &mut Context<'_, Self>) {
        if self.release_picker.take().is_some() {
            if self
                .active_date_picker()
                .is_some_and(|p| p.target == DatePickerTarget::ReleasePickerDraft)
            {
                self.set_active_date_picker(None);
            }
            cx.notify();
        }
    }

    /// Returns `(upcoming, released, hidden_count)` for the release picker menu.
    ///
    /// By default (empty query and `!show_all`), shows only the current (nearest)
    /// and next upcoming unreleased milestones (plus the task's currently bound
    /// milestone if it falls outside those two) so the dropdown stays focused;
    /// typing a search query or clicking "显示全部" reveals all milestones.
    fn release_picker_filtered(
        &self,
        cx: &gpui::App,
    ) -> (Vec<ProjectRelease>, Vec<ProjectRelease>, usize) {
        let (query, show_all, current_release_id) = match self.release_picker.as_ref() {
            Some(picker) => {
                let bound = self
                    .tasks
                    .iter()
                    .find(|t| t.id == picker.task_id)
                    .and_then(|t| t.release_id);
                (
                    picker.filter_input.read(cx).value().trim().to_lowercase(),
                    picker.show_all,
                    bound,
                )
            }
            None => (String::new(), false, None),
        };
        let today = CivilDate::today();
        let mut upcoming: Vec<ProjectRelease> = self
            .project_releases
            .iter()
            .filter(|r| !r.released)
            .filter(|r| query.is_empty() || r.version.to_lowercase().contains(&query))
            .cloned()
            .collect();
        // Order upcoming milestones with the same priority as `upcoming_release`:
        // on-or-after-today dated first, then overdue dated, then undated.
        upcoming.sort_by_key(|r| {
            let bucket = match r.release_date {
                Some(d) if d >= today => 0_u8,
                Some(_) => 1_u8,
                None => 2_u8,
            };
            (bucket, r.release_date, r.id)
        });

        let mut released: Vec<ProjectRelease> = self
            .project_releases
            .iter()
            .filter(|r| r.released)
            .filter(|r| query.is_empty() || r.version.to_lowercase().contains(&query))
            .cloned()
            .collect();
        released.sort_by(|a, b| {
            a.release_date
                .is_none()
                .cmp(&b.release_date.is_none())
                .then_with(|| b.release_date.cmp(&a.release_date))
                .then_with(|| b.id.cmp(&a.id))
        });

        if query.is_empty() && !show_all {
            let total_before = upcoming.len() + released.len();
            let mut compact_upcoming: Vec<ProjectRelease> =
                upcoming.iter().take(2).cloned().collect();
            if let Some(bound_id) = current_release_id
                && !compact_upcoming.iter().any(|r| r.id == bound_id)
                && let Some(bound_rel) = upcoming.iter().find(|r| r.id == bound_id)
            {
                compact_upcoming.push(bound_rel.clone());
            }
            let compact_released: Vec<ProjectRelease> = current_release_id
                .and_then(|bound_id| released.iter().find(|r| r.id == bound_id).cloned())
                .into_iter()
                .collect();
            let shown = compact_upcoming.len() + compact_released.len();
            let hidden = total_before.saturating_sub(shown);
            return (compact_upcoming, compact_released, hidden);
        }

        if query.is_empty() {
            released.truncate(20);
        }
        (upcoming, released, 0)
    }

    fn move_release_picker_selection(&mut self, delta: i32, cx: &mut Context<'_, Self>) {
        let (upcoming, released, _) = self.release_picker_filtered(cx);
        let total = upcoming.len() + released.len();
        if total == 0 {
            return;
        }
        if let Some(picker) = self.release_picker.as_mut() {
            let total_i64 = i64::try_from(total).unwrap_or(i64::MAX);
            let current = i64::try_from(picker.active_index.min(total - 1)).unwrap_or(0);
            let next = (current + i64::from(delta)).rem_euclid(total_i64);
            picker.active_index = usize::try_from(next).unwrap_or(0);
            cx.notify();
        }
    }

    fn submit_release_picker_filter(
        &mut self,
        task_id: TaskId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let (upcoming, released, _) = self.release_picker_filtered(cx);
        let all: Vec<ProjectRelease> = upcoming.into_iter().chain(released).collect();
        let active_index = self
            .release_picker
            .as_ref()
            .map_or(0, |picker| picker.active_index);
        if let Some(release) = all.get(active_index) {
            let currently_bound = self
                .tasks
                .iter()
                .find(|t| t.id == task_id)
                .is_some_and(|t| t.release_id == Some(release.id));
            let next_release = if currently_bound {
                None
            } else {
                Some(release.id)
            };
            self.assign_task_release(task_id, next_release, window, cx);
            return;
        }
        // No match: open inline create row prefilled with the typed query.
        let query = self
            .release_picker
            .as_ref()
            .map_or_else(String::new, |picker| {
                picker.filter_input.read(cx).value().trim().to_string()
            });
        self.begin_release_picker_create(&query, window, cx);
    }

    pub(crate) fn begin_release_picker_create(
        &mut self,
        prefill_version: &str,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(picker) = self.release_picker.as_mut() else {
            return;
        };
        picker.creating = true;
        picker.error = None;
        let input = picker.new_version_input.clone();
        let prefill = prefill_version.trim().to_string();
        if !prefill.is_empty() {
            input.update(cx, |ti, cx| ti.set_value(prefill, cx));
        }
        let handle = input.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        cx.notify();
    }

    pub(crate) fn assign_task_release(
        &mut self,
        task_id: TaskId,
        release_id: Option<ProjectReleaseId>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let label = if release_id.is_some() {
            "修改所属里程碑"
        } else {
            "取消关联里程碑"
        };
        let schedule = match release_id {
            Some(rid) => self
                .tasks
                .iter()
                .find(|t| t.id == task_id)
                .filter(|t| t.is_backlog())
                .map(|task| {
                    let scope = Self::scope_for_task(task);
                    let today = CivilDate::today();
                    let start_date = self.calendar.snap_near_reference(today, today, scope);
                    let release_date = self
                        .project_releases
                        .iter()
                        .find(|r| r.id == rid)
                        .and_then(|r| r.release_date);
                    let end_date = release_date
                        .filter(|&d| d >= start_date)
                        .unwrap_or_else(|| self.calendar.shift_workdays(start_date, 4, scope))
                        .max(start_date);
                    flux_core::TaskSchedule::Scheduled {
                        start_date,
                        end_date,
                    }
                }),
            None => self
                .tasks
                .iter()
                .find(|t| t.id == task_id)
                .filter(|t| t.status != flux_core::TaskStatus::Done)
                .map(|_| flux_core::TaskSchedule::Backlog),
        };
        self.queue_task_patch(
            task_id,
            TaskPatch {
                release_id: Some(release_id),
                schedule,
                ..TaskPatch::default()
            },
            label,
            cx,
        );
        self.close_release_picker(cx);
        window.focus(&self.focus_handle, cx);
    }

    #[allow(clippy::too_many_lines)]
    pub(crate) fn submit_release_picker_create(
        &mut self,
        task_id: TaskId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let Some((version, release_date, submitting)) =
            self.release_picker.as_ref().map(|picker| {
                (
                    picker.new_version_input.read(cx).value().trim().to_string(),
                    picker.new_release_date,
                    picker.submitting,
                )
            })
        else {
            return;
        };
        if submitting {
            return;
        }
        if version.is_empty() {
            if let Some(picker) = self.release_picker.as_mut() {
                picker.error = Some("里程碑名称不能为空".into());
            }
            cx.notify();
            return;
        }
        if let Some(picker) = self.release_picker.as_mut() {
            picker.submitting = true;
            picker.error = None;
        }
        let before_task = self.tasks.iter().find(|t| t.id == task_id).cloned();
        let project_repo = self.project_repo.clone();
        let focus = self.focus_handle.clone();
        let switch_epoch = self.project_switch_epoch;
        let window_handle = window.window_handle();
        let work_calendar = std::sync::Arc::clone(&self.calendar);
        self.enqueue_workspace_write(
            Some(project_id),
            move || {
                project_repo.create_release_and_bind_task(
                    project_id,
                    task_id,
                    &version,
                    release_date,
                    "",
                )
            },
            move |this, result, cx| {
                let same_project = this.selected_project_id == Some(project_id)
                    && this.project_switch_epoch == switch_epoch;
                match result {
                    Ok(created) => {
                        if same_project {
                            if let Some(mut updated_task) =
                                this.tasks.iter().find(|t| t.id == task_id).cloned()
                            {
                                updated_task.release_id = Some(created.id);
                                if updated_task.is_backlog() {
                                    let today = CivilDate::today();
                                    let earliest_started = updated_task
                                        .stages
                                        .iter()
                                        .filter(|s| !s.skipped)
                                        .filter_map(flux_core::TaskStage::started_date)
                                        .min();
                                    let default_start =
                                        earliest_started.map_or(today, |d| d.min(today));
                                    let default_end = created
                                        .release_date
                                        .filter(|&d| d >= default_start)
                                        .unwrap_or_else(|| {
                                            work_calendar
                                                .shift_workdays(
                                                    today,
                                                    4,
                                                    flux_core::WorkScope::task(project_id, task_id),
                                                )
                                                .max(default_start)
                                        });
                                    updated_task.schedule = flux_core::TaskSchedule::Scheduled {
                                        start_date: default_start,
                                        end_date: default_end,
                                    };
                                }
                                let after_task = updated_task.clone();
                                if let Some(before) = before_task {
                                    this.push_undo(
                                        "新建并绑定里程碑",
                                        crate::workspace::UndoOp::TaskSnapshot {
                                            before: Box::new(before),
                                            after: Box::new(after_task),
                                        },
                                    );
                                }
                                this.apply_task_update_and_adapt_timeline(updated_task);
                                this.sync_inspector_inputs(cx);
                            }
                            if this
                                .release_picker
                                .as_ref()
                                .is_some_and(|p| p.task_id == task_id)
                            {
                                this.close_release_picker(cx);
                                cx.spawn(async move |_, cx| {
                                    let _ = window_handle.update(cx, |_, window, cx| {
                                        window.focus(&focus, cx);
                                    });
                                })
                                .detach();
                            }
                        }
                        this.refresh_project_releases_for(project_id, cx);
                        this.reload_projects_async(cx);
                    }
                    Err(err) => {
                        if same_project
                            && let Some(picker) = this.release_picker.as_mut()
                            && picker.task_id == task_id
                        {
                            picker.submitting = false;
                            picker.error = Some(err.to_string());
                        }
                    }
                }
            },
            cx,
        );
        cx.notify();
    }
}

#[allow(clippy::too_many_lines)]
pub(crate) fn render_release_picker(
    view: &WorkspaceView,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> gpui::AnyElement {
    let Some(picker) = view.release_picker.as_ref() else {
        return div().into_any_element();
    };
    let task_id = picker.task_id;
    let anchor = picker.anchor;
    let creating = picker.creating;
    let submitting = picker.submitting;
    let filter_input = picker.filter_input.clone();
    let new_version_input = picker.new_version_input.clone();
    let new_release_date = picker.new_release_date;
    let error = picker.error.clone();
    let current_release_id = view
        .tasks
        .iter()
        .find(|t| t.id == task_id)
        .and_then(|t| t.release_id);
    let query = filter_input.read(cx).value().trim().to_string();
    let (upcoming, released, hidden_count) = view.release_picker_filtered(cx);
    let total_options = upcoming.len() + released.len();
    let active_index = if total_options == 0 {
        0
    } else {
        picker.active_index.min(total_options - 1)
    };

    let render_option_row =
        |idx: usize, release: &ProjectRelease, cx: &mut Context<'_, WorkspaceView>| {
            let release_id = release.id;
            let is_selected = current_release_id == Some(release_id);
            let is_active = !creating && idx == active_index;
            let short_date: SharedString = release
                .release_date
                .map_or_else(|| "待定".into(), |d| d.format_short().into());
            div()
                .id(("release-picker-opt", idx))
                .h(px(27.0))
                .px_2()
                .rounded(px(5.0))
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .cursor_pointer()
                .when(is_active, |el| el.bg(theme.surface_selected))
                .hover(move |s| s.bg(theme.surface_hover))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _event, window, cx| {
                        cx.stop_propagation();
                        let next_release = if is_selected { None } else { Some(release_id) };
                        this.assign_task_release(task_id, next_release, window, cx);
                    }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .truncate()
                                .text_size(theme.font_px(12.0))
                                .text_color(if release.released {
                                    theme.text_secondary
                                } else {
                                    theme.text_primary
                                })
                                .child(release.version.clone()),
                        )
                        .when(release.released, |el| {
                            el.child(
                                div()
                                    .text_size(theme.font_px(10.0))
                                    .text_color(theme.success)
                                    .child("✓"),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .text_size(theme.font_px(11.0))
                                .text_color(theme.text_muted)
                                .child(short_date),
                        )
                        .when(is_selected, |el| {
                            el.child(
                                div()
                                    .text_size(theme.font_px(11.0))
                                    .text_color(theme.accent_text)
                                    .child("✓"),
                            )
                        }),
                )
        };

    let mut list = div()
        .id("release-picker-list")
        .flex()
        .flex_col()
        .gap_0p5()
        .max_h(px(210.0))
        .overflow_y_scroll();

    if upcoming.is_empty() && released.is_empty() {
        list = list.child(
            div()
                .px_2()
                .py_2()
                .text_size(theme.font_px(11.5))
                .text_color(theme.text_muted)
                .child("无匹配里程碑，按回车或点击下方新建"),
        );
    } else {
        for (idx, release) in upcoming.iter().enumerate() {
            list = list.child(render_option_row(idx, release, cx));
        }
        if !released.is_empty() {
            list = list.child(
                div()
                    .px_2()
                    .pt_1p5()
                    .pb_0p5()
                    .text_size(theme.font_px(10.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text_muted)
                    .child("已上线"),
            );
            let offset = upcoming.len();
            for (i, release) in released.iter().enumerate() {
                list = list.child(render_option_row(offset + i, release, cx));
            }
        }
        if hidden_count > 0 {
            list = list.child(
                div()
                    .id("release-picker-show-all")
                    .h(px(24.0))
                    .px_2()
                    .rounded(px(5.0))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(theme.font_px(11.0))
                    .text_color(theme.text_muted)
                    .hover(move |s| s.bg(theme.surface_hover).text_color(theme.text_primary))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _event, _window, cx| {
                            cx.stop_propagation();
                            if let Some(picker) = this.release_picker.as_mut() {
                                picker.show_all = true;
                            }
                            cx.notify();
                        }),
                    )
                    .child(format!("显示其余 {hidden_count} 个里程碑…")),
            );
        }
    }

    let draft_date_label: SharedString =
        new_release_date.map_or_else(|| "待定".into(), |d| d.format_short().into());

    let create_area = if creating {
        div()
            .pt_1p5()
            .border_t_1()
            .border_color(theme.grid_line)
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(div().flex_1().min_w_0().child(new_version_input))
                    .child(
                        div()
                            .id("release-picker-draft-date")
                            .h(px(26.0))
                            .px_1p5()
                            .rounded(px(5.0))
                            .bg(theme.surface)
                            .border_1()
                            .border_color(theme.grid_line)
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .text_size(theme.font_px(11.0))
                            .text_color(theme.text_secondary)
                            .hover(move |s| s.bg(theme.surface_hover))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, event: &gpui::MouseDownEvent, _window, cx| {
                                    cx.stop_propagation();
                                    let pos = gpui::point(
                                        event.position.x - px(160.0),
                                        event.position.y + px(14.0),
                                    );
                                    this.open_release_picker_draft_date_picker(pos, cx);
                                }),
                            )
                            .child(draft_date_label),
                    ),
            )
            .when_some(error, |el, err| {
                el.child(
                    div()
                        .text_size(theme.font_px(10.5))
                        .text_color(theme.danger)
                        .child(err),
                )
            })
            .child(
                div().flex().items_center().justify_end().gap_1().child(
                    div()
                        .id("release-picker-create-confirm")
                        .h(px(22.0))
                        .px_2()
                        .rounded(px(4.0))
                        .bg(theme.accent_fill)
                        .flex()
                        .items_center()
                        .text_size(theme.font_px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.on_accent)
                        .when(submitting, |el| el.opacity(0.6).cursor_default())
                        .when(!submitting, |el| {
                            el.cursor_pointer().on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _event, window, cx| {
                                    cx.stop_propagation();
                                    this.submit_release_picker_create(task_id, window, cx);
                                }),
                            )
                        })
                        .child(if submitting {
                            "创建中…"
                        } else {
                            "创建并绑定"
                        }),
                ),
            )
    } else {
        let prefill = query;
        div()
            .pt_1()
            .border_t_1()
            .border_color(theme.grid_line)
            .flex()
            .flex_col()
            .gap_0p5()
            .child(
                div()
                    .id("release-picker-add-inline")
                    .h(px(26.0))
                    .px_2()
                    .rounded(px(5.0))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(theme.font_px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.accent_text)
                    .hover(move |s| s.bg(theme.surface_hover))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _event, window, cx| {
                            cx.stop_propagation();
                            this.begin_release_picker_create(&prefill, window, cx);
                        }),
                    )
                    .child("+ 新建里程碑…"),
            )
            .when(current_release_id.is_some(), |el| {
                el.child(
                    div()
                        .id("release-picker-clear")
                        .h(px(25.0))
                        .px_2()
                        .rounded(px(5.0))
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .text_size(theme.font_px(11.5))
                        .text_color(theme.text_muted)
                        .hover(move |s| s.bg(theme.surface_hover).text_color(theme.text_primary))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _event, window, cx| {
                                cx.stop_propagation();
                                this.assign_task_release(task_id, None, window, cx);
                            }),
                        )
                        .child("取消关联里程碑"),
                )
            })
    };

    let card = div()
        .w(px(228.0))
        .p_2()
        .rounded(px(10.0))
        .bg(theme.surface_elevated)
        .border_1()
        .border_color(theme.border)
        .shadow_lg()
        .flex()
        .flex_col()
        .gap_1p5()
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
        .child(filter_input)
        .child(list)
        .child(create_area);

    let open_upward = view.window_height() - f32::from(anchor.y) < 320.0;
    let anchor_corner = if open_upward {
        gpui::Anchor::BottomLeft
    } else {
        gpui::Anchor::TopLeft
    };
    deferred(
        anchored()
            .anchor(anchor_corner)
            .position(anchor)
            .snap_to_window_with_margin(px(8.0))
            .child(card),
    )
    .with_priority(5)
    .into_any_element()
}
