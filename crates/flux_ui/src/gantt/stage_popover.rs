use crate::Theme;
use crate::workspace::{
    ActiveDropdown, StagePopoverAction, StagePopoverConfirm, StageReasonInput, WorkspaceView,
};
use flux_core::{CivilDate, StageId, StageState, Task, TaskId, TaskStage};
use gpui::{
    BoxShadow, Context, Div, FontWeight, Hsla, IntoElement, MouseButton, SharedString, Stateful,
    anchored, deferred, div, point, prelude::*, px,
};

fn action_index(actions: &[StagePopoverAction], action: StagePopoverAction) -> Option<usize> {
    actions.iter().position(|candidate| *candidate == action)
}

fn panel_title(title: &'static str, theme: Theme) -> Div {
    div()
        .px_2()
        .py_1()
        .text_size(theme.font_px(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.text_muted)
        .child(title)
}

fn confirm_focus_ring(theme: Theme) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: theme.accent.opacity(0.38),
        offset: point(px(0.0), px(0.0)),
        blur_radius: px(0.0),
        spread_radius: px(1.5),
        inset: false,
    }]
}

#[allow(clippy::too_many_lines)]
fn render_stage_confirm_card(
    confirm: &StagePopoverConfirm,
    raw_id: u64,
    popover_gen: u64,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Stateful<Div> {
    let cancel_focused = !confirm.confirm_focused;
    div()
        .id(("stage-popover-confirm", raw_id))
        .w(px(292.0))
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
        .on_mouse_down_out(cx.listener(move |this, _event, window, cx| {
            this.schedule_popover_dismiss_on_outside_click(popover_gen, false, window, cx);
        }))
        .child(
            div()
                .text_size(theme.font_px(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_primary)
                .child(confirm.title.clone()),
        )
        .child(
            div()
                .text_size(theme.font_px(12.0))
                .text_color(theme.text_secondary)
                .child(confirm.message.clone()),
        )
        .child(
            div()
                .pt_1()
                .flex()
                .items_center()
                .justify_end()
                .gap_1p5()
                .child(
                    div()
                        .id(("stage-popover-confirm-cancel", raw_id))
                        .h(px(28.0))
                        .px_3()
                        .flex()
                        .items_center()
                        .rounded(px(7.0))
                        .bg(theme.surface)
                        .border_1()
                        .border_color(if cancel_focused {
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
                        .when(cancel_focused, |el| el.shadow(confirm_focus_ring(theme)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _event, window, cx| {
                                cx.stop_propagation();
                                this.cancel_stage_popover_confirm(cx);
                                window.focus(&this.focus_handle, cx);
                            }),
                        )
                        .child("取消"),
                )
                .child(
                    div()
                        .id(("stage-popover-confirm-accept", raw_id))
                        .h(px(28.0))
                        .px_3()
                        .flex()
                        .items_center()
                        .rounded(px(7.0))
                        .bg(theme.danger_fill)
                        .text_size(theme.font_px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.on_accent)
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.danger_fill.opacity(0.90)))
                        .active(move |s| s.bg(theme.danger_fill.opacity(0.82)))
                        .when(confirm.confirm_focused, |el| {
                            el.shadow(confirm_focus_ring(theme))
                        })
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _event, window, cx| {
                                cx.stop_propagation();
                                this.accept_stage_popover_confirm(window, cx);
                            }),
                        )
                        .child(confirm.confirm_label.clone()),
                ),
        )
}

