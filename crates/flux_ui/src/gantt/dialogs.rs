use super::date_picker::render_stage_editor_date_field;
use crate::Theme;
use crate::workspace::{
    ConfirmButton, ConfirmDialog, DuplicateTaskPrompt, StageEditState, StageEditorDateField,
    StageWaitEditState, WorkspaceView,
};
use flux_core::{CivilDate, ProjectId, WorkCalendar, WorkScope};
use gpui::{
    BoxShadow, Context, Div, FontWeight, IntoElement, MouseButton, deferred, div, point,
    prelude::*, px,
};

fn focus_ring(theme: Theme) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: theme.accent.opacity(0.38),
        offset: point(px(0.0), px(0.0)),
        blur_radius: px(0.0),
        spread_radius: px(1.5),
        inset: false,
    }]
}

#[allow(clippy::too_many_lines)]
pub(crate) fn render_confirm_dialog(
    dialog: &ConfirmDialog,
    focus: ConfirmButton,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> impl IntoElement {
    let title = dialog.title.clone();
    let message = dialog.message.clone();
    let confirm_label = dialog.confirm_label.clone();
    let destructive = dialog.destructive;
    let primary_bg = if destructive {
        theme.danger_fill
    } else {
        theme.accent_fill
    };
    let primary_hover = if destructive {
        theme.danger_fill.opacity(0.90)
    } else {
        theme.accent_fill_hover
    };
    let primary_active = if destructive {
        theme.danger_fill.opacity(0.82)
    } else {
        theme.accent_fill_active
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
                cx.listener(|this, _event, window, cx| {
                    cx.stop_propagation();
                    this.cancel_confirm_dialog(cx);
                    window.focus(&this.focus_handle, cx);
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
                                    .border_color(if focus == ConfirmButton::Cancel {
                                        theme.accent
                                    } else {
                                        theme.border
                                    })
                                    .text_size(theme.font_px(13.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.text_primary)
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(theme.surface_hover))
                                    .active(move |s| s.bg(theme.surface_active))
                                    .when(focus == ConfirmButton::Cancel, |el| {
                                        el.shadow(focus_ring(theme))
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _event, window, cx| {
                                            cx.stop_propagation();
                                            this.cancel_confirm_dialog(cx);
                                            window.focus(&this.focus_handle, cx);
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
                                    .bg(primary_bg)
                                    .text_size(theme.font_px(13.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.on_accent)
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(primary_hover))
                                    .active(move |s| s.bg(primary_active))
                                    .when(focus == ConfirmButton::Confirm, |el| {
                                        el.shadow(focus_ring(theme))
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _event, window, cx| {
                                            cx.stop_propagation();
                                            this.accept_confirm_dialog(cx);
                                            window.focus(&this.focus_handle, cx);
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
    window_height: f32,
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
                cx.listener(|this, _event, window, cx| {
                    cx.stop_propagation();
                    let is_dirty = this.stage_editor().is_some_and(|ed| {
                        let stage = this
                            .tasks
                            .iter()
                            .find(|t| t.id == ed.task_id)
                            .and_then(|t| t.stages.iter().find(|s| s.id == ed.stage_id));
                        stage.is_some_and(|s| {
                            ed.start_date != s.started_date()
                                || ed.end_date != s.completed_date()
                                || ed.wait_input.read(cx).value().trim()
                                    != ed.initial_wait_text.trim()
                                || ed.note_input.read(cx).value().trim()
                                    != s.note.as_deref().unwrap_or("").trim()
                                || ed.assignees_input.read(cx).value().trim()
                                    != flux_core::format_assignees(&s.assignees).trim()
                        })
                    });
                    if is_dirty {
                        return;
                    }
                    this.close_stage_editor(cx);
                    window.focus(&this.focus_handle, cx);
                }),
            )
            .child(
                div()
                    .w(px(360.0))
                    .max_h(px((window_height - 64.0).clamp(320.0, 640.0)))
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
                            .flex_shrink_0()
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
                    .child(
                        div()
                            .id("stage-editor-scroll-body")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap_3()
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
                                        .bg(theme.surface)
                                        .border_1()
                                        .border_color(theme.danger_text.opacity(0.45))
                                        .text_size(theme.font_px(12.0))
                                        .text_color(theme.danger_text)
                                        .child(error),
                                )
                            }),
                    )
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
                                    .text_color(theme.danger_text)
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(theme.danger.opacity(0.1)))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _event, window, cx| {
                                            cx.stop_propagation();
                                            this.request_delete_stage_from_editor(window, cx);
                                        }),
                                    )
                                    .child("跳过阶段"),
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
                                                cx.listener(|this, _event, window, cx| {
                                                    cx.stop_propagation();
                                                    this.close_stage_editor(cx);
                                                    window.focus(&this.focus_handle, cx);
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
                                                cx.listener(|this, _event, window, cx| {
                                                    cx.stop_propagation();
                                                    this.submit_stage_editor(cx);
                                                    if this.stage_editor().is_none() {
                                                        window.focus(&this.focus_handle, cx);
                                                    }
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
                        .child("阶段负责人（可选）"),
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
                                theme.accent_text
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
                    "{} ~ {} · {} 个工作日",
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
                            cx.listener(|this, _event, window, cx| {
                                cx.stop_propagation();
                                this.close_stage_wait_editor(cx);
                                window.focus(&this.focus_handle, cx);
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
                            cx.listener(|this, _event, window, cx| {
                                cx.stop_propagation();
                                this.submit_stage_wait_editor(cx);
                                window.focus(&this.focus_handle, cx);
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
                cx.listener(|this, _event, window, cx| {
                    cx.stop_propagation();
                    let is_dirty = this.stage_wait_editor().is_some_and(|ed| {
                        let saved = this
                            .tasks
                            .iter()
                            .find(|t| t.id == ed.task_id)
                            .and_then(|t| t.stages.iter().find(|s| s.id == ed.stage_id))
                            .and_then(|s| s.wait_reason.as_deref())
                            .unwrap_or("");
                        ed.input.read(cx).value().trim() != saved.trim()
                    });
                    if is_dirty {
                        return;
                    }
                    this.close_stage_wait_editor(cx);
                    window.focus(&this.focus_handle, cx);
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
                cx.listener(|this, _event, window, cx| {
                    cx.stop_propagation();
                    this.set_duplicate_prompt(None);
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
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
                                        cx.listener(|this, _event, window, cx| {
                                            cx.stop_propagation();
                                            this.cancel_duplicate_and_locate(cx);
                                            window.focus(&this.focus_handle, cx);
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
                                        cx.listener(|this, _event, window, cx| {
                                            cx.stop_propagation();
                                            this.confirm_duplicate_task(cx);
                                            window.focus(&this.focus_handle, cx);
                                        }),
                                    )
                                    .child("继续添加"),
                            ),
                    ),
            ),
    )
    .with_priority(4)
}
