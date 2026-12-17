use super::date_picker::render_stage_editor_date_field;
use super::table::stage_menu_item;
use crate::Theme;
use crate::workspace::{
    ConfirmDialog, DuplicateTaskPrompt, StageAdjustPrompt, StageEditState, StageEditorDateField,
    StageWaitEditState, WaitReasonPrompt, WorkspaceView,
};
use flux_core::{CivilDate, ProjectId, StageState, Task, WorkCalendar, WorkScope};
use gpui::{
    Context, Div, FontWeight, Hsla, IntoElement, MouseButton, SharedString, Stateful, anchored,
    deferred, div, prelude::*, px,
};

pub(super) fn render_status_banner(
    message: String,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    div()
        .px_3()
        .py_1()
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .bg(theme.danger.opacity(0.08))
        .border_b_1()
        .border_color(theme.danger.opacity(0.28))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(theme.font_px(12.0))
                .text_color(theme.danger)
                .child(message),
        )
        .child(
            div()
                .id("status-banner-dismiss")
                .size(px(24.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.0))
                .text_size(theme.font_px(13.0))
                .text_color(theme.danger)
                .cursor_pointer()
                .hover(move |s| s.bg(theme.surface_hover))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _event, _window, cx| {
                        cx.stop_propagation();
                        this.status_message = None;
                        cx.notify();
                    }),
                )
                .child("×"),
        )
}

#[allow(clippy::too_many_lines)]
pub(super) fn render_stage_adjust_prompt(
    view: &WorkspaceView,
    prompt: &StageAdjustPrompt,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> impl IntoElement {
    let task = view.tasks.iter().find(|task| task.id == prompt.task_id);
    let task_id = prompt.task_id;
    let raw_id = u64::try_from(task_id.as_i64()).unwrap_or(0);
    let current = task.and_then(Task::current_stage);
    let current_summary: SharedString = task.map_or_else(
        || "未找到任务".into(),
        |task| format!("当前：{}", task.stage_display_label()).into(),
    );

    let mut rows: Vec<Stateful<Div>> = Vec::new();
    let mut row_index: usize = 0;

    if let Some(task) = task {
        let current_order = current.map(|stage| stage.sort_order);
        let mut rollback_targets: Vec<&flux_core::TaskStage> = task
            .stages
            .iter()
            .filter(|stage| {
                let is_rollbackable = matches!(
                    stage.state(),
                    StageState::Done | StageState::Skipped | StageState::InProgress
                );
                if !is_rollbackable {
                    return false;
                }
                match current_order {
                    Some(order) => stage.sort_order < order,
                    None => true,
                }
            })
            .collect();
        rollback_targets.sort_by_key(|stage| std::cmp::Reverse(stage.sort_order));
        for target in rollback_targets {
            let target_id = target.id;
            let target_color: Hsla = theme.stage_pair(target.stage_key).text;
            let item_id = raw_id
                .saturating_mul(100)
                .saturating_add(u64::try_from(row_index).unwrap_or(0));
            row_index = row_index.saturating_add(1);
            rows.push(
                stage_menu_item(
                    "stage-adjust-rollback",
                    item_id,
                    format!("回退到{}", target.stage_key.label()).into(),
                    target_color,
                    theme,
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _event, window, cx| {
                        cx.stop_propagation();
                        this.request_rollback_to_task_stage(task_id, target_id, window, cx);
                    }),
                ),
            );
        }

        if let Some(current) = current
            && matches!(
                current.state(),
                StageState::InProgress | StageState::Waiting
            )
        {
            let stage_id = current.id;
            let stage_color: Hsla = theme.stage_pair(current.stage_key).text;
            rows.push(
                stage_menu_item(
                    "stage-adjust-reset",
                    raw_id,
                    format!("重置{}为未开始", current.stage_key.label()).into(),
                    stage_color,
                    theme,
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _event, window, cx| {
                        cx.stop_propagation();
                        this.request_reset_task_stage(task_id, stage_id, window, cx);
                    }),
                ),
            );
        }
    }

    let mut content = div()
        .px_1()
        .text_size(theme.font_px(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.text_muted)
        .child(current_summary);
    if rows.is_empty() {
        content = content.child(
            div()
                .pt_2()
                .text_size(theme.font_px(12.0))
                .text_color(theme.text_muted)
                .child("暂无可回退或重置的状态"),
        );
    }

    deferred(
        anchored()
            .position(prompt.position)
            .snap_to_window_with_margin(px(8.0))
            .child(
                div()
                    .w(px(204.0))
                    .p_2()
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
                        cx.listener(|_this, _event, _window, cx| {
                            cx.stop_propagation();
                        }),
                    )
                    .child(content)
                    .children(rows),
            ),
    )
    .with_priority(2)
}

