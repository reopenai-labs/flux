use crate::Theme;
use crate::workspace::{ActiveDropdown, StagePopoverAction, StageReasonInput, WorkspaceView};
use flux_core::{CivilDate, StageState, Task, TaskId, TaskStage};
use gpui::{
    BoxShadow, Context, Div, FontWeight, Hsla, IntoElement, MouseButton, SharedString, Stateful,
    anchored, deferred, div, point, prelude::*, px,
};

fn action_index(actions: &[StagePopoverAction], action: StagePopoverAction) -> Option<usize> {
    actions.iter().position(|candidate| *candidate == action)
}

fn stage_key(stage: &TaskStage) -> (i64, i64) {
    (stage.sort_order, stage.id.as_i64())
}

fn next_unskipped_stage<'a>(task: &'a Task, current: &TaskStage) -> Option<&'a TaskStage> {
    let current_key = stage_key(current);
    task.stages
        .iter()
        .filter(|stage| stage_key(stage) > current_key && !stage.skipped)
        .min_by_key(|stage| stage_key(stage))
}

fn has_previous_done(task: &Task, stage: &TaskStage) -> bool {
    let key = stage_key(stage);
    task.stages
        .iter()
        .any(|candidate| stage_key(candidate) < key && candidate.state() == StageState::Done)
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
                if !pending {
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
                if !pending {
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
                if !pending {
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
    let pending = view.pending_stage_tasks.contains(&task_id);
    let actions = WorkspaceView::stage_popover_actions(task);
    let inline_active = view
        .stage_popover_state
        .inline_reason
        .as_ref()
        .is_some_and(|inline| inline.task_id == task_id);
    let focus_index = view.stage_popover_state.focus_index;

    let mut panel = div()
        .id(("stage-popover", raw_id))
        .w(px(272.0))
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
        .with_priority(1);
    }

    let current = task.current_stage();
    if inline_active && current.is_some() {
        if let Some(inline) = view.stage_popover_state.inline_reason.as_ref() {
            panel = panel.child(render_inline_reason(inline));
        }
    } else if let Some(current) = current {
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
                let complete_focused = action_index(&actions, complete_action) == Some(focus_index);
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
                if let Some(next) = next_unskipped_stage(task, current)
                    && matches!(next.state(), StageState::NotStarted | StageState::Waiting)
                {
                    let next_id = next.id;
                    let and_start = StagePopoverAction::CompleteAndStart {
                        stage_id: current.id,
                        next_stage_id: next_id,
                    };
                    let and_start_focused = action_index(&actions, and_start) == Some(focus_index);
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
                    let reason_focused = action_index(&actions, reason_action) == Some(focus_index);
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
    sorted.sort_by_key(|stage| stage_key(stage));
    let current_id = current.map(|stage| stage.id);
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
        let row_key = raw_id
            .saturating_mul(100)
            .saturating_add(u64::try_from(idx).unwrap_or(0));
        let label_color = if state == StageState::Skipped {
            theme.text_muted
        } else {
            theme.text_primary
        };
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
                    .left_0()
                    .right_0()
                    .top(px(7.5))
                    .h(px(1.0))
                    .bg(theme.text_muted),
            );
        }
        let rollback_action = StagePopoverAction::RollbackTo {
            target_stage_id: stage_id,
        };
        let jump_action = StagePopoverAction::JumpTo {
            target_stage_id: stage_id,
        };
        let tail = if actions.contains(&rollback_action) {
            Some((
                rollback_action,
                if state == StageState::Skipped {
                    "恢复"
                } else {
                    "回退"
                },
            ))
        } else if actions.contains(&jump_action) {
            Some((jump_action, "跳至 ›"))
        } else {
            None
        };
        let tail_button = tail.map(|(action, tail_label)| {
            let focused = action_index(&actions, action) == Some(focus_index);
            let prefix = if action == rollback_action {
                "stage-row-rollback"
            } else {
                "stage-row-jump"
            };
            tail_action_button(
                prefix,
                row_key,
                tail_label.into(),
                action,
                task_id,
                focused,
                pending,
                theme,
                cx,
            )
        });
        let row = div()
            .id(("stage-popover-row", row_key))
            .h(px(30.0))
            .px_2()
            .rounded(px(5.0))
            .flex()
            .items_center()
            .gap_1p5()
            .when(is_current, |el| el.bg(theme.surface_hover))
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
            .child(div().flex_1())
            .child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(theme.font_px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(status_color)
                    .child(status_text),
            )
            .child(
                div()
                    .w(px(46.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_end()
                    .when_some(tail_button, gpui::ParentElement::child),
            );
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
                                if has_previous_done(task, stage) {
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
    .with_priority(1)
}
