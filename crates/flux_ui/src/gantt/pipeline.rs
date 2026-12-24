use super::layout::{
    GANTT_BAR_PADDING_X, SEGMENT_INSET_X, TimelineRenderCtx, f32_from_i64, f32_from_usize,
    timeline_date_at_x,
};
use crate::workspace::WorkspaceView;
use flux_core::{CivilDate, StageKey, StageState, Task};
use gpui::{
    Context, Div, FontWeight, Hsla, MouseButton, SharedString, Stateful, div, prelude::*, px,
};
use std::rc::Rc;

pub(super) fn compute_pipeline_bar_bounds(task: &Task, today: CivilDate) -> (CivilDate, CivilDate) {
    let (mut start, mut end) = task
        .scheduled_dates()
        .map_or((today, today), |(s, e)| (s, e.max(s)));
    for stage in &task.stages {
        if stage.skipped {
            continue;
        }
        if stage.stage_key != StageKey::Release
            && let Some(ready) = stage.ready_date()
        {
            start = start.min(ready);
            // Waiting occupies `(ready, started)`; the ready day already belongs
            // to the previous stage's completion day.
            let wait_end = if let Some(started) = stage.started_date() {
                started.add_days(-1)
            } else if stage.state() == StageState::Waiting {
                today
            } else {
                ready
            };
            end = end.max(wait_end);
        }
        if let Some(started) = stage.started_date() {
            start = start.min(started);
            // Active work includes its completion day; `today` is included while in progress.
            let stage_end = stage.completed_date().unwrap_or(today).max(started);
            end = end.max(stage_end);
        }
    }
    (start, end.max(start))
}

#[derive(Clone, Copy)]
pub(super) struct StageActiveSpan {
    pub(super) start_day: f32,
    pub(super) end_day_exclusive: f32,
}

/// Computes fractional day spans for active stage blocks.
///
/// A stage's start and end dates are both inclusive. Normally each stage owns
/// whole day cells, but when the next stage starts on the same day the previous
/// one ends, both stages include that boundary day; that shared cell is split
/// evenly between them so every adjacent block keeps the same visual gutter.
pub(super) fn stage_active_spans(
    task: &Task,
    bar_start: CivilDate,
    today: CivilDate,
) -> Vec<Option<StageActiveSpan>> {
    let ranges: Vec<Option<(i64, i64)>> = task
        .stages
        .iter()
        .map(|stage| {
            if stage.skipped {
                return None;
            }
            let started = stage.started_date()?;
            let days = stage.active_calendar_days(today).max(1);
            let start = bar_start.days_between(started);
            Some((start, start + days - 1))
        })
        .collect();

    let shared_fraction = |day: i64, index: usize, from_end: bool| -> f32 {
        let mut position = 0_usize;
        let mut count = 0_usize;
        for (idx, range) in ranges.iter().enumerate() {
            if let Some((start, end)) = *range
                && start <= day
                && day <= end
            {
                if idx < index {
                    position += 1;
                }
                count += 1;
            }
        }
        if count <= 1 {
            return 0.0;
        }
        let numerator = if from_end {
            count - 1 - position
        } else {
            position
        };
        f32_from_usize(numerator) / f32_from_usize(count)
    };

    ranges
        .iter()
        .enumerate()
        .map(|(index, range)| {
            let (start, end) = (*range)?;
            let start_fraction = shared_fraction(start, index, false);
            let end_fraction = shared_fraction(end, index, true);
            Some(StageActiveSpan {
                start_day: f32_from_i64(start) + start_fraction,
                end_day_exclusive: f32_from_i64(end + 1) - end_fraction,
            })
        })
        .collect()
}