#[allow(clippy::too_many_lines)]
pub(super) fn render_wait_reason_prompt(
    view: &WorkspaceView,
    prompt: &WaitReasonPrompt,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> impl IntoElement {
    let task = view.tasks.iter().find(|task| task.id == prompt.task_id);
    let next_label = task
        .and_then(|task| {
            task.stages
                .iter()
                .find(|stage| stage.id == prompt.next_stage_id)
                .map(|stage| stage.stage_key.label())
        })
        .unwrap_or("下一阶段");

    deferred(
        anchored()
            .position(prompt.position)
            .snap_to_window_with_margin(px(8.0))
            .child(
                div()
                    .w(px(270.0))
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
                        cx.listener(|_this, _event, _window, cx| {
                            cx.stop_propagation();
                        }),
                    )
                    .child(
                        div()
                            .text_size(theme.font_px(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text_muted)
                            .child(format!("等待「{next_label}」开始的原因")),
                    )
                    .child(prompt.input.clone())
                    .child(
                        div()
                            .text_size(theme.font_px(11.0))
                            .text_color(theme.text_muted)
                            .child("可选，用一句话说明等待原因"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .child(
                                div()
                                    .id("wait-prompt-cancel-btn")
                                    .h(px(26.0))
                                    .px_2p5()
                                    .flex()
                                    .items_center()
                                    .rounded(px(6.0))
                                    .border_1()
                                    .border_color(theme.border)
                                    .text_size(theme.font_px(12.0))
                                    .text_color(theme.text_secondary)
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(theme.surface_hover))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _event, _window, cx| {
                                            cx.stop_propagation();
                                            this.cancel_wait_reason_prompt(cx);
                                        }),
                                    )
                                    .child("取消"),
                            )
                            .child(
                                div()
                                    .id("wait-prompt-confirm-btn")
                                    .h(px(26.0))
                                    .px_2p5()
                                    .flex()
                                    .items_center()
                                    .rounded(px(6.0))
                                    .bg(theme.accent_fill)
                                    .text_size(theme.font_px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.on_accent)
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(theme.accent_fill_hover))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _event, _window, cx| {
                                            cx.stop_propagation();
                                            this.confirm_wait_reason(cx);
                                        }),
                                    )
                                    .child("确认等待"),
                            ),
                    ),
            ),
    )
    .with_priority(2)
}

