use flux_core::{MemberStatus, ProjectMember, TaskId, TaskPatch, TaskStatus};
use gpui::{
    Context, Entity, Focusable, FontWeight, MouseButton, Pixels, Point, Subscription, Window,
    anchored, deferred, div, prelude::*, px,
};

use crate::Theme;
use crate::text_input::{TextInput, TextInputEvent};
use crate::workspace::WorkspaceView;

/// Case-insensitive Unicode member name equality used across search, dedupe, and toggle flows.
fn member_name_eq(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Floating fuzzy-match assignee combobox shared by the table and inspector.
pub(crate) struct AssigneePickerState {
    pub(crate) task_id: TaskId,
    pub(crate) anchor: Point<Pixels>,
    pub(crate) input: Entity<TextInput>,
    pub(crate) active_index: usize,
    pub(crate) last_query: String,
    pub(crate) _subscriptions: Vec<Subscription>,
}

impl WorkspaceView {
    pub(crate) fn open_assignee_picker(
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
        self.dismiss_inspector_transient_state(cx);
        self.set_single_selected_task(Some(task_id));
        self.sync_inspector_inputs(cx);
        let return_focus = self.focus_handle.clone();
        let input = cx.new(|cx| {
            let mut input =
                TextInput::new("搜索或输入成员姓名…", cx).with_return_focus(return_focus);
            input.set_list_navigation(true);
            input
        });
        let subscription =
            cx.subscribe_in(
                &input,
                window,
                move |this, _, event, window, cx| match event {
                    TextInputEvent::Submit => this.submit_assignee_picker(task_id, window, cx),
                    TextInputEvent::Cancel => {
                        this.close_assignee_picker(cx);
                        window.focus(&this.focus_handle, cx);
                    }
                    TextInputEvent::MoveUp => this.move_assignee_picker_selection(task_id, -1, cx),
                    TextInputEvent::MoveDown => this.move_assignee_picker_selection(task_id, 1, cx),
                    _ => {}
                },
            );
        let observe_sub = cx.observe(&input, |this, input, cx| {
            let current_query = input.read(cx).value().trim().to_lowercase();
            if let Some(picker) = this.assignee_picker.as_mut()
                && picker.last_query != current_query
            {
                picker.last_query = current_query;
                picker.active_index = 0;
                cx.notify();
            }
        });
        let focus_handle = input.read(cx).focus_handle(cx);
        window.focus(&focus_handle, cx);
        self.bump_popover_gen();
        self.assignee_picker = Some(AssigneePickerState {
            task_id,
            anchor,
            input,
            active_index: 0,
            last_query: String::new(),
            _subscriptions: vec![subscription, observe_sub],
        });
        cx.notify();
    }

    pub(crate) fn close_assignee_picker(&mut self, cx: &mut Context<'_, Self>) {
        if self.assignee_picker.take().is_some() {
            cx.notify();
        }
    }

    fn picker_query(&self, cx: &gpui::App) -> String {
        self.assignee_picker
            .as_ref()
            .map_or_else(String::new, |picker| {
                picker.input.read(cx).value().trim().to_lowercase()
            })
    }

    pub(crate) fn picker_candidates(&self, cx: &gpui::App) -> Vec<ProjectMember> {
        let query = self.picker_query(cx);
        self.project_members
            .iter()
            .filter(|member| member.status == MemberStatus::Active)
            .filter(|member| query.is_empty() || member.name.to_lowercase().contains(&query))
            .cloned()
            .collect()
    }

    fn toggle_assignee_picker_member(
        &mut self,
        task_id: TaskId,
        name: &str,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(task) = self.tasks.iter().find(|task| task.id == task_id).cloned() else {
            return;
        };
        let mut assignees = task.assignees;
        if let Some(position) = assignees
            .iter()
            .position(|existing| member_name_eq(existing, name))
        {
            assignees.remove(position);
        } else {
            assignees.push(name.to_string());
        }
        if self.queue_task_patch(
            task_id,
            TaskPatch {
                assignees: Some(assignees),
                ..TaskPatch::default()
            },
            "修改负责人",
            cx,
        ) {
            if let Some(picker) = self.assignee_picker.as_ref() {
                let input = picker.input.clone();
                input.update(cx, |input, cx| input.set_value("", cx));
            }
            if let Some(picker) = self.assignee_picker.as_mut() {
                picker.active_index = 0;
            }
        }
        cx.notify();
    }

    fn move_assignee_picker_selection(
        &mut self,
        task_id: TaskId,
        delta: i32,
        cx: &mut Context<'_, Self>,
    ) {
        let _ = task_id;
        let candidate_count = self.picker_candidates(cx).len();
        let query = self.picker_query(cx);
        let has_add_row = !query.is_empty()
            && !self
                .project_members
                .iter()
                .any(|member| member_name_eq(&member.name, &query));
        let total = candidate_count + usize::from(has_add_row);
        if total == 0 {
            return;
        }
        if let Some(picker) = self.assignee_picker.as_mut() {
            let total_i64 = i64::try_from(total).unwrap_or(i64::MAX);
            let current = i64::try_from(picker.active_index.min(total - 1)).unwrap_or(0);
            let next = (current + i64::from(delta)).rem_euclid(total_i64);
            picker.active_index = usize::try_from(next).unwrap_or(0);
            cx.notify();
        }
    }

    fn submit_assignee_picker(
        &mut self,
        task_id: TaskId,
        _window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let query = self
            .assignee_picker
            .as_ref()
            .map_or_else(String::new, |picker| {
                picker.input.read(cx).value().trim().to_string()
            });
        let candidates = self.picker_candidates(cx);
        let active_index = self
            .assignee_picker
            .as_ref()
            .map_or(0, |picker| picker.active_index);
        if let Some(member) = candidates.get(active_index) {
            let name = member.name.clone();
            self.toggle_assignee_picker_member(task_id, &name, cx);
            return;
        }
        if !query.is_empty() {
            self.create_and_assign_picker_member(task_id, &query, cx);
        }
    }

    fn create_and_assign_picker_member(
        &mut self,
        task_id: TaskId,
        raw_name: &str,
        cx: &mut Context<'_, Self>,
    ) {
        let query = raw_name.trim();
        if query.is_empty() {
            return;
        }
        if let Some(existing) = self
            .project_members
            .iter()
            .find(|member| member_name_eq(&member.name, query))
        {
            if existing.status == MemberStatus::Departed {
                self.status_message = Some(format!("成员「{}」已离职，无法指派", existing.name));
                cx.notify();
                return;
            }
            let name = existing.name.clone();
            self.toggle_assignee_picker_member(task_id, &name, cx);
            return;
        }
        // No exact member match: create-and-assign in one patch (storage upserts the member).
        let Some(task) = self.tasks.iter().find(|task| task.id == task_id).cloned() else {
            self.assignee_picker = None;
            cx.notify();
            return;
        };
        let mut assignees = task.assignees;
        if !assignees
            .iter()
            .any(|existing| member_name_eq(existing, query))
        {
            assignees.push(query.to_string());
        }
        if self.queue_task_patch(
            task_id,
            TaskPatch {
                assignees: Some(assignees),
                ..TaskPatch::default()
            },
            "添加成员并指派",
            cx,
        ) {
            if let Some(picker) = self.assignee_picker.as_ref() {
                let input = picker.input.clone();
                input.update(cx, |input, cx| input.set_value("", cx));
            }
            if let Some(picker) = self.assignee_picker.as_mut() {
                picker.active_index = 0;
            }
        }
        cx.notify();
    }

    pub(crate) fn remove_picker_assignee(
        &mut self,
        task_id: TaskId,
        name: &str,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(task) = self.tasks.iter().find(|task| task.id == task_id).cloned() else {
            return;
        };
        let assignees: Vec<String> = task
            .assignees
            .into_iter()
            .filter(|existing| !member_name_eq(existing, name))
            .collect();
        self.queue_task_patch(
            task_id,
            TaskPatch {
                assignees: Some(assignees),
                ..TaskPatch::default()
            },
            "移除负责人",
            cx,
        );
    }
}

pub(crate) fn render_assignee_picker(
    view: &WorkspaceView,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> gpui::AnyElement {
    let Some(picker) = view.assignee_picker.as_ref() else {
        return div().into_any_element();
    };
    let task_id = picker.task_id;
    let anchor = picker.anchor;
    let active_index = picker.active_index;
    let input = picker.input.clone();
    let Some(task) = view.tasks.iter().find(|task| task.id == task_id) else {
        return div().into_any_element();
    };
    let assignees = task.assignees.clone();
    let task_done = task.status == TaskStatus::Done;
    let query = input.read(cx).value().trim().to_string();
    let query_lower = query.to_lowercase();
    let candidates: Vec<ProjectMember> = view
        .project_members
        .iter()
        .filter(|member| member.status == MemberStatus::Active)
        .filter(|member| {
            query_lower.is_empty() || member.name.to_lowercase().contains(&query_lower)
        })
        .cloned()
        .collect();
    let exact_member = view
        .project_members
        .iter()
        .any(|member| member_name_eq(&member.name, &query));
    let show_add_row = !query.is_empty() && !exact_member;
    let total_options = candidates.len() + usize::from(show_add_row);
    let active_index = if total_options == 0 {
        0
    } else {
        active_index.min(total_options - 1)
    };
    let departed_names: Vec<String> = view
        .project_members
        .iter()
        .filter(|member| member.status == MemberStatus::Departed)
        .map(|member| member.name.clone())
        .collect();
    let matched_departed = !query.is_empty()
        && departed_names
            .iter()
            .any(|name| member_name_eq(name, &query));

    let card = div()
        .w(px(268.0))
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
            cx.listener(|_this, _event, _window, cx| {
                cx.stop_propagation();
            }),
        )
        .on_mouse_down_out(cx.listener({
            let popover_gen = view.popover_gen;
            move |this, _event, window, cx| {
                this.schedule_popover_dismiss_on_outside_click(popover_gen, false, window, cx);
            }
        }))
        .child(input)
        .when(!assignees.is_empty(), |el| {
            el.child(render_assignee_chips(
                &assignees,
                &departed_names,
                task_done,
                task_id,
                theme,
                cx,
            ))
        })
        .child(render_assignee_candidates(
            AssigneeCandidatesProps {
                candidates: &candidates,
                assignees: &assignees,
                active_index,
                show_add_row,
                matched_departed,
                query: &query,
                task_id,
            },
            theme,
            cx,
        ));

    deferred(
        anchored()
            .position(anchor)
            .snap_to_window_with_margin(px(8.0))
            .child(card),
    )
    .with_priority(2)
    .into_any_element()
}

fn render_assignee_chips(
    assignees: &[String],
    departed_names: &[String],
    task_done: bool,
    task_id: TaskId,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> gpui::Div {
    div()
        .flex()
        .flex_wrap()
        .gap_1()
        .children(assignees.iter().cloned().map(|name| {
            let is_departed = !task_done
                && departed_names
                    .iter()
                    .any(|departed| member_name_eq(departed, &name));
            let remove_name = name.clone();
            div()
                .h(px(22.0))
                .px_1p5()
                .rounded(px(4.0))
                .bg(theme.surface_selected)
                .flex()
                .items_center()
                .gap_1()
                .text_size(theme.font_px(11.0))
                .text_color(theme.text_primary)
                .child(name)
                .when(is_departed, |el| {
                    el.child(
                        div()
                            .text_size(theme.font_px(10.0))
                            .text_color(theme.text_muted)
                            .child("离职"),
                    )
                })
                .child(
                    div()
                        .size(px(20.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.0))
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.surface_hover))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _event, _window, cx| {
                                cx.stop_propagation();
                                this.remove_picker_assignee(task_id, &remove_name, cx);
                            }),
                        )
                        .child("×"),
                )
        }))
}