#[allow(clippy::too_many_arguments)]
fn action_button(
    id_prefix: &'static str,
    raw_id: u64,
    label: impl Into<SharedString>,
    action: StagePopoverAction,
    task_id: TaskId,
    focused: bool,
    pending: bool,
    primary: bool,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    let base_border = if primary {
        theme.accent_fill
    } else {
        theme.border
    };
    div()
        .id((id_prefix, raw_id))
        .h(px(28.0))
        .px_2()
        .rounded(px(6.0))
        .flex()
        .items_center()
        .justify_center()
        .gap_1()
        .border_1()
        .border_color(if focused { theme.accent } else { base_border })
        .bg(if primary {
            theme.accent_fill
        } else {
            theme.surface
        })
        .text_size(theme.font_px(12.5))
        .font_weight(if primary {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(if primary {
            theme.on_accent
        } else {
            theme.text_primary
        })
        .when(!pending, |el| {
            el.cursor_pointer().hover(move |style| {
                style.bg(if primary {
                    theme.accent_fill_hover
                } else {
                    theme.surface_hover
                })
            })
        })
        .when(pending, |el| el.opacity(0.55))
        .when(focused, |el| {
            el.shadow(vec![BoxShadow {
                color: theme.accent.opacity(0.35),
                offset: point(px(0.0), px(0.0)),
                blur_radius: px(0.0),
                spread_radius: px(1.5),
                inset: false,
            }])
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _event, window, cx| {
                cx.stop_propagation();
                if !this.pending_stage_tasks.contains(&task_id) {
                    this.trigger_stage_popover_action(task_id, action, window, cx);
                }
            }),
        )
        .child(label)
}

#[allow(clippy::too_many_arguments)]
fn tail_action_button(
    id_prefix: &'static str,
    raw_id: u64,
    label: SharedString,
    action: StagePopoverAction,
    task_id: TaskId,
    focused: bool,
    pending: bool,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Stateful<Div> {
    div()
        .id((id_prefix, raw_id))
        .h(px(20.0))
        .px_1p5()
        .rounded(px(4.0))
        .flex()
        .items_center()
        .border_1()
        .border_color(if focused {
            theme.accent
        } else {
            gpui::transparent_black()
        })
        .bg(if focused {
            theme.surface_selected
        } else {
            gpui::transparent_black()
        })
        .text_size(theme.font_px(11.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if focused {
            theme.accent_text
        } else {
            theme.text_muted
        })
        .when(!pending, |el| {
            el.cursor_pointer()
                .hover(move |style| style.bg(theme.surface_hover))
        })
        .when(pending, |el| el.opacity(0.45))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _event, window, cx| {
                cx.stop_propagation();
                if !this.pending_stage_tasks.contains(&task_id) {
                    this.trigger_stage_popover_action(task_id, action, window, cx);
                }
            }),
        )
        .child(label)
}

#[allow(clippy::too_many_arguments)]
fn bottom_action_button(
    id_prefix: &'static str,
    raw_id: u64,
    label: SharedString,
    action: StagePopoverAction,
    task_id: TaskId,
    focused: bool,
    pending: bool,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Stateful<Div> {
    div()
        .id((id_prefix, raw_id))
        .h(px(28.0))
        .w_full()
        .px_2()
        .rounded(px(5.0))
        .flex()
        .items_center()
        .gap_1p5()
        .border_1()
        .border_color(if focused {
            theme.accent
        } else {
            gpui::transparent_black()
        })
        .bg(if focused {
            theme.surface_selected
        } else {
            gpui::transparent_black()
        })
        .text_size(theme.font_px(12.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if focused {
            theme.accent_text
        } else {
            theme.text_secondary
        })
        .when(!pending, |el| {
            el.cursor_pointer()
                .hover(move |style| style.bg(theme.surface_hover))
        })
        .when(pending, |el| el.opacity(0.45))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _event, window, cx| {
                cx.stop_propagation();
                if !this.pending_stage_tasks.contains(&task_id) {
                    this.trigger_stage_popover_action(task_id, action, window, cx);
                }
            }),
        )
        .child(label)
}

fn render_inline_reason(inline: &StageReasonInput) -> Div {
    div()
        .h(px(30.0))
        .w_full()
        .flex()
        .items_center()
        .child(inline.input.clone())
}

/// Renders the single-layer stage popover for a table's stage column.
#[allow(clippy::too_many_lines)]
pub(super) fn render_stage_menu(
    view: &WorkspaceView,
    task: &Task,
    dropdown: ActiveDropdown,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> impl IntoElement {
    let task_id = task.id;
    let raw_id = u64::try_from(task_id.as_i64()).unwrap_or(0);
    let popover_gen = view.popover_gen;
    if let Some(confirm) = view
        .stage_popover_state
        .confirm
        .as_ref()
        .filter(|confirm| confirm.task_id == task_id)
    {
        return deferred(
            anchored()
                .position(dropdown.position)
                .snap_to_window_with_margin(px(8.0))
                .child(render_stage_confirm_card(
                    confirm,
                    raw_id,
                    popover_gen,
                    theme,
                    cx,
                )),
        )
        .with_priority(2);
    }
    let pending = view.pending_stage_tasks.contains(&task_id);
    let actions = WorkspaceView::stage_popover_actions(task);
    let inline_active = view
        .stage_popover_state
        .inline_reason
        .as_ref()
        .is_some_and(|inline| inline.task_id == task_id);
    let focus_index = view.stage_popover_state.focus_index;
    let keyboard_nav_active = view.stage_popover_state.keyboard_nav_active;
    let is_action_focused = |action: StagePopoverAction| {
        keyboard_nav_active && action_index(&actions, action) == Some(focus_index)
    };
    let keyboard_jump_start = view.stage_popover_state.keyboard_jump_start;
    let hovered_stage_id = view.stage_popover_state.hovered_stage_id;

    let mut panel = div()
        .id(("stage-popover", raw_id))
        .w(px(300.0))
        .p_1p5()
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
            cx.listener(|this, _event, window, cx| {
                cx.stop_propagation();
                if this.stage_popover_state.inline_reason.is_none() {
                    window.focus(&this.focus_handle, cx);
                }
            }),
        )
        .on_mouse_down_out(cx.listener(move |this, _event, window, cx| {
            this.schedule_popover_dismiss_on_outside_click(popover_gen, false, window, cx);
        }));

    if task.stages.is_empty() {
        panel = panel.child(panel_title("交付流水线", theme));
        let action = StagePopoverAction::Initialize;
        let focused = is_action_focused(action);
        panel = panel.child(action_button(
            "stage-init",
            raw_id,
            "初始化交付阶段",
            action,
            task_id,
            focused,
            pending,
            true,
            theme,
            cx,
        ));
        return deferred(
            anchored()
                .position(dropdown.position)
                .snap_to_window_with_margin(px(8.0))
                .child(panel),
        )
        .with_priority(2);
    }

    let current = task.current_stage();
    if inline_active && current.is_some() {
        if let Some(inline) = view.stage_popover_state.inline_reason.as_ref() {
            panel = panel.child(render_inline_reason(inline));
        }
    } else if let Some(current) = current {
        if current.stage_key == flux_core::StageKey::Release {
            if let Some(rel) = task
                .release_id
                .and_then(|rid| view.project_releases.iter().find(|r| r.id == rid))
            {
                let rid = rel.id;
                let ver = rel.version.clone();
                panel = panel.child(
                    div()
                        .id(("stage-ready-to-ship-info", raw_id))
                        .px_2p5()
                        .py_1p5()
                        .rounded(px(6.0))
                        .bg(theme.surface)
                        .border_1()
                        .border_color(theme.grid_line)
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.surface_hover))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _event, _window, cx| {
                                cx.stop_propagation();
                                this.clear_all_popovers();
                                this.open_releases_drawer(Some(rid), cx);
                            }),
                        )
                        .child(
                            div()
                                .text_size(theme.font_px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text_primary)
                                .child(format!("待上线 · 等待 {ver} 标记上线")),
                        ),
                );
            } else {
                let action = StagePopoverAction::BindRelease;
                let focused = is_action_focused(action);
                panel = panel.child(action_button(
                    "stage-bind-release",
                    raw_id,
                    "绑定里程碑以上线",
                    action,
                    task_id,
                    focused,
                    pending,
                    true,
                    theme,
                    cx,
                ));
            }
        } else {
            match current.state() {
                StageState::NotStarted => {
                    let mut row = div().flex().items_center().gap_1p5();
                    let start_action = StagePopoverAction::Start {
                        stage_id: current.id,
                    };
                    let start_focused = is_action_focused(start_action);
                    row = row.child(
                        action_button(
                            "stage-start",
                            raw_id,
                            format!("▶ 开始「{}」", current.stage_key.label()),
                            start_action,
                            task_id,
                            start_focused,
                            pending,
                            true,
                            theme,
                            cx,
                        )
                        .flex_1(),
                    );
                    let wait_action = StagePopoverAction::MarkWaiting {
                        stage_id: current.id,
                    };
                    let wait_focused = is_action_focused(wait_action);
                    row = row.child(
                        action_button(
                            "stage-mark-waiting",
                            raw_id.saturating_add(3),
                            "等待",
                            wait_action,
                            task_id,
                            wait_focused,
                            pending,
                            false,
                            theme,
                            cx,
                        )
                        .flex_shrink_0(),
                    );
                    panel = panel.child(row);
                }
                StageState::Waiting => {
                    let today = CivilDate::today();
                    let wait_days = current
                        .wait_workdays(today, view.calendar.as_ref(), task.project_id)
                        .max(0);
                    let wait_reason = current
                        .wait_reason
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    let cur_stage_id = current.id;
                    let start_action = StagePopoverAction::Start {
                        stage_id: cur_stage_id,
                    };
                    let start_focused = is_action_focused(start_action);
                    let edit_wait_action = StagePopoverAction::EditWaitInfo {
                        stage_id: cur_stage_id,
                    };
                    let edit_wait_focused = is_action_focused(edit_wait_action);

                    if wait_days > 0 || wait_reason.is_some() {
                        let wait_heading = if wait_days >= 1 {
                            format!("等待{} · 已等 {} 天", current.stage_key.label(), wait_days)
                        } else {
                            format!("等待{}", current.stage_key.label())
                        };
                        panel = panel.child(
                            div()
                                .id(("stage-wait-summary-bar", raw_id))
                                .mb_1()
                                .w_full()
                                .px_2()
                                .py_1()
                                .rounded(px(6.0))
                                .bg(theme.opaque_tint_on_light(theme.warning.fill, 0.12, 0.16))
                                .border_1()
                                .border_color(if edit_wait_focused {
                                    theme.accent
                                } else {
                                    theme.warning.fill.opacity(0.45)
                                })
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_1p5()
                                .cursor_pointer()
                                .hover(move |s| s.border_color(theme.warning.text))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _event, window, cx| {
                                        cx.stop_propagation();
                                        if !this.pending_stage_tasks.contains(&task_id) {
                                            this.trigger_stage_popover_action(
                                                task_id,
                                                edit_wait_action,
                                                window,
                                                cx,
                                            );
                                        }
                                    }),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap_0p5()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_1p5()
                                                .child(
                                                    div()
                                                        .size(px(8.5))
                                                        .flex_shrink_0()
                                                        .rounded_full()
                                                        .border(px(1.5))
                                                        .border_color(theme.warning.text),
                                                )
                                                .child(
                                                    div()
                                                        .truncate()
                                                        .text_size(theme.font_px(11.5))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(theme.warning.text)
                                                        .child(wait_heading),
                                                ),
                                        )
                                        .when_some(wait_reason, |el, reason| {
                                            el.child(
                                                div()
                                                    .truncate()
                                                    .text_size(theme.font_px(11.0))
                                                    .text_color(theme.text_secondary)
                                                    .child(reason),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded(px(4.0))
                                        .text_size(theme.font_px(10.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme.warning.text)
                                        .child("✎ 原因"),
                                ),
                        );
                        panel = panel.child(
                            action_button(
                                "stage-start",
                                raw_id,
                                format!("▶ 开始「{}」", current.stage_key.label()),
                                start_action,
                                task_id,
                                start_focused,
                                pending,
                                true,
                                theme,
                                cx,
                            )
                            .w_full(),
                        );
                    } else {
                        let mark_blocked_action = StagePopoverAction::MarkBlocked {
                            stage_id: cur_stage_id,
                        };
                        let mark_blocked_focused = is_action_focused(mark_blocked_action);
                        let row = div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                action_button(
                                    "stage-start",
                                    raw_id,
                                    format!("▶ 开始「{}」", current.stage_key.label()),
                                    start_action,
                                    task_id,
                                    start_focused,
                                    pending,
                                    true,
                                    theme,
                                    cx,
                                )
                                .flex_1(),
                            )
                            .child(
                                action_button(
                                    "stage-wait-reason",
                                    raw_id.saturating_add(5),
                                    "✎ 原因",
                                    edit_wait_action,
                                    task_id,
                                    edit_wait_focused,
                                    pending,
                                    false,
                                    theme,
                                    cx,
                                )
                                .flex_shrink_0(),
                            )
                            .child(
                                action_button(
                                    "stage-mark-blocked",
                                    raw_id.saturating_add(6),
                                    "阻塞",
                                    mark_blocked_action,
                                    task_id,
                                    mark_blocked_focused,
                                    pending,
                                    false,
                                    theme,
                                    cx,
                                )
                                .flex_shrink_0(),
                            );
                        panel = panel.child(row);
                    }
                }
                StageState::Blocked => {
                    let cur_stage_id = current.id;
                    let unblock_action = StagePopoverAction::ClearBlocked {
                        stage_id: cur_stage_id,
                    };
                    let unblock_focused = is_action_focused(unblock_action);
                    let edit_reason_action = StagePopoverAction::EditWaitInfo {
                        stage_id: cur_stage_id,
                    };
                    let edit_reason_focused = is_action_focused(edit_reason_action);
                    let reason = current
                        .wait_reason
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    panel = panel.child(
                        div()
                            .mb_1()
                            .w_full()
                            .px_2()
                            .py_1()
                            .rounded(px(6.0))
                            .bg(theme.danger.opacity(0.12))
                            .border_1()
                            .border_color(theme.danger.opacity(0.45))
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_size(theme.font_px(11.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.danger)
                                    .child(format!("⊗ 「{}」已阻塞", current.stage_key.label())),
                            )
                            .when_some(reason, |el, text| {
                                el.child(
                                    div()
                                        .truncate()
                                        .text_size(theme.font_px(11.0))
                                        .text_color(theme.text_secondary)
                                        .child(text),
                                )
                            }),
                    );
                    let row = div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            action_button(
                                "stage-clear-blocked",
                                raw_id.saturating_add(7),
                                format!("▶ 解除「{}」阻塞", current.stage_key.label()),
                                unblock_action,
                                task_id,
                                unblock_focused,
                                pending,
                                true,
                                theme,
                                cx,
                            )
                            .flex_1(),
                        )
                        .child(
                            action_button(
                                "stage-blocked-reason",
                                raw_id.saturating_add(8),
                                "✎ 原因",
                                edit_reason_action,
                                task_id,
                                edit_reason_focused,
                                pending,
                                false,
                                theme,
                                cx,
                            )
                            .flex_shrink_0(),
                        );
                    panel = panel.child(row);
                }
                StageState::InProgress => {
                    let mut row = div().flex().items_center().gap_1p5();
                    let complete_action = StagePopoverAction::Complete {
                        stage_id: current.id,
                    };
                    let complete_focused = is_action_focused(complete_action);
                    row = row.child(
                        action_button(
                            "stage-complete",
                            raw_id,
                            format!("✓ 完成「{}」", current.stage_key.label()),
                            complete_action,
                            task_id,
                            complete_focused,
                            pending,
                            true,
                            theme,
                            cx,
                        )
                        .flex_1(),
                    );
                    if let Some(next) = task.next_unskipped_stage(current)
                        && next.stage_key != flux_core::StageKey::Release
                        && matches!(next.state(), StageState::NotStarted | StageState::Waiting)
                    {
                        let next_id = next.id;
                        let and_start = StagePopoverAction::CompleteAndStart {
                            stage_id: current.id,
                            next_stage_id: next_id,
                        };
                        let and_start_focused = is_action_focused(and_start);
                        row = row.child(action_button(
                            "stage-complete-start",
                            raw_id.saturating_add(1),
                            format!("{} ▶", next.stage_key.label()),
                            and_start,
                            task_id,
                            and_start_focused,
                            pending,
                            false,
                            theme,
                            cx,
                        ));
                        let reason_action = StagePopoverAction::CompleteWithReason {
                            stage_id: current.id,
                        };
                        let reason_focused = is_action_focused(reason_action);
                        row = row.child(
                            action_button(
                                "stage-reason-toggle",
                                raw_id.saturating_add(2),
                                "✎",
                                reason_action,
                                task_id,
                                reason_focused,
                                pending,
                                false,
                                theme,
                                cx,
                            )
                            .w(px(28.0))
                            .px_0(),
                        );
                    }
                    let block_action = StagePopoverAction::MarkBlocked {
                        stage_id: current.id,
                    };
                    let block_focused = is_action_focused(block_action);
                    row = row.child(
                        action_button(
                            "stage-in-progress-block",
                            raw_id.saturating_add(9),
                            "阻塞",
                            block_action,
                            task_id,
                            block_focused,
                            pending,
                            false,
                            theme,
                            cx,
                        )
                        .flex_shrink_0(),
                    );
                    panel = panel.child(row);
                }
                StageState::Done | StageState::Skipped => {}
            }
        }
    } else {
        let any_done = task
            .stages
            .iter()
            .any(|stage| stage.state() == StageState::Done);
        let (bg, fg, label) = if any_done {
            (theme.surface, theme.success_text, "✓ 全部阶段已完成")
        } else {
            (theme.surface_hover, theme.text_muted, "⊘ 流水线已结束")
        };
        panel = panel.child(
            div()
                .px_2()
                .py_1p5()
                .rounded(px(6.0))
                .bg(bg)
                .text_size(theme.font_px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(fg)
                .child(label),
        );
    }

    panel = panel
        .child(div().h(px(1.0)).bg(theme.grid_line).my_1())
        .child(panel_title("交付流水线", theme));

    let mut sorted: Vec<&TaskStage> = task.stages.iter().collect();
    sorted.sort_by_key(|stage| stage.order_key());
    let current_id = current.map(|stage| stage.id);
    let focused_stage_id = if keyboard_nav_active {
        actions.get(focus_index).and_then(|action| match action {
            StagePopoverAction::JumpTo {
                target_stage_id, ..
            }
            | StagePopoverAction::RollbackTo { target_stage_id } => Some(*target_stage_id),
            _ => None,
        })
    } else {
        None
    };
    let current_row_bg = if theme.is_dark {
        theme.surface_active
    } else {
        theme.surface_hover
    };
    let today = CivilDate::today();
    let calendar = view.calendar.as_ref();
    let stage_count = sorted.len();
    let preview_jump_target_idx = hovered_stage_id
        .filter(|&sid| has_jump_action(&actions, sid))
        .and_then(|sid| sorted.iter().position(|s| s.id == sid));
    for (idx, stage) in sorted.iter().enumerate() {
        let stage_id = stage.id;
        let state = stage.state();
        let is_current = current_id == Some(stage_id);
        let stage_color: Hsla = theme.stage_pair(stage.stage_key).text;
        let is_release_stage = stage.stage_key == flux_core::StageKey::Release;
        let is_ready_to_ship = is_release_stage && state == StageState::Waiting;
        let will_auto_complete = preview_jump_target_idx.is_some_and(|target_idx| {
            idx < target_idx && matches!(state, StageState::InProgress | StageState::Blocked)
        });
        let will_auto_skip = preview_jump_target_idx.is_some_and(|target_idx| {
            idx < target_idx && matches!(state, StageState::NotStarted | StageState::Waiting)
        });
        let (icon, icon_color) = match state {
            StageState::Done => ("✓", theme.success_text),
            StageState::Skipped => ("⊘", theme.text_muted),
            StageState::Blocked => ("⊗", theme.danger),
            StageState::InProgress => ("●", stage_color),
            StageState::Waiting if is_ready_to_ship => ("●", theme.success_text),
            StageState::Waiting => ("◌", theme.warning.text),
            StageState::NotStarted => ("○", theme.text_muted),
        };
        let status_text: SharedString = if will_auto_complete {
            "将完成".into()
        } else if will_auto_skip {
            "将跳过".into()
        } else {
            match state {
                StageState::Waiting if is_ready_to_ship => "待上线".into(),
                StageState::Waiting => {
                    let days = stage.wait_workdays(today, calendar, task.project_id).max(0);
                    if days >= 1 {
                        format!("等待中 · {days}天").into()
                    } else {
                        "等待中".into()
                    }
                }
                StageState::Blocked => "阻塞中".into(),
                StageState::Skipped => "已跳过".into(),
                other => other.label().into(),
            }
        };
        let status_color = if will_auto_complete {
            theme.success_text
        } else if will_auto_skip {
            theme.warning.text
        } else {
            match state {
                StageState::InProgress => stage_color,
                StageState::Blocked => theme.danger,
                StageState::Waiting if is_ready_to_ship => theme.success_text,
                StageState::Waiting => theme.warning.text,
                StageState::Done => theme.success_text,
                StageState::Skipped | StageState::NotStarted => theme.text_muted,
            }
        };
        let label_color = if state == StageState::Skipped || will_auto_skip {
            theme.text_muted
        } else {
            theme.text_primary
        };
        let row_key = raw_id
            .saturating_mul(100)
            .saturating_add(u64::try_from(idx).unwrap_or(0));
        let label = div()
            .text_size(theme.font_px(12.5))
            .font_weight(if is_current {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::NORMAL
            })
            .text_color(label_color)
            .when(will_auto_skip, gpui::Styled::line_through)
            .child(stage.stage_key.label());

        let rollback_action = StagePopoverAction::RollbackTo {
            target_stage_id: stage_id,
        };
        let is_rollbackable = actions.contains(&rollback_action);
        let is_jumpable = has_jump_action(&actions, stage_id);
        let is_row_focused = focused_stage_id == Some(stage_id);
        let is_row_hovered = hovered_stage_id == Some(stage_id);
        let show_row_actions =
            (is_jumpable || is_rollbackable) && (is_row_hovered || is_row_focused);

        // Vertical track connector colors: soft green along completed segments, subtle border otherwise.
        let prev_done = idx > 0
            && sorted
                .get(idx - 1)
                .is_some_and(|prev| prev.state() == StageState::Done);
        let top_line_color = if prev_done && state != StageState::Skipped {
            theme.success_text.opacity(0.45)
        } else {
            theme.border
        };
        let bottom_line_color = if state == StageState::Done {
            theme.success_text.opacity(0.45)
        } else {
            theme.border
        };

        let node_dot: gpui::AnyElement = if state == StageState::Waiting && !is_ready_to_ship {
            div()
                .size(px(9.5))
                .rounded_full()
                .border(px(1.5))
                .border_color(theme.warning.text)
                .into_any_element()
        } else {
            div()
                .text_size(theme.font_px(11.5))
                .text_color(icon_color)
                .child(icon)
                .into_any_element()
        };
        let track_node = div()
            .w(px(16.0))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .items_center()
            .child(
                div()
                    .w(px(1.5))
                    .flex_1()
                    .when(idx > 0, |el| el.bg(top_line_color)),
            )
            .child(
                div()
                    .h(px(14.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(node_dot),
            )
            .child(
                div()
                    .w(px(1.5))
                    .flex_1()
                    .when(idx + 1 < stage_count, |el| el.bg(bottom_line_color)),
            );

        let mut row = div()
            .id(("stage-popover-row", row_key))
            .h(px(30.0))
            .px_2()
            .rounded(px(6.0))
            .flex()
            .items_center()
            .gap_1p5()
            .when(will_auto_complete, |el| el.bg(theme.success.opacity(0.10)))
            .when(will_auto_skip, |el| el.bg(theme.warning.fill.opacity(0.10)))
            .when(
                (is_current || is_row_focused) && !will_auto_complete && !will_auto_skip,
                |el| el.bg(current_row_bg),
            )
            .when(is_jumpable || is_rollbackable, |el| {
                el.hover(move |s| s.bg(current_row_bg))
                    .on_hover(cx.listener(move |this, hovered: &bool, _window, cx| {
                        let next = if *hovered {
                            Some(stage_id)
                        } else if this.stage_popover_state.hovered_stage_id == Some(stage_id) {
                            None
                        } else {
                            return;
                        };
                        if this.stage_popover_state.hovered_stage_id != next {
                            this.stage_popover_state.hovered_stage_id = next;
                            cx.notify();
                        }
                    }))
            });

        if is_jumpable {
            row = row
                .when(!pending, gpui::Styled::cursor_pointer)
                .when(pending, |el| el.opacity(0.45))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _event, window, cx| {
                        cx.stop_propagation();
                        if !this.pending_stage_tasks.contains(&task_id) {
                            this.trigger_stage_popover_action(
                                task_id,
                                StagePopoverAction::JumpTo {
                                    target_stage_id: stage_id,
                                    start_immediately: !is_release_stage,
                                },
                                window,
                                cx,
                            );
                        }
                    }),
                );
        }

        row = row.child(track_node).child(label).child(div().flex_1());

        if show_row_actions && is_jumpable {
            if is_release_stage {
                let ship_pill = div()
                    .id(("stage-row-jump-release", row_key))
                    .h(px(22.0))
                    .px_2()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .whitespace_nowrap()
                    .border_1()
                    .border_color(if is_row_focused {
                        theme.accent
                    } else {
                        theme.accent.opacity(0.42)
                    })
                    .bg(theme.accent.opacity(0.10))
                    .text_size(theme.font_px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.accent_text)
                    .when(!pending, |el| {
                        el.cursor_pointer().hover(move |s| {
                            s.bg(theme.accent.opacity(0.18)).border_color(theme.accent)
                        })
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _event, window, cx| {
                            cx.stop_propagation();
                            if !this.pending_stage_tasks.contains(&task_id) {
                                this.trigger_stage_popover_action(
                                    task_id,
                                    StagePopoverAction::JumpTo {
                                        target_stage_id: stage_id,
                                        start_immediately: false,
                                    },
                                    window,
                                    cx,
                                );
                            }
                        }),
                    )
                    .child("待上线");
                row = row.child(ship_pill);
            } else {
                let wait_selected = is_row_focused && !keyboard_jump_start;
                let start_selected = is_row_focused && keyboard_jump_start;
                let wait_bg = theme.opaque_tint_on_light(theme.warning.fill, 0.12, 0.18);
                let wait_border = theme.warning.fill.opacity(0.55);
                let wait_pill = div()
                    .id(("stage-row-jump-wait", row_key))
                    .h(px(22.0))
                    .px_2()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .whitespace_nowrap()
                    .border_1()
                    .border_color(if wait_selected {
                        wait_border
                    } else {
                        theme.border
                    })
                    .bg(if wait_selected {
                        wait_bg
                    } else {
                        theme.surface
                    })
                    .text_size(theme.font_px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if wait_selected {
                        theme.warning.text
                    } else {
                        theme.text_secondary
                    })
                    .when(!pending, |el| {
                        el.cursor_pointer().hover(move |s| {
                            s.bg(wait_bg)
                                .border_color(wait_border)
                                .text_color(theme.warning.text)
                        })
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _event, window, cx| {
                            cx.stop_propagation();
                            if !this.pending_stage_tasks.contains(&task_id) {
                                this.trigger_stage_popover_action(
                                    task_id,
                                    StagePopoverAction::JumpTo {
                                        target_stage_id: stage_id,
                                        start_immediately: false,
                                    },
                                    window,
                                    cx,
                                );
                            }
                        }),
                    )
                    .child("等待");
                let start_pill = div()
                    .id(("stage-row-jump-start", row_key))
                    .h(px(22.0))
                    .px_2()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .whitespace_nowrap()
                    .border_1()
                    .border_color(if start_selected {
                        theme.accent
                    } else {
                        theme.accent.opacity(0.42)
                    })
                    .bg(if start_selected {
                        theme.accent.opacity(0.18)
                    } else {
                        theme.accent.opacity(0.08)
                    })
                    .text_size(theme.font_px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.accent_text)
                    .when(!pending, |el| {
                        el.cursor_pointer().hover(move |s| {
                            s.bg(theme.accent.opacity(0.18)).border_color(theme.accent)
                        })
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _event, window, cx| {
                            cx.stop_propagation();
                            if !this.pending_stage_tasks.contains(&task_id) {
                                this.trigger_stage_popover_action(
                                    task_id,
                                    StagePopoverAction::JumpTo {
                                        target_stage_id: stage_id,
                                        start_immediately: true,
                                    },
                                    window,
                                    cx,
                                );
                            }
                        }),
                    )
                    .child("开始");
                row = row.child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(wait_pill)
                        .child(start_pill),
                );
            }
        } else if show_row_actions && is_rollbackable {
            let tail_label = if state == StageState::Skipped {
                "恢复"
            } else {
                "回退"
            };
            let focused = is_action_focused(rollback_action);
            row = row.child(tail_action_button(
                "stage-row-rollback",
                row_key,
                tail_label.into(),
                rollback_action,
                task_id,
                focused,
                pending,
                theme,
                cx,
            ));
        } else {
            row = row.child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(theme.font_px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(status_color)
                    .child(status_text),
            );
        }
        panel = panel.child(row);
    }

    let bottom_actions: Vec<StagePopoverAction> = actions
        .iter()
        .copied()
        .filter(|action| {
            matches!(
                action,
                StagePopoverAction::ResetStage { .. } | StagePopoverAction::ClearWaiting { .. }
            )
        })
        .collect();
    if !bottom_actions.is_empty() {
        panel = panel.child(div().h(px(1.0)).bg(theme.grid_line).my_1());
        for (idx, action) in bottom_actions.into_iter().enumerate() {
            let (prefix, label): (&'static str, String) = match action {
                StagePopoverAction::ResetStage { stage_id } => {
                    let text = task
                        .stages
                        .iter()
                        .find(|stage| stage.id == stage_id)
                        .map_or_else(
                            || "↺ 撤回当前阶段开始".to_string(),
                            |stage| {
                                let label = stage.stage_key.label();
                                if task.has_previous_done(stage) {
                                    format!("↺ 撤回「{label}」开始（恢复等待）")
                                } else {
                                    format!("↺ 撤回「{label}」开始（重置为未开始）")
                                }
                            },
                        );
                    ("stage-reset", text)
                }
                StagePopoverAction::ClearWaiting { .. } => {
                    ("stage-clear-waiting", "↺ 撤回为未开始".to_string())
                }
                _ => continue,
            };
            let focused = is_action_focused(action);
            let key = raw_id
                .saturating_mul(100)
                .saturating_add(u64::try_from(idx).unwrap_or(0))
                .saturating_add(50);
            panel = panel.child(bottom_action_button(
                prefix,
                key,
                label.into(),
                action,
                task_id,
                focused,
                pending,
                theme,
                cx,
            ));
        }
    }

    deferred(
        anchored()
            .position(dropdown.position)
            .snap_to_window_with_margin(px(8.0))
            .child(panel),
    )
    .with_priority(2)
}

fn has_jump_action(actions: &[StagePopoverAction], stage_id: StageId) -> bool {
    actions.iter().any(|action| {
        matches!(
            action,
            StagePopoverAction::JumpTo { target_stage_id, .. } if *target_stage_id == stage_id
        )
    })
}