#[allow(clippy::too_many_lines)]
pub(crate) fn render_confirm_dialog(
    dialog: &ConfirmDialog,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> impl IntoElement {
    let title = dialog.title.clone();
    let message = dialog.message.clone();
    let confirm_label = dialog.confirm_label.clone();
    deferred(
        div()
            .absolute()
            .inset_0()
            .bg(gpui::black().opacity(0.32))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _event, _window, cx| {
                    cx.stop_propagation();
                    this.cancel_confirm_dialog(cx);
                }),
            )
            .child(
                div()
                    .w(px(380.0))
                    .p_5()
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
                        cx.listener(|_this, _event, _window, cx| {
                            cx.stop_propagation();
                        }),
                    )
                    .child(
                        div()
                            .text_size(theme.font_px(15.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text_primary)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(theme.font_px(13.0))
                            .text_color(theme.text_secondary)
                            .child(message),
                    )
                    .child(
                        div()
                            .pt_1()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .child(
                                div()
                                    .id("confirm-cancel-btn")
                                    .h(px(28.0))
                                    .px_3()
                                    .flex()
                                    .items_center()
                                    .rounded(px(7.0))
                                    .border_1()
                                    .border_color(theme.border)
                                    .text_size(theme.font_px(13.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.text_primary)
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(theme.surface_hover))
                                    .active(move |s| s.bg(theme.surface_active))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _event, _window, cx| {
                                            cx.stop_propagation();
                                            this.cancel_confirm_dialog(cx);
                                        }),
                                    )
                                    .child("取消"),
                            )
                            .child(
                                div()
                                    .id("confirm-accept-btn")
                                    .h(px(28.0))
                                    .px_3()
                                    .flex()
                                    .items_center()
                                    .rounded(px(7.0))
                                    .bg(theme.danger)
                                    .text_size(theme.font_px(13.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.on_accent)
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(theme.danger.opacity(0.86)))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _event, _window, cx| {
                                            cx.stop_propagation();
                                            this.accept_confirm_dialog(cx);
                                        }),
                                    )
                                    .child(confirm_label),
                            ),
                    ),
            ),
    )
    .with_priority(10)
}

#[allow(clippy::too_many_lines)]
pub(super) fn render_stage_editor(
    editor: &StageEditState,
    calendar: &WorkCalendar,
    project_id: ProjectId,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> impl IntoElement {
    let field =
        |label: &'static str, input: gpui::Entity<crate::text_input::TextInput>, theme: Theme| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_size(theme.font_px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_muted)
                        .child(label),
                )
                .child(input)
        };

    deferred(
        div()
            .absolute()
            .inset_0()
            .bg(gpui::black().opacity(0.32))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _event, _window, cx| {
                    cx.stop_propagation();
                    this.submit_stage_editor(cx);
                }),
            )
            .child(
                div()
                    .w(px(360.0))
                    .p_5()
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
                        cx.listener(|_this, _event, _window, cx| {
                            cx.stop_propagation();
                        }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_size(theme.font_px(15.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.text_primary)
                                    .child(format!("编辑「{}」阶段", editor.stage_label)),
                            )
                            .child(
                                div()
                                    .text_size(theme.font_px(11.0))
                                    .text_color(theme.text_muted)
                                    .child("可指定该阶段负责人，或调整起止日期、等待与备注"),
                            ),
                    )
                    .child(render_stage_editor_assignees_section(editor, theme, cx))
                    .child(render_stage_editor_date_field(
                        editor,
                        StageEditorDateField::Start,
                        "开始日期",
                        "选择开始日期",
                        theme,
                        cx,
                    ))
                    .child(render_stage_editor_date_field(
                        editor,
                        StageEditorDateField::End,
                        "结束日期",
                        "未结束（进行中）",
                        theme,
                        cx,
                    ))
                    .when_some(editor.ready_date, |el, ready_date| {
                        el.child(render_stage_editor_wait_section(
                            editor, ready_date, calendar, project_id, theme,
                        ))
                    })
                    .child(field("备注", editor.note_input.clone(), theme))
                    .when_some(editor.error.clone(), |el, error| {
                        el.child(
                            div()
                                .px_2p5()
                                .py_1p5()
                                .rounded(px(6.0))
                                .bg(theme.danger.opacity(0.12))
                                .text_size(theme.font_px(12.0))
                                .text_color(theme.danger)
                                .child(error),
                        )
                    })
                    .child(
                        div()
                            .pt_1()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .id("stage-editor-delete-btn")
                                    .h(px(28.0))
                                    .px_3()
                                    .flex()
                                    .items_center()
                                    .rounded(px(7.0))
                                    .border_1()
                                    .border_color(theme.danger.opacity(0.45))
                                    .text_size(theme.font_px(13.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.danger)
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(theme.danger.opacity(0.1)))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _event, window, cx| {
                                            cx.stop_propagation();
                                            this.request_delete_stage_from_editor(window, cx);
                                        }),
                                    )
                                    .child("删除阶段"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id("stage-editor-cancel-btn")
                                            .h(px(28.0))
                                            .px_3()
                                            .flex()
                                            .items_center()
                                            .rounded(px(7.0))
                                            .border_1()
                                            .border_color(theme.border)
                                            .text_size(theme.font_px(13.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme.text_primary)
                                            .cursor_pointer()
                                            .hover(move |s| s.bg(theme.surface_hover))
                                            .active(move |s| s.bg(theme.surface_active))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _event, _window, cx| {
                                                    cx.stop_propagation();
                                                    this.close_stage_editor(cx);
                                                }),
                                            )
                                            .child("取消"),
                                    )
                                    .child(
                                        div()
                                            .id("stage-editor-save-btn")
                                            .h(px(28.0))
                                            .px_3()
                                            .flex()
                                            .items_center()
                                            .rounded(px(7.0))
                                            .bg(theme.accent_fill)
                                            .text_size(theme.font_px(13.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme.on_accent)
                                            .cursor_pointer()
                                            .hover(move |s| s.bg(theme.accent_fill_hover))
                                            .active(move |s| s.bg(theme.accent_fill_active))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _event, _window, cx| {
                                                    cx.stop_propagation();
                                                    this.submit_stage_editor(cx);
                                                }),
                                            )
                                            .child("保存"),
                                    ),
                            ),
                    ),
            ),
    )
    .with_priority(4)
}

