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

fn render_stage_confirm_card(
    confirm: &StagePopoverConfirm,
    raw_id: u64,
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
                        .bg(theme.danger)
                        .text_size(theme.font_px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.on_accent)
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.danger.opacity(0.86)))
                        .active(move |s| s.bg(theme.danger.opacity(0.78)))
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
                .child(render_stage_confirm_card(confirm, raw_id, theme, cx)),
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
    let keyboard_jump_start = view.stage_popover_state.keyboard_jump_start;

    let mut panel = div()
        .id(("stage-popover", raw_id))
        .w(px(292.0))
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
            cx.listener(|this, _event, window, cx| {
                cx.stop_propagation();
                if this.stage_popover_state.inline_reason.is_none() {
                    window.focus(&this.focus_handle, cx);
                }
            }),
        );

    if task.stages.is_empty() {
        panel = panel.child(panel_title("交付流水线", theme));
        let action = StagePopoverAction::Initialize;
        let focused = action_index(&actions, action) == Some(focus_index);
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
                let focused = action_index(&actions, action) == Some(focus_index);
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
                StageState::NotStarted | StageState::Waiting => {
                    let mut row = div().flex().items_center().gap_1p5();
                    let action = StagePopoverAction::Start {
                        stage_id: current.id,
                    };
                    let focused = action_index(&actions, action) == Some(focus_index);
                    row = row.child(
                        action_button(
                            "stage-start",
                            raw_id,
                            format!("▶ 开始「{}」", current.stage_key.label()),
                            action,
                            task_id,
                            focused,
                            pending,
                            true,
                            theme,
                            cx,
                        )
                        .flex_1(),
                    );
                    let skip_action = StagePopoverAction::Skip {
                        stage_id: current.id,
                    };
                    if actions.contains(&skip_action) {
                        let skip_focused = action_index(&actions, skip_action) == Some(focus_index);
                        row = row.child(
                            action_button(
                                "stage-skip",
                                raw_id.saturating_add(4),
                                "跳过",
                                skip_action,
                                task_id,
                                skip_focused,
                                pending,
                                false,
                                theme,
                                cx,
                            )
                            .flex_shrink_0(),
                        );
                    }
                    panel = panel.child(row);
                }
                StageState::InProgress => {
                    let mut row = div().flex().items_center().gap_1p5();
                    let complete_action = StagePopoverAction::Complete {
                        stage_id: current.id,
                    };
                    let complete_focused =
                        action_index(&actions, complete_action) == Some(focus_index);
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
                        let and_start_focused =
                            action_index(&actions, and_start) == Some(focus_index);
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
                        let reason_focused =
                            action_index(&actions, reason_action) == Some(focus_index);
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
            (
                theme.success.opacity(0.12),
                theme.success,
                "✓ 全部阶段已完成",
            )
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
    let waits_after_jump =
        current.is_some_and(|current| crate::workspace::jump_waits_after(task, current));
    let focused_jump_target = actions.get(focus_index).and_then(|action| match action {
        StagePopoverAction::JumpTo {
            target_stage_id, ..
        } => Some(*target_stage_id),
        _ => None,
    });
    let jump_actions_width = f32::from(theme.font_px(11.5)) * 6.0 + 46.0;
    let today = CivilDate::today();
    let calendar = view.calendar.as_ref();
    for (idx, stage) in sorted.iter().enumerate() {
        let stage_id = stage.id;
        let state = stage.state();
        let is_current = current_id == Some(stage_id);
        let stage_color: Hsla = theme.stage_pair(stage.stage_key).text;
        let (icon, icon_color) = match state {
            StageState::Done => ("✓", theme.success),
            StageState::Skipped => ("⊘", theme.text_muted),
            StageState::InProgress => ("●", stage_color),
            StageState::Waiting => ("◌", theme.warning.text),
            StageState::NotStarted => ("○", theme.text_muted),
        };
        let status_text: SharedString = match state {
            StageState::Waiting => {
                let days = stage.wait_workdays(today, calendar, task.project_id).max(0);
                if days >= 1 {
                    format!("等待中 · {days}天").into()
                } else {
                    "等待中".into()
                }
            }
            other => other.label().into(),
        };
        let status_color = match state {
            StageState::InProgress => stage_color,
            StageState::Waiting => theme.warning.text,
            StageState::Done => theme.success,
            StageState::Skipped | StageState::NotStarted => theme.text_muted,
        };
        let label_color = if state == StageState::Skipped {
            theme.text_muted
        } else {
            theme.text_primary
        };
        let row_key = raw_id
            .saturating_mul(100)
            .saturating_add(u64::try_from(idx).unwrap_or(0));
        let mut label = div()
            .relative()
            .text_size(theme.font_px(12.5))
            .font_weight(if is_current {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::NORMAL
            })
            .text_color(label_color)
            .child(stage.stage_key.label());
        if state == StageState::Skipped {
            label = label.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .child(div().w_full().h(px(1.0)).bg(theme.text_muted)),
            );
        }
        let rollback_action = StagePopoverAction::RollbackTo {
            target_stage_id: stage_id,
        };
        let is_jumpable = has_jump_action(&actions, stage_id);
        let is_jump_focused = focused_jump_target == Some(stage_id);
        let row_group: SharedString = format!("stage-jump-row-{row_key}").into();

        let mut row = div()
            .id(("stage-popover-row", row_key))
            .h(px(30.0))
            .px_2()
            .rounded(px(5.0))
            .flex()
            .items_center()
            .gap_1p5()
            .when(is_current, |el| el.bg(theme.surface_hover))
            .when(is_jump_focused, |el| el.bg(theme.surface_hover));
        if is_jumpable {
            row = row
                .group(row_group.clone())
                .when(!pending, gpui::Styled::cursor_pointer)
                .when(pending, |el| el.opacity(0.45))
                .hover(move |s| s.bg(theme.surface_hover))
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
                );
        }
        row = row
            .child(
                div()
                    .w(px(14.0))
                    .flex()
                    .justify_center()
                    .text_size(theme.font_px(12.0))
                    .text_color(icon_color)
                    .child(icon),
            )
            .child(label)
            .child(div().flex_1());

        if is_jumpable {
            let secondary_label = if waits_after_jump {
                "等待"
            } else {
                "暂不开始"
            };
            let secondary_selected = is_jump_focused && !keyboard_jump_start;
            let secondary_button = div()
                .id(("stage-row-jump-wait", row_key))
                .h(px(22.0))
                .px_2()
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .whitespace_nowrap()
                .border_1()
                .border_color(if secondary_selected {
                    theme.accent
                } else {
                    theme.border
                })
                .bg(if secondary_selected {
                    theme.surface_hover
                } else {
                    theme.surface
                })
                .text_size(theme.font_px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if secondary_selected {
                    theme.accent_text
                } else {
                    theme.text_secondary
                })
                .when(!pending, |el| {
                    el.cursor_pointer().hover(move |s| {
                        s.bg(theme.surface_hover)
                            .border_color(theme.accent)
                            .text_color(theme.accent_text)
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
                .child(secondary_label);
            let primary_button = div()
                .id(("stage-row-jump-start", row_key))
                .h(px(22.0))
                .px_2p5()
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .whitespace_nowrap()
                .border_1()
                .border_color(theme.accent_fill)
                .bg(theme.accent_fill)
                .text_size(theme.font_px(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.on_accent)
                .when(!pending, |el| {
                    el.cursor_pointer()
                        .hover(move |s| s.bg(theme.accent_fill_hover))
                        .active(move |s| s.bg(theme.accent_fill_active))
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
            let status_layer = div()
                .text_size(theme.font_px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .whitespace_nowrap()
                .child("未开始");
            let right_slot = if is_jump_focused {
                div()
                    .w(px(jump_actions_width))
                    .h(px(22.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_1()
                    .child(secondary_button)
                    .child(primary_button)
            } else {
                div()
                    .w(px(jump_actions_width))
                    .h(px(22.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_end()
                    .child(status_layer)
            };
            row = row.child(right_slot);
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
            let tail_button = if actions.contains(&rollback_action) {
                let tail_label = if state == StageState::Skipped {
                    "恢复"
                } else {
                    "回退"
                };
                let focused = action_index(&actions, rollback_action) == Some(focus_index);
                Some(tail_action_button(
                    "stage-row-rollback",
                    row_key,
                    tail_label.into(),
                    rollback_action,
                    task_id,
                    focused,
                    pending,
                    theme,
                    cx,
                ))
            } else {
                None
            };
            row = row.child(
                div()
                    .w(px(46.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_end()
                    .when_some(tail_button, gpui::ParentElement::child),
            );
        }
        panel = panel.child(row);
    }

    let bottom_actions: Vec<StagePopoverAction> = actions
        .iter()
        .copied()
        .filter(|action| {
            !action.is_top_action()
                && !matches!(
                    action,
                    StagePopoverAction::RollbackTo { .. } | StagePopoverAction::JumpTo { .. }
                )
        })
        .collect();
    if !bottom_actions.is_empty() {
        panel = panel.child(div().h(px(1.0)).bg(theme.grid_line).my_1());
        for (idx, action) in bottom_actions.into_iter().enumerate() {
            let (prefix, label): (&'static str, String) = match action {
                StagePopoverAction::EditWaitInfo { .. } => {
                    ("stage-edit-wait", "✎ 编辑等待信息…".to_string())
                }
                StagePopoverAction::ClearWaitReason { .. } => {
                    ("stage-clear-wait", "清除等待原因".to_string())
                }
                StagePopoverAction::ResetStage { stage_id } => {
                    let text = task
                        .stages
                        .iter()
                        .find(|stage| stage.id == stage_id)
                        .map_or_else(
                            || "↺ 重置当前阶段".to_string(),
                            |stage| {
                                let label = stage.stage_key.label();
                                if task.has_previous_done(stage) {
                                    format!("↺ 撤回「{label}」开始（恢复等待）")
                                } else {
                                    format!("↺ 重置「{label}」为未开始")
                                }
                            },
                        );
                    ("stage-reset", text)
                }
                _ => continue,
            };
            let focused = action_index(&actions, action) == Some(focus_index);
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