#[derive(Clone, Copy)]
struct AssigneeCandidatesProps<'a> {
    candidates: &'a [ProjectMember],
    assignees: &'a [String],
    active_index: usize,
    show_add_row: bool,
    matched_departed: bool,
    query: &'a str,
    task_id: TaskId,
}

fn render_assignee_candidates(
    props: AssigneeCandidatesProps<'_>,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> gpui::Stateful<gpui::Div> {
    let AssigneeCandidatesProps {
        candidates,
        assignees,
        active_index,
        show_add_row,
        matched_departed,
        query,
        task_id,
    } = props;
    let empty_hint = if matched_departed {
        "该成员已离职，无法指派"
    } else {
        "暂无匹配的在职成员"
    };
    div()
        .id("assignee-candidates")
        .flex()
        .flex_col()
        .gap_0p5()
        .max_h(px(220.0))
        .overflow_y_scroll()
        .when(candidates.is_empty() && !show_add_row, |el| {
            el.child(
                div()
                    .px_1()
                    .py_2()
                    .text_size(theme.font_px(11.0))
                    .text_color(theme.text_muted)
                    .child(empty_hint),
            )
        })
        .children(candidates.iter().enumerate().map(|(index, member)| {
            let is_assigned = assignees
                .iter()
                .any(|name| member_name_eq(name, &member.name));
            let is_active = index == active_index;
            let member_name = member.name.clone();
            div()
                .id(("assignee-option", index))
                .h(px(28.0))
                .px_2()
                .rounded(px(5.0))
                .flex()
                .items_center()
                .justify_between()
                .cursor_pointer()
                .when(is_active, |el| el.bg(theme.surface_selected))
                .hover(move |s| s.bg(theme.surface_hover))
                .text_size(theme.font_px(12.0))
                .text_color(theme.text_primary)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _event, _window, cx| {
                        cx.stop_propagation();
                        this.toggle_assignee_picker_member(task_id, &member_name, cx);
                    }),
                )
                .child(member.name.clone())
                .when(is_assigned, |el| {
                    el.child(
                        div()
                            .text_size(theme.font_px(11.0))
                            .text_color(theme.accent_text)
                            .child("✓"),
                    )
                })
        }))
        .when(show_add_row, |el| {
            let active_add = active_index >= candidates.len();
            let add_name = query.to_string();
            let click_name = add_name.clone();
            el.child(
                div()
                    .id("assignee-add-new")
                    .h(px(30.0))
                    .px_2()
                    .rounded(px(5.0))
                    .flex()
                    .items_center()
                    .gap_1()
                    .cursor_pointer()
                    .when(active_add, |el| el.bg(theme.surface_selected))
                    .hover(move |s| s.bg(theme.surface_hover))
                    .text_size(theme.font_px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.accent_text)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _event, _window, cx| {
                            cx.stop_propagation();
                            this.create_and_assign_picker_member(task_id, &click_name, cx);
                        }),
                    )
                    .child(format!("＋ 添加「{add_name}」到项目成员并指派")),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::member_name_eq;

    #[test]
    fn member_name_eq_handles_unicode_case_folding() {
        assert!(member_name_eq("Alice", "alice"));
        assert!(member_name_eq("Élodie", "élodie"));
        assert!(member_name_eq("ÜBER", "über"));
        assert!(!member_name_eq("Alice", "Alicia"));
    }
}