#[allow(clippy::too_many_lines)]
pub(super) fn render_stage_editor_assignees_section(
    editor: &StageEditState,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let selected_assignees = flux_core::parse_assignees(editor.assignees_input.read(cx).value());
    let has_chips = !editor.task_assignees.is_empty();

    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(theme.font_px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_muted)
                        .child("阶段负责人（选填）"),
                )
                .when(!selected_assignees.is_empty(), |el| {
                    el.child(
                        div()
                            .id("stage-editor-clear-assignees")
                            .text_size(theme.font_px(11.0))
                            .text_color(theme.text_muted)
                            .cursor_pointer()
                            .hover(move |s| s.text_color(theme.text_primary))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _event, _window, cx| {
                                    cx.stop_propagation();
                                    if let Some(ed) = this.stage_editor() {
                                        let input = ed.assignees_input.clone();
                                        input.update(cx, |ti, cx| ti.set_value("", cx));
                                        cx.notify();
                                    }
                                }),
                            )
                            .child("清空"),
                    )
                }),
        )
        .child(editor.assignees_input.clone())
        .when(has_chips, |el| {
            el.child(
                div()
                    .pt_0p5()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .text_size(theme.font_px(10.5))
                            .text_color(theme.text_muted)
                            .child("快捷选择:"),
                    )
                    .children(editor.task_assignees.iter().enumerate().map(|(idx, name)| {
                        let is_picked = selected_assignees
                            .iter()
                            .any(|existing| existing.eq_ignore_ascii_case(name));
                        let name_owned = name.clone();
                        div()
                            .id(("stage-assignee-chip", idx))
                            .px_2()
                            .py_0p5()
                            .rounded_full()
                            .border_1()
                            .border_color(if is_picked {
                                theme.accent.opacity(0.6)
                            } else {
                                theme.border
                            })
                            .bg(if is_picked {
                                theme.accent.opacity(0.14)
                            } else {
                                theme.surface
                            })
                            .text_size(theme.font_px(11.0))
                            .font_weight(if is_picked {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if is_picked {
                                theme.accent
                            } else {
                                theme.text_secondary
                            })
                            .cursor_pointer()
                            .hover(move |s| {
                                s.bg(if is_picked {
                                    theme.accent.opacity(0.22)
                                } else {
                                    theme.surface_hover
                                })
                            })
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _event, _window, cx| {
                                    cx.stop_propagation();
                                    this.toggle_stage_editor_assignee(name_owned.clone(), cx);
                                }),
                            )
                            .child(name.clone())
                    })),
            )
        })
}