#[allow(clippy::too_many_lines)]
pub(super) fn build_pipeline_fills(
    ctx: &TimelineRenderCtx<'_>,
    task: &Task,
    bar_start: CivilDate,
    bar_left: f32,
    visible_left: f32,
    cx: &mut Context<'_, WorkspaceView>,
) -> Vec<Stateful<Div>> {
    let TimelineRenderCtx {
        view,
        timeline_start,
        day_width,
        timeline_viewport_width,
        today,
        theme,
        ..
    } = *ctx;
    let visible_right = visible_left + timeline_viewport_width;
    let calendar = view.calendar.as_ref();
    let origin_x = &view.timeline_origin_x;
    let white: Hsla = theme.on_accent;
    let task_id = task.id;
    let active_spans = stage_active_spans(task, bar_start, today);
    let compact_ribbon = day_width < 12.0;
    let bar_pad_x = if compact_ribbon {
        0.0
    } else {
        GANTT_BAR_PADDING_X
    };
    let seg_inset_x = if compact_ribbon { 0.0 } else { SEGMENT_INSET_X };
    let mut views: Vec<Stateful<Div>> = Vec::new();
    for (stage_index, stage) in task.stages.iter().enumerate() {
        if stage.skipped {
            continue;
        }

        if stage.stage_key != StageKey::Release
            && let Some(ready) = stage.ready_date()
        {
            // Waiting starts the day after the previous stage completed and
            // ends the day before this stage started (or through today while waiting).
            let wait_start = ready.add_days(1);
            // Geometry stays calendar-continuous across weekends; the label
            // reports workdays only.
            let calendar_days = stage.wait_calendar_days(today);
            let workdays = stage.wait_workdays(today, calendar, task.project_id);
            let rest_only = workdays <= 0;
            if calendar_days > 0 {
                let left = f32_from_i64(bar_start.days_between(wait_start)) * day_width
                    + bar_pad_x
                    + seg_inset_x;
                let min_wait_w = if compact_ribbon {
                    1.0
                } else {
                    day_width.clamp(1.0, 4.0)
                };
                let width =
                    (f32_from_i64(calendar_days) * day_width - seg_inset_x * 2.0).max(min_wait_w);
                let seg_abs_left = bar_left + left;
                let clipped_left = (visible_left - seg_abs_left).max(0.0);
                let clipped_right = (seg_abs_left + width - visible_right).max(0.0);
                let visible_width = (width - clipped_left - clipped_right).max(0.0);
                let (wait_label, is_compact_wait): (Option<String>, bool) =
                    if compact_ribbon || workdays <= 0 {
                        (None, true)
                    } else if visible_width >= 64.0 {
                        (Some(format!("等待{workdays}天")), false)
                    } else if visible_width >= 40.0 {
                        (
                            Some(format!("等{workdays}天")),
                            clipped_left == 0.0 && clipped_right == 0.0,
                        )
                    } else {
                        (None, true)
                    };
                let stage_id = stage.id;
                let fill_id = u64::try_from(stage_id.as_i64()).unwrap_or(0);
                let origin_cell = Rc::clone(origin_x);
                let wait_bg = if compact_ribbon {
                    theme
                        .warning
                        .fill
                        .opacity(if rest_only { 0.10 } else { 0.34 })
                } else {
                    theme.warning.fill.opacity(if rest_only {
                        if theme.is_dark { 0.05 } else { 0.035 }
                    } else if theme.is_dark {
                        0.16
                    } else {
                        0.12
                    })
                };
                views.push(
                    div()
                        .id(("wait-fill", fill_id))
                        .absolute()
                        .top(px(if compact_ribbon { 0.0 } else { 2.0 }))
                        .left(px(left))
                        .w(px(width))
                        .when(compact_ribbon, gpui::Styled::h_full)
                        .when(!compact_ribbon, |el| {
                            el.h(px(20.0))
                                .rounded(px(4.0))
                                .border_1()
                                .border_dashed()
                                .border_color(theme.warning.text.opacity(if rest_only {
                                    0.26
                                } else {
                                    0.58
                                }))
                        })
                        .bg(wait_bg)
                        .overflow_hidden()
                        .flex()
                        .items_center()
                        .when(is_compact_wait, gpui::Styled::justify_center)
                        .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                            this.set_hovered_wait_stage(task_id, stage_id, *hovered, window, cx);
                        }))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                                if event.click_count >= 2 {
                                    cx.stop_propagation();
                                    this.open_stage_wait_editor(task_id, stage_id, window, cx);
                                }
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                                cx.stop_propagation();
                                let date = timeline_date_at_x(
                                    origin_cell.get(),
                                    f32::from(event.position.x),
                                    timeline_start,
                                    day_width,
                                );
                                this.open_stage_context_menu(
                                    task_id,
                                    stage_id,
                                    true,
                                    date,
                                    event.position,
                                    cx,
                                );
                            }),
                        )
                        .when_some(wait_label, |el, text| {
                            let mut label_wrap = div()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left(px(clipped_left))
                                .w(px(visible_width))
                                .overflow_hidden()
                                .flex()
                                .items_center();
                            label_wrap = if is_compact_wait {
                                label_wrap.justify_center().px_1()
                            } else {
                                label_wrap.justify_start().pl(px(6.0)).pr_1()
                            };
                            el.child(
                                label_wrap.child(
                                    div()
                                        .min_w_0()
                                        .max_w_full()
                                        .truncate()
                                        .text_size(theme.font_px(11.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme.warning.text)
                                        .child(text),
                                ),
                            )
                        }),
                );
            }
        }

        if let Some(span) = active_spans.get(stage_index).copied().flatten() {
            let min_seg_w = if compact_ribbon {
                1.0
            } else {
                day_width.clamp(1.0, 4.0)
            };
            let left = span.start_day * day_width + bar_pad_x + seg_inset_x;
            let width = ((span.end_day_exclusive - span.start_day) * day_width - seg_inset_x * 2.0)
                .max(min_seg_w);
            let stage_color: Hsla = theme.stage_pair(stage.stage_key).fill;
            let done_stage_color: Hsla = Hsla {
                h: stage_color.h,
                s: (stage_color.s * 0.72).clamp(0.0, 1.0),
                l: if theme.is_dark {
                    (stage_color.l * 0.86).clamp(0.18, 0.42)
                } else {
                    (stage_color.l * 0.94).clamp(0.22, 0.42)
                },
                a: 1.0,
            };
            let is_active = stage.state() == StageState::InProgress;
            let is_blocked = stage.state() == StageState::Blocked;
            let stage_id = stage.id;
            let fill_id = u64::try_from(stage_id.as_i64()).unwrap_or(0);
            let origin_cell = Rc::clone(origin_x);
            let mut block = div()
                .id(("stage-fill", fill_id))
                .absolute()
                .top(px(if compact_ribbon { 0.0 } else { 2.0 }))
                .left(px(left))
                .w(px(width))
                .when(compact_ribbon, gpui::Styled::h_full)
                .when(!compact_ribbon, |el| {
                    el.h(px(20.0))
                        .rounded(px(4.0))
                        .border_1()
                        .border_color(if is_blocked {
                            theme.danger
                        } else if is_active {
                            white.opacity(0.88)
                        } else {
                            white.opacity(0.14)
                        })
                })
                .bg(if is_blocked {
                    theme.danger.opacity(0.82)
                } else if is_active {
                    stage_color
                } else {
                    done_stage_color
                })
                .overflow_hidden()
                .flex()
                .items_center()
                .when(is_active, gpui::Styled::cursor_grab)
                .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                    this.set_hovered_stage(task_id, stage_id, *hovered, window, cx);
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                        if event.click_count >= 2 {
                            cx.stop_propagation();
                            this.open_stage_editor(task_id, stage_id, window, cx);
                        } else if is_active {
                            cx.stop_propagation();
                            this.dismiss_overlays(cx);
                            this.select_task(task_id, cx);
                            window.focus(&this.focus_handle, cx);
                            this.start_stage_drag(
                                task_id,
                                stage_id,
                                f32::from(event.position.x),
                                cx,
                            );
                        }
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                        cx.stop_propagation();
                        let date = timeline_date_at_x(
                            origin_cell.get(),
                            f32::from(event.position.x),
                            timeline_start,
                            day_width,
                        );
                        this.open_stage_context_menu(
                            task_id,
                            stage_id,
                            false,
                            date,
                            event.position,
                            cx,
                        );
                    }),
                );
            let seg_abs_left = bar_left + left;
            let clipped_left = (visible_left - seg_abs_left).max(0.0);
            let clipped_right = (seg_abs_left + width - visible_right).max(0.0);
            let visible_width = (width - clipped_left - clipped_right).max(0.0);
            if !compact_ribbon && visible_width >= 24.0 {
                let label: SharedString = if is_active && visible_width >= 46.0 {
                    format!("{}中", stage.stage_key.label()).into()
                } else {
                    SharedString::new_static(stage.stage_key.label())
                };
                let label_wrap = div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(clipped_left))
                    .w(px(visible_width))
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .justify_start()
                    .pl(px(6.0))
                    .pr_1();
                block = block.child(
                    label_wrap.child(
                        div()
                            .min_w_0()
                            .max_w_full()
                            .truncate()
                            .text_size(theme.font_px(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(white)
                            .child(label),
                    ),
                );
            }
            views.push(block);
        }
    }
    views
}