pub(super) fn render_stage_editor_wait_section(
    editor: &StageEditState,
    ready_date: CivilDate,
    calendar: &WorkCalendar,
    project_id: ProjectId,
    theme: Theme,
) -> Div {
    let today = CivilDate::today();
    let scope = WorkScope::task(project_id, editor.task_id);
    let wait_days = match editor.start_date {
        Some(started) => {
            calendar.workdays_inclusive(ready_date.add_days(1), started.add_days(-1), scope)
        }
        None => calendar.workdays_inclusive(ready_date.add_days(1), today, scope),
    };
    let status = if editor.start_date.is_some() {
        if wait_days > 0 {
            format!("已结束 · 等待 {wait_days} 个工作日")
        } else {
            "休息间隔 · 无工作日等待".to_string()
        }
    } else if wait_days > 0 {
        format!("等待中 · 已等待 {wait_days} 个工作日")
    } else {
        "休息间隔 · 无工作日等待".to_string()
    };
    div()
        .pt_2()
        .border_t_1()
        .border_color(theme.grid_line)
        .flex()
        .flex_col()
        .gap_1p5()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_size(theme.font_px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_muted)
                        .child("等待信息"),
                )
                .child(
                    div()
                        .text_size(theme.font_px(11.0))
                        .text_color(theme.text_secondary)
                        .child(status),
                ),
        )
        .child(
            div()
                .text_size(theme.font_px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child("等待原因"),
        )
        .child(editor.wait_input.clone())
        .child(
            div()
                .text_size(theme.font_px(11.0))
                .text_color(theme.text_muted)
                .child("可选，用一句话说明等待原因"),
        )
}

#[allow(clippy::too_many_lines)]
pub(super) fn render_stage_wait_editor(
    editor: &StageWaitEditState,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> impl IntoElement {
    let today = CivilDate::today();
    let wait_start = editor.ready_date.add_days(1);
    let range_text = match editor.started_date {
        Some(started) => {
            if editor.wait_days > 0 {
                format!(
                    "{} ~ {} · {} 天",
                    wait_start.format_iso(),
                    started.add_days(-1).format_iso(),
                    editor.wait_days
                )
            } else {
                format!(
                    "{} 结束，{} 开始 · 无工作日等待（仅跨越非工作日）",
                    editor.ready_date.format_iso(),
                    started.format_iso()
                )
            }
        }
        None => {
            if editor.wait_days > 0 {
                format!(
                    "{} ~ {} · 已等待 {} 个工作日",
                    wait_start.format_iso(),
                    today.format_iso(),
                    editor.wait_days
                )
            } else {
                format!(
                    "{} 就绪 · 等待中（仅跨越非工作日）",
                    editor.ready_date.format_iso()
                )
            }
        }
    };

    let body = div()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .text_size(theme.font_px(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_primary)
                        .child("编辑等待信息"),
                )
                .child(
                    div()
                        .text_size(theme.font_px(11.0))
                        .text_color(theme.text_muted)
                        .child(format!("阶段：{}", editor.stage_label)),
                ),
        )
        .child(
            div()
                .px_2p5()
                .py_2()
                .rounded(px(8.0))
                .bg(theme.background)
                .border_1()
                .border_color(theme.grid_line)
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .text_size(theme.font_px(11.0))
                        .text_color(theme.text_muted)
                        .child("等待区间"),
                )
                .child(
                    div()
                        .text_size(theme.font_px(13.0))
                        .text_color(theme.text_primary)
                        .child(range_text),
                ),
        )
        .child(
            div()
                .text_size(theme.font_px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child("等待原因"),
        )
        .child(editor.input.clone())
        .child(
            div()
                .text_size(theme.font_px(11.0))
                .text_color(theme.text_muted)
                .child("可选，用一句话说明等待原因"),
        )
        .child(
            div()
                .pt_1()
                .flex()
                .items_center()
                .justify_end()
                .gap_2()
                .child(
                    div()
                        .id("wait-editor-cancel-btn")
                        .h(px(28.0))
                        .px_3()
                        .flex()
                        .items_center()
                        .rounded(px(7.0))
                        .border_1()
                        .border_color(theme.border)
                        .text_size(theme.font_px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_primary)
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.surface_hover))
                        .active(move |s| s.bg(theme.surface_active))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _event, _window, cx| {
                                cx.stop_propagation();
                                this.close_stage_wait_editor(cx);
                            }),
                        )
                        .child("取消"),
                )
                .child(
                    div()
                        .id("wait-editor-save-btn")
                        .h(px(28.0))
                        .px_3()
                        .flex()
                        .items_center()
                        .rounded(px(7.0))
                        .bg(theme.accent_fill)
                        .text_size(theme.font_px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.on_accent)
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.accent_fill_hover))
                        .active(move |s| s.bg(theme.accent_fill_active))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _event, _window, cx| {
                                cx.stop_propagation();
                                this.submit_stage_wait_editor(cx);
                            }),
                        )
                        .child("保存"),
                ),
        );

    deferred(
        div()
            .absolute()
            .inset_0()
            .bg(gpui::black().opacity(0.32))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _event, _window, cx| {
                    cx.stop_propagation();
                    this.submit_stage_wait_editor(cx);
                }),
            )
            .child(
                div()
                    .w(px(360.0))
                    .p_5()
                    .rounded(px(12.0))
                    .bg(theme.surface_elevated)
                    .border_1()
                    .border_color(theme.border)
                    .shadow_lg()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_this, _event, _window, cx| {
                            cx.stop_propagation();
                        }),
                    )
                    .child(body),
            ),
    )
    .with_priority(4)
}

#[allow(clippy::too_many_lines)]
pub(super) fn render_duplicate_task_dialog(
    prompt: &DuplicateTaskPrompt,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> impl IntoElement {
    let title = prompt.existing_title.clone();

    deferred(
        div()
            .absolute()
            .inset_0()
            .bg(gpui::black().opacity(0.32))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _event, _window, cx| {
                    cx.stop_propagation();
                    this.cancel_duplicate_and_locate(cx);
                }),
            )
            .child(
                div()
                    .w(px(360.0))
                    .p_5()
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
                        cx.listener(|_this, _event, _window, cx| {
                            cx.stop_propagation();
                        }),
                    )
                    .child(
                        div()
                            .text_size(theme.font_px(15.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text_primary)
                            .child("发现同名任务"),
                    )
                    .child(
                        div()
                            .text_size(theme.font_px(13.0))
                            .text_color(theme.text_secondary)
                            .child(format!(
                                "当前项目中已存在名为「{title}」的任务，是否继续添加？点击取消将自动定位到已有任务。"
                            )),
                    )
                    .child(
                        div()
                            .pt_2()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .child(
                                div()
                                    .id("duplicate-cancel-locate-btn")
                                    .h(px(28.0))
                                    .px_3()
                                    .flex()
                                    .items_center()
                                    .rounded(px(7.0))
                                    .border_1()
                                    .border_color(theme.border)
                                    .text_size(theme.font_px(13.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.text_primary)
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(theme.surface_hover))
                                    .active(move |s| s.bg(theme.surface_active))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _event, _window, cx| {
                                            cx.stop_propagation();
                                            this.cancel_duplicate_and_locate(cx);
                                        }),
                                    )
                                    .child("取消并定位"),
                            )
                            .child(
                                div()
                                    .id("duplicate-continue-btn")
                                    .h(px(28.0))
                                    .px_3()
                                    .flex()
                                    .items_center()
                                    .rounded(px(7.0))
                                    .bg(theme.accent_fill)
                                    .text_size(theme.font_px(13.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.on_accent)
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(theme.accent_fill_hover))
                                    .active(move |s| s.bg(theme.accent_fill_active))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _event, _window, cx| {
                                            cx.stop_propagation();
                                            this.confirm_duplicate_task(cx);
                                        }),
                                    )
                                    .child("继续添加"),
                            ),
                    ),
            ),
    )
    .with_priority(4)
}