#[cfg(test)]
mod tests {
    use super::compute_pipeline_bar_bounds;
    use flux_core::{
        CivilDate, ProjectId, StageId, StageKey, Task, TaskId, TaskPriority, TaskSchedule,
        TaskStage, TaskStatus, unix_day_start,
    };

    #[test]
    fn ready_to_ship_does_not_extend_pipeline_bar_bounds() {
        let day1 = CivilDate::from_epoch_days(20_000);
        let day3 = day1.add_days(2);
        let today = day1.add_days(10);

        let task = Task {
            id: TaskId(1),
            project_id: ProjectId(1),
            group_id: None,
            release_id: None,
            title: "Task".into(),
            description: String::new(),
            assignees: Vec::new(),
            schedule: TaskSchedule::Scheduled {
                start_date: day1,
                end_date: day3,
            },
            completed_at: None,
            status: TaskStatus::Uat,
            priority: TaskPriority::P1,
            sort_order: 0,
            stages: vec![
                TaskStage {
                    id: StageId(1),
                    task_id: TaskId(1),
                    stage_key: StageKey::Uat,
                    sort_order: 4,
                    planned_end: None,
                    ready_at: None,
                    started_at: Some(unix_day_start(day1)),
                    completed_at: Some(unix_day_start(day3)),
                    skipped: false,
                    blocked: false,
                    wait_reason: None,
                    note: None,
                    assignees: Vec::new(),
                },
                TaskStage {
                    id: StageId(2),
                    task_id: TaskId(1),
                    stage_key: StageKey::Release,
                    sort_order: 5,
                    planned_end: None,
                    ready_at: Some(unix_day_start(day3)),
                    started_at: None,
                    completed_at: None,
                    skipped: false,
                    blocked: false,
                    wait_reason: None,
                    note: None,
                    assignees: Vec::new(),
                },
            ],
            milestones: Vec::new(),
            links: Vec::new(),
            links_raw_corrupted: None,
        };

        assert_eq!(compute_pipeline_bar_bounds(&task, today), (day1, day3));
    }
}
