use super::hover_card::expected_status_color_and_glow;
use super::layout::{
    CALENDAR_TRACK_HEIGHT, EXPECTED_NEAR_DAYS, GANTT_BAR_PADDING_X, GROUP_HEADER_HEIGHT,
    GROUP_MARGIN_Y, H_SCROLLBAR_HEIGHT, H_SCROLLBAR_THUMB_HEIGHT, MILESTONE_TRACK_HEIGHT,
    ProjectReleaseMilestone, ROW_HEIGHT, TimelineRenderCtx, WEEKDAY_LABELS, compute_month_spans,
    f32_from_i64, f32_from_usize, group_box_height, header_height_with_track, timeline_date_at_x,
};
use super::pipeline::{build_pipeline_fills, compute_pipeline_bar_bounds};
use crate::Theme;
use crate::workspace::{BarDragMode, DraggedGroup, DraggedTask, EditableField, WorkspaceView};
use flux_core::{
    CalendarSpan, CalendarSpanKind, CivilDate, DayKind, ExpectedDeliveryStatus, OverrideEffect,
    Task, TaskGroup,
};
use gpui::{
    Context, Div, FontWeight, Hsla, MouseButton, SharedString, Stateful, div, prelude::*, px, rgb,
};
use std::rc::Rc;
use std::sync::LazyLock;

/// Precomputed day header labels for all 31 days x 7 weekdays (`"01 一"` etc.).
static DAY_HEADER_LABELS: LazyLock<Vec<SharedString>> = LazyLock::new(|| {
    let mut labels = Vec::with_capacity(31 * 7);
    for day in 1..=31 {
        for weekday in WEEKDAY_LABELS {
            labels.push(format!("{day:02} {weekday}").into());
        }
    }
    labels
});

pub(super) fn render_timeline_group_box(
    ctx: &TimelineRenderCtx<'_>,
    group: &TaskGroup,
    tasks: &[&Task],
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let TimelineRenderCtx {
        total_days,
        day_width,
        theme,
        ..
    } = *ctx;
    let group_id = group.id;
    let raw_gid = u64::try_from(group_id.as_i64()).unwrap_or(0);
    let first_task_id = tasks.first().map(|t| t.id);
    let group_color: Hsla = rgb(group.color_hex).into();
    let box_height = group_box_height(tasks.len());
    let total_width = f32_from_usize(total_days) * day_width;

    // Transparent header strip across the timeline so weekend shading
    // and inner stage capsules stay completely unobstructed.
    let header_strip = div()
        .id(("timeline-group-header", raw_gid))
        .relative()
        .h(px(GROUP_HEADER_HEIGHT))
        .w(px(total_width))
        .flex_shrink_0()
        .border_b_1()
        .border_color(theme.grid_line)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _event, _window, cx| {
                cx.stop_propagation();
                this.select_group(group_id, cx);
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                cx.stop_propagation();
                this.open_group_context_menu(group_id, event.position, cx);
            }),
        )
        .when_some(first_task_id, |el, target_tid| {
            el.drag_over::<DraggedGroup>(move |style, _, _, _| {
                style.border_t_2().border_color(group_color)
            })
            .on_drop(
                cx.listener(move |this, dragged: &DraggedGroup, _window, cx| {
                    this.reorder_group(dragged.group_id, target_tid, false, cx);
                }),
            )
        });

    div()
        .relative()
        .my(px(GROUP_MARGIN_Y))
        .h(px(box_height))
        .w(px(total_width))
        .flex_shrink_0()
        .flex()
        .flex_col()
        .child(header_strip)
        .children(tasks.iter().map(|task| render_timeline_row(ctx, task, cx)))
}

#[allow(clippy::too_many_lines)]
pub(super) fn render_empty_timeline_row(
    ctx: &TimelineRenderCtx<'_>,
    visible_days: (usize, usize),
    release_dates: &[CivilDate],
    day_kinds: &[DayKind],
) -> Div {
    let TimelineRenderCtx {
        timeline_start,
        total_days,
        day_width,
        today,
        theme,
        ..
    } = *ctx;
    let release_color: Hsla = theme.release.fill;

    if day_width < 12.0 {
        let month_spans = compute_month_spans(timeline_start, total_days);
        let today_x = {
            let offset = timeline_start.days_between(today);
            (offset >= 0 && usize::try_from(offset).is_ok_and(|o| o < total_days))
                .then(|| (f32_from_i64(offset) + 0.5) * day_width - 0.75)
        };
        let release_xs: Vec<f32> = release_dates
            .iter()
            .filter_map(|date| {
                let offset = timeline_start.days_between(*date);
                (offset >= 0 && usize::try_from(offset).is_ok_and(|o| o < total_days)).then(|| {
                    let shift = if *date == today { 2.5 } else { -0.75 };
                    (f32_from_i64(offset) + 0.5) * day_width + shift
                })
            })
            .collect();
        return div()
            .relative()
            .size_full()
            .flex()
            .children(month_spans.into_iter().map(|(_, _, count)| {
                div()
                    .w(px(f32_from_usize(count) * day_width))
                    .h_full()
                    .flex_shrink_0()
                    .border_r_1()
                    .border_color(theme.border.opacity(0.45))
            }))
            .when_some(today_x, |el, x| {
                el.child(
                    div()
                        .absolute()
                        .top_0()
                        .left(px(x))
                        .w(px(1.5))
                        .h_full()
                        .bg(theme.accent.opacity(0.55)),
                )
            })
            .children(release_xs.into_iter().map(|x| {
                div()
                    .absolute()
                    .top_0()
                    .left(px(x))
                    .w(px(1.5))
                    .h_full()
                    .bg(release_color.opacity(0.55))
            }));
    }

    let (first_day, end_day) = visible_days;
    div()
        .size_full()
        .flex()
        .when(first_day > 0, |el| {
            el.child(
                div()
                    .w(px(f32_from_usize(first_day) * day_width))
                    .h_full()
                    .flex_shrink_0(),
            )
        })
        .children((first_day..end_day).map(|offset| {
            let date = timeline_start.add_days(i64::try_from(offset).unwrap_or(0));
            let is_today = date == today;
            let is_release = release_dates.contains(&date);
            let day_kind = day_kinds.get(offset).unwrap_or(&DayKind::Workday);
            let day_tint = (!is_today && !is_release)
                .then(|| theme.day_kind_bg(day_kind))
                .flatten();
            let is_week_start = date.weekday_monday_zero() == 0;

            div()
                .relative()
                .w(px(day_width))
                .h_full()
                .flex_shrink_0()
                .when_some(day_tint, gpui::Styled::bg)
                .when(is_release && !is_today, |el| {
                    el.bg(release_color.opacity(0.045))
                })
                .when(is_week_start, |el| {
                    el.child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .w(px(1.0))
                            .h_full()
                            .bg(theme.border.opacity(0.55)),
                    )
                })
                .when(is_today, |el| {
                    el.bg(theme.accent.opacity(0.06)).child(
                        div()
                            .mx_auto()
                            .w(px(1.5))
                            .h_full()
                            .bg(theme.accent.opacity(0.55)),
                    )
                })
                .when(is_release, |el| {
                    el.child(
                        div()
                            .absolute()
                            .top_0()
                            .left(px(day_width * 0.5 + if is_today { 2.5 } else { -0.75 }))
                            .w(px(1.5))
                            .h_full()
                            .bg(release_color.opacity(0.55)),
                    )
                })
        }))
}

#[allow(clippy::too_many_lines)]
#[allow(clippy::too_many_arguments)]
pub(super) fn render_timeline_header(
    ctx: &TimelineRenderCtx<'_>,
    timeline_scroll_left: f32,
    timeline_viewport_w: f32,
    visible_days: (usize, usize),
    releases: &[ProjectReleaseMilestone],
    day_kinds: &[DayKind],
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let TimelineRenderCtx {
        timeline_start,
        total_days,
        day_width,
        today,
        theme,
        ..
    } = *ctx;
    let month_spans = compute_month_spans(timeline_start, total_days);
    let is_day_scale = day_width >= 48.0;
    let is_week_scale = !is_day_scale && day_width >= 12.0;

    let scrolled_x = (-timeline_scroll_left).max(0.0);
    let top_row_items: Vec<(Option<String>, f32, f32)> = if is_day_scale || is_week_scale {
        let mut items = Vec::with_capacity(month_spans.len());
        let mut cursor_x = 0.0_f32;
        for &(year, month, count) in &month_spans {
            let span_width = f32_from_usize(count) * day_width;
            let visible_start = scrolled_x.max(cursor_x);
            let visible_width = (cursor_x + span_width - visible_start).max(0.0);
            let label = if visible_width >= 66.0 {
                Some(format!("{year:04}-{month:02}"))
            } else if visible_width >= 30.0 {
                Some(format!("{month}月"))
            } else {
                None
            };
            let label_reserve = if visible_width >= 66.0 { 72.0 } else { 36.0 };
            let sticky_offset =
                (scrolled_x - cursor_x).clamp(0.0, (span_width - label_reserve).max(0.0));
            items.push((label, span_width, sticky_offset));
            cursor_x += span_width;
        }
        items
    } else {
        // Month view: top row shows years, bottom row shows months.
        let mut year_spans: Vec<(i32, usize)> = Vec::new();
        for &(year, _, count) in &month_spans {
            if let Some(last) = year_spans.last_mut()
                && last.0 == year
            {
                last.1 += count;
            } else {
                year_spans.push((year, count));
            }
        }
        let mut items = Vec::with_capacity(year_spans.len());
        let mut cursor_x = 0.0_f32;
        for (year, count) in year_spans {
            let span_width = f32_from_usize(count) * day_width;
            let visible_start = scrolled_x.max(cursor_x);
            let visible_width = (cursor_x + span_width - visible_start).max(0.0);
            let label = (visible_width >= 44.0).then(|| format!("{year}年"));
            let sticky_offset = (scrolled_x - cursor_x).clamp(0.0, (span_width - 56.0).max(0.0));
            items.push((label, span_width, sticky_offset));
            cursor_x += span_width;
        }
        items
    };

    let today_offset = {
        let offset = timeline_start.days_between(today);
        (offset >= 0 && usize::try_from(offset).is_ok_and(|o| o < total_days)).then_some(offset)
    };
    let today_x = today_offset.map(|offset| (f32_from_i64(offset) + 0.5) * day_width);

    let release_fill: Hsla = theme.release.fill;
    let release_text: Hsla = theme.release.text;
    let placed_flags = plan_release_flags(
        releases,
        timeline_start,
        total_days,
        day_width,
        timeline_scroll_left,
        timeline_viewport_w,
        theme,
    );

    let bottom_row = if is_day_scale {
        let (first_day, end_day) = visible_days;
        div()
            .flex_1()
            .flex()
            .when(first_day > 0, |el| {
                el.child(
                    div()
                        .w(px(f32_from_usize(first_day) * day_width))
                        .h_full()
                        .flex_shrink_0(),
                )
            })
            .children((first_day..end_day).map(|offset| {
                let date = timeline_start.add_days(i64::try_from(offset).unwrap_or(0));
                let is_today = date == today;
                let is_release = releases.iter().any(|m| m.date == date);
                let day_kind = day_kinds.get(offset).unwrap_or(&DayKind::Workday);
                let day_tint = (!is_today && !is_release)
                    .then(|| theme.day_kind_bg(day_kind))
                    .flatten();
                let weekday_idx = usize::from(date.weekday_monday_zero());
                let label_index = usize::from(date.day().saturating_sub(1)) * 7 + weekday_idx;
                let label = DAY_HEADER_LABELS
                    .get(label_index)
                    .cloned()
                    .unwrap_or_else(|| {
                        let wd = WEEKDAY_LABELS.get(weekday_idx).copied().unwrap_or("");
                        format!("{:02} {wd}", date.day()).into()
                    });

                div()
                    .w(px(day_width))
                    .h_full()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when_some(day_tint, gpui::Styled::bg)
                    .when(is_release && !is_today, |el| {
                        el.bg(release_fill.opacity(0.08))
                    })
                    .child(
                        div()
                            .px_1()
                            .rounded_sm()
                            .whitespace_nowrap()
                            .text_size(theme.font_px(11.0))
                            .font_weight(if is_today || is_release {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .bg(if is_today {
                                theme.accent_fill
                            } else if is_release {
                                release_fill.opacity(0.16)
                            } else {
                                gpui::transparent_black()
                            })
                            .text_color(if is_today {
                                theme.on_accent
                            } else if is_release {
                                release_text
                            } else {
                                match day_kind {
                                    DayKind::Weekend => theme.text_muted,
                                    DayKind::Holiday { .. } | DayKind::ManualRest { .. } => {
                                        theme.holiday.text
                                    }
                                    DayKind::MakeupWorkday { .. } => theme.makeup.text,
                                    DayKind::Overtime { .. } => theme.overtime.text,
                                    DayKind::Workday => theme.text_primary,
                                }
                            })
                            .child(label),
                    )
            }))
    } else if is_week_scale {
        // Week view: group into Monday-aligned weekly cells with readable date ranges.
        let mut week_spans: Vec<(CivilDate, CivilDate, usize, bool)> = Vec::new();
        let mut cursor = 0_usize;
        while cursor < total_days {
            let start = timeline_start.add_days(i64::try_from(cursor).unwrap_or(0));
            let days_to_sunday = 7 - usize::from(start.weekday_monday_zero());
            let count = days_to_sunday.min(total_days - cursor);
            let end = start.add_days(i64::try_from(count.saturating_sub(1)).unwrap_or(0));
            let contains_today = today >= start && today <= end;
            week_spans.push((start, end, count, contains_today));
            cursor += count;
        }

        div()
            .relative()
            .flex_1()
            .flex()
            .children(
                week_spans
                    .into_iter()
                    .map(|(start, end, count, contains_today)| {
                        let span_width = f32_from_usize(count) * day_width;
                        let label = if span_width >= 82.0 {
                            format!(
                                "{:02}/{:02}–{:02}/{:02}",
                                start.month(),
                                start.day(),
                                end.month(),
                                end.day()
                            )
                        } else if span_width >= 40.0 {
                            format!("{:02}/{:02}", start.month(), start.day())
                        } else {
                            String::new()
                        };

                        div()
                            .w(px(span_width))
                            .h_full()
                            .pl(px(6.0))
                            .pr_1()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .border_r_1()
                            .border_color(theme.grid_line)
                            .overflow_hidden()
                            .child(
                                div()
                                    .whitespace_nowrap()
                                    .text_size(theme.font_px(11.0))
                                    .font_weight(if contains_today {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if contains_today {
                                        theme.accent_text
                                    } else {
                                        theme.text_secondary
                                    })
                                    .child(label),
                            )
                    }),
            )
            .when_some(today_x, |el, x| {
                el.child(
                    div()
                        .absolute()
                        .bottom(px(2.0))
                        .left(px(x - 3.0))
                        .size(px(6.0))
                        .rounded_full()
                        .bg(theme.accent_fill),
                )
            })
    } else {
        // Month view: clean monthly cells with a subtle dot indicator for today.
        div()
            .relative()
            .flex_1()
            .flex()
            .children(month_spans.into_iter().map(|(year, month, count)| {
                let span_width = f32_from_usize(count) * day_width;
                let is_current_month = year == today.year() && month == today.month();
                let label = if span_width >= 36.0 {
                    format!("{month}月")
                } else {
                    String::new()
                };
                div()
                    .w(px(span_width))
                    .h_full()
                    .pl(px(8.0))
                    .pr_1()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .border_r_1()
                    .border_color(theme.border.opacity(0.6))
                    .overflow_hidden()
                    .child(
                        div()
                            .whitespace_nowrap()
                            .text_size(theme.font_px(11.0))
                            .font_weight(if is_current_month {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if is_current_month {
                                theme.accent_text
                            } else {
                                theme.text_secondary
                            })
                            .child(label),
                    )
            }))
            .when_some(today_x, |el, x| {
                el.child(
                    div()
                        .absolute()
                        .bottom(px(2.0))
                        .left(px(x - 3.0))
                        .size(px(6.0))
                        .rounded_full()
                        .bg(theme.accent_fill),
                )
            })
    };

    div()
        .relative()
        .h(px(header_height_with_track(true)))
        .flex()
        .flex_col()
        .bg(theme.sidebar)
        .child(
            div()
                .h(px(22.0))
                .flex()
                .border_b_1()
                .border_color(theme.grid_line)
                .children(
                    top_row_items
                        .into_iter()
                        .map(|(label, span_width, sticky_offset)| {
                            div()
                                .w(px(span_width))
                                .h_full()
                                .pl(px(8.0 + sticky_offset))
                                .pr_1()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .border_r_1()
                                .border_color(theme.border)
                                .overflow_hidden()
                                .when_some(label, |el, text| {
                                    el.child(
                                        div()
                                            .whitespace_nowrap()
                                            .text_size(theme.font_px(11.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme.text_secondary)
                                            .child(text),
                                    )
                                })
                        }),
                ),
        )
        .child(bottom_row)
        .child(
            div()
                .relative()
                .h(px(MILESTONE_TRACK_HEIGHT))
                .w_full()
                .border_t_1()
                .border_color(theme.grid_line)
                .children(placed_flags.into_iter().map(|flag| {
                    let project_id = ctx.view.selected_project_id;
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(px(flag.left))
                        .h_full()
                        .child(
                            div()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left(px(flag.anchor_x - flag.left))
                                .w(px(1.5))
                                .bg(release_fill.opacity(0.55)),
                        )
                        .child(
                            div()
                                .id(("release-flag", flag.key))
                                .absolute()
                                .top(px(1.0))
                                .left_0()
                                .h(px(18.0))
                                .px_1p5()
                                .rounded_full()
                                .bg(release_fill)
                                .shadow_sm()
                                .flex()
                                .items_center()
                                .whitespace_nowrap()
                                .text_size(theme.font_px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.on_accent)
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _event, _window, cx| {
                                        cx.stop_propagation();
                                        if let Some(project_id) = project_id {
                                            this.open_project_inspector(project_id, cx);
                                        }
                                    }),
                                )
                                .child(flag.label),
                        )
                })),
        )
}

struct PlacedFlag {
    key: usize,
    anchor_x: f32,
    left: f32,
    right: f32,
    primary_label: SharedString,
    label: SharedString,
    total_count: u32,
}

fn layout_flag_bounds(anchor_x: f32, width: f32, min_left: f32, max_right: f32) -> (f32, f32) {
    let right = (anchor_x + width - 10.0).min(max_right);
    let left = (anchor_x - 10.0).min(right - width).max(min_left);
    let final_right = (left + width).min(max_right);
    (left, final_right)
}

fn estimate_release_flag_width(label: &str, font_px: f32) -> f32 {
    let mut width = 0.0_f32;
    for ch in label.chars() {
        width += if ch.is_ascii() {
            font_px * 0.65
        } else {
            font_px * 1.08
        };
    }
    width + 22.0
}

fn plan_release_flags(
    releases: &[ProjectReleaseMilestone],
    timeline_start: CivilDate,
    total_days: usize,
    day_width: f32,
    timeline_scroll_left: f32,
    viewport_w: f32,
    theme: Theme,
) -> Vec<PlacedFlag> {
    let scrolled_x = (-timeline_scroll_left).max(0.0);
    let viewport_w = viewport_w.max(120.0);
    let min_left = scrolled_x + 4.0;
    let max_right = (scrolled_x + viewport_w - 4.0).max(min_left + 24.0);
    let font_px = f32::from(theme.font_px(11.0));
    let mut sorted: Vec<(CivilDate, f32, SharedString)> = releases
        .iter()
        .filter_map(|milestone| {
            let offset = timeline_start.days_between(milestone.date);
            if offset < 0 {
                return None;
            }
            let offset_usize = usize::try_from(offset).ok()?;
            if offset_usize >= total_days {
                return None;
            }
            let x = (f32_from_i64(offset) + 0.5) * day_width;
            if x + 2.0 < scrolled_x || x - 2.0 > scrolled_x + viewport_w {
                return None;
            }
            Some((milestone.date, x, milestone.label.clone()))
        })
        .collect();
    sorted.sort_by(|a, b| a.1.total_cmp(&b.1));

    let mut placed: Vec<PlacedFlag> = Vec::new();
    for (index, (_date, anchor_x, label)) in sorted.into_iter().enumerate() {
        let width = estimate_release_flag_width(&label, font_px);
        let (left, right) = layout_flag_bounds(anchor_x, width, min_left, max_right);
        if let Some(top) = placed.last_mut()
            && left < top.right + 4.0
        {
            top.total_count += 1;
            top.label = format!("{} +{}", top.primary_label, top.total_count - 1).into();
            let merged_width = estimate_release_flag_width(&top.label, font_px);
            let (new_left, new_right) =
                layout_flag_bounds(top.anchor_x, merged_width, min_left, max_right);
            top.left = new_left;
            top.right = new_right;
            while placed.len() >= 2 {
                let last_index = placed.len() - 1;
                let overlap = {
                    let prev = &placed[last_index - 1];
                    let last = &placed[last_index];
                    last.left < prev.right + 4.0
                };
                if !overlap {
                    break;
                }
                let Some(last) = placed.pop() else {
                    break;
                };
                let Some(prev) = placed.last_mut() else {
                    placed.push(last);
                    break;
                };
                prev.total_count += last.total_count;
                prev.label = format!("{} +{}", prev.primary_label, prev.total_count - 1).into();
                let merged_width = estimate_release_flag_width(&prev.label, font_px);
                let (new_left, new_right) =
                    layout_flag_bounds(prev.anchor_x, merged_width, min_left, max_right);
                prev.left = new_left;
                prev.right = new_right;
            }
        } else {
            placed.push(PlacedFlag {
                key: index,
                anchor_x,
                left,
                right,
                primary_label: label.clone(),
                label,
                total_count: 1,
            });
        }
    }
    placed
}

#[allow(clippy::too_many_lines)]
pub(super) fn render_timeline_row(
    ctx: &TimelineRenderCtx<'_>,
    task: &Task,
    cx: &mut Context<'_, WorkspaceView>,
) -> Stateful<Div> {
    let TimelineRenderCtx {
        view,
        timeline_start,
        total_days,
        day_width,
        today,
        theme,
        task_overrides,
        calendar_overrides,
        timeline_viewport_width: _,
    } = *ctx;
    let task_id = task.id;
    let raw_id = u64::try_from(task_id.as_i64()).unwrap_or(0);
    let is_selected = view.is_task_selected(task_id);
    let highlighted_cell_date = view
        .date_cell_menu()
        .filter(|menu| menu.task_id == task_id)
        .map(|menu| menu.date)
        .or_else(|| {
            view.expected_marker_drag()
                .filter(|drag| drag.task_id == task_id)
                .map(|drag| drag.current_date)
        });
    let selected_cell_offset = highlighted_cell_date.and_then(|date| {
        let offset = timeline_start.days_between(date);
        (offset >= 0 && usize::try_from(offset).is_ok_and(|o| o < total_days)).then_some(offset)
    });
    let color_idx = usize::try_from(task_id.as_i64().rem_euclid(6)).unwrap_or(0);
    let bar_color: Hsla = theme.gantt_bar_color(color_idx);
    let can_drag_bar = task.status != flux_core::TaskStatus::Done;
    let drag_preview = view
        .bar_drag()
        .filter(|drag| drag.task_id == task_id && can_drag_bar);
    let stage_drag_preview = view.stage_drag().filter(|drag| drag.task_id == task_id);

    // Apply live drag previews onto a lightweight task clone so bar bounds,
    // stage spans, and wait blocks stay in exact sync while dragging.
    let preview_task_owned: Option<Task> = if drag_preview.is_some() || stage_drag_preview.is_some()
    {
        let mut cloned = task.clone();
        if let Some(drag) = drag_preview {
            cloned.start_date = drag.current_start;
            cloned.end_date = drag.current_end;
        }
        if let Some(drag) = stage_drag_preview
            && let Some(stage) = cloned.stages.iter_mut().find(|s| s.id == drag.stage_id)
        {
            stage.started_at = Some(flux_core::unix_day_start(drag.current_start) + 43_200);
        }
        Some(cloned)
    } else {
        None
    };
    let effective_task = preview_task_owned.as_ref().unwrap_or(task);

    let has_pipeline_segments = effective_task
        .stages
        .iter()
        .any(|stage| stage.started_date().is_some() || stage.ready_date().is_some());
    let track_color = theme.gantt_bar_track(bar_color, has_pipeline_segments);
    let bar_border_color = theme.gantt_bar_border(bar_color, has_pipeline_segments);
    let (bar_start_date, bar_end_date) = if has_pipeline_segments {
        compute_pipeline_bar_bounds(effective_task, today)
    } else {
        (
            effective_task.start_date,
            effective_task.end_date.max(effective_task.start_date),
        )
    };

    let start_offset = timeline_start.days_between(bar_start_date);
    let duration = bar_start_date.days_between(bar_end_date) + 1;
    // The capsule extends 5px beyond the date range on both sides so its inner
    // blocks keep a symmetric gap from the border and the left accent rail.
    let bar_left = f32_from_i64(start_offset) * day_width - GANTT_BAR_PADDING_X;
    let bar_width = (f32_from_i64(duration) * day_width + GANTT_BAR_PADDING_X * 2.0).max(20.0);
    let fill_width = bar_width * (f32::from(task.status.progress_percent()) / 100.0);

    let bar_label: SharedString = view
        .derived_gantt_cache
        .as_ref()
        .and_then(|cache| cache.bar_labels.get(&task_id))
        .cloned()
        .unwrap_or_else(|| super::format_bar_label(task));

    let launch_marker_left = task.expected_launch_date.and_then(|launch| {
        let offset = timeline_start.days_between(launch);
        if offset >= 0 && usize::try_from(offset).is_ok_and(|o| o < total_days) {
            Some((f32_from_i64(offset) + 0.5) * day_width - 1.5)
        } else {
            None
        }
    });
    let launch_color = if task.is_launch_at_risk() {
        theme.danger
    } else {
        theme.success
    };

    let visible_left = (-f32::from(view.timeline_h_scroll.offset().x)).max(0.0);
    let visible_right = visible_left + ctx.timeline_viewport_width;
    let bar_clipped_left = (visible_left - bar_left).max(0.0);
    let bar_clipped_right = (bar_left + bar_width - visible_right).max(0.0);
    let visible_bar_w = (bar_width - bar_clipped_left - bar_clipped_right).max(0.0);
    let fills = if has_pipeline_segments {
        build_pipeline_fills(
            ctx,
            effective_task,
            bar_start_date,
            bar_left,
            visible_left,
            cx,
        )
    } else {
        Vec::new()
    };
    let origin_cell_right = Rc::clone(&view.timeline_origin_x);

    let bar_drag_preview = if let Some(drag) = stage_drag_preview {
        let stage_label = effective_task
            .stages
            .iter()
            .find(|s| s.id == drag.stage_id)
            .map_or("阶段", |s| s.stage_key.label());
        Some(format!(
            "{stage_label}开始：{}",
            drag.current_start.format_short()
        ))
    } else {
        drag_preview.map(|drag| {
            format!(
                "{} → {} ({}天)",
                drag.current_start.format_short(),
                drag.current_end.format_short(),
                view.calendar.workdays_inclusive(
                    drag.current_start,
                    drag.current_end,
                    WorkspaceView::scope_for_task(task),
                )
            )
        })
    };

    let inline_bar_label = !has_pipeline_segments && bar_width >= 88.0;
    let show_outside_title = has_pipeline_segments || !inline_bar_label;
    let timeline_end =
        timeline_start.add_days(i64::try_from(total_days.saturating_sub(1)).unwrap_or(0));
    let task_override_items: &[usize] = task_overrides.get(&task_id).map_or(&[][..], Vec::as_slice);
    let task_override_overlays: Vec<Div> = task_override_items
        .iter()
        .filter_map(|&index| {
            let item = calendar_overrides.get(index)?;
            let start = item.start.max(timeline_start);
            let end = item.end.min(timeline_end);
            if end < start {
                return None;
            }
            let offset = timeline_start.days_between(start);
            let days = start.days_between(end) + 1;
            let (tint, strip) = match item.effect {
                OverrideEffect::Work => (
                    theme.overtime.fill.opacity(0.10),
                    theme.overtime.fill.opacity(0.65),
                ),
                OverrideEffect::Rest => (
                    theme.holiday.fill.opacity(0.10),
                    theme.holiday.fill.opacity(0.65),
                ),
            };
            Some(
                div()
                    .absolute()
                    .top_0()
                    .left(px(f32_from_i64(offset) * day_width))
                    .w(px(f32_from_i64(days) * day_width))
                    .h_full()
                    .bg(tint)
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .right_0()
                            .h(px(2.5))
                            .bg(strip),
                    ),
            )
        })
        .collect();
    div()
        .id(("timeline-row", raw_id))
        .relative()
        .w_full()
        .h(px(ROW_HEIGHT))
        .flex_shrink_0()
        .flex()
        .border_b_1()
        .border_color(theme.grid_line)
        .when(is_selected, |el| {
            el.bg(theme.surface_selected.opacity(0.65))
                .border_t_1()
                .border_b_1()
                .border_color(theme.accent.opacity(0.4))
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                cx.stop_propagation();
                this.dismiss_overlays(cx);
                this.select_task(task_id, cx);
                let start_x: f32 = event.position.x.into();
                this.start_timeline_pan(start_x, cx);
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                cx.stop_propagation();
                let date = timeline_date_at_x(
                    origin_cell_right.get(),
                    f32::from(event.position.x),
                    timeline_start,
                    day_width,
                );
                this.open_task_context_menu(task_id, date, event.position, cx);
            }),
        )
        .children(task_override_overlays)
        .child(
            div()
                .id(("gantt-bar", raw_id))
                .absolute()
                .top(px(7.0))
                .left(px(bar_left))
                .w(px(bar_width))
                .h(px(26.0))
                .rounded(px(6.0))
                .bg(track_color)
                .border_1()
                .border_color(bar_border_color)
                .overflow_hidden()
                .cursor_pointer()
                .on_hover(cx.listener(move |this, is_hovered: &bool, window, cx| {
                    this.set_hovered_timeline_task(task_id, *is_hovered, window, cx);
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        if event.click_count >= 2 {
                            this.dismiss_overlays(cx);
                            this.begin_task_cell_edit(task_id, EditableField::Title, window, cx);
                            return;
                        }
                        this.dismiss_overlays(cx);
                        this.select_task(task_id, cx);
                        if can_drag_bar {
                            let start_x: f32 = event.position.x.into();
                            this.start_bar_drag(task_id, BarDragMode::Move, start_x, cx);
                        }
                    }),
                )
                .when(!has_pipeline_segments, |el| {
                    el.child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .h_full()
                            .w(px(fill_width))
                            .bg(theme.gantt_bar_progress(bar_color)),
                    )
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .w(px(3.5))
                            .h_full()
                            .bg(bar_color),
                    )
                    .when(inline_bar_label && visible_bar_w >= 24.0, |el| {
                        let stick_right = bar_clipped_right > 0.0 && bar_clipped_left == 0.0;
                        let mut container = div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left(px(bar_clipped_left))
                            .w(px(visible_bar_w))
                            .overflow_hidden()
                            .flex()
                            .items_center();
                        container = if stick_right {
                            container.justify_end().pl_1p5().pr(px(6.0))
                        } else {
                            container.justify_start().pl(px(8.0)).pr_1p5()
                        };
                        el.child(
                            container.child(
                                div()
                                    .min_w_0()
                                    .max_w_full()
                                    .text_size(theme.font_px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.text_primary)
                                    .truncate()
                                    .child(bar_label),
                            ),
                        )
                    })
                    .when(can_drag_bar, |el| {
                        el.child(
                            div()
                                .id(("bar-resize-start", raw_id))
                                .absolute()
                                .top_0()
                                .left_0()
                                .w(px(7.0))
                                .h_full()
                                .cursor_ew_resize()
                                .hover(move |s| s.bg(theme.accent.opacity(0.28)))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(
                                        move |this, event: &gpui::MouseDownEvent, _window, cx| {
                                            cx.stop_propagation();
                                            this.start_bar_drag(
                                                task_id,
                                                BarDragMode::ResizeStart,
                                                f32::from(event.position.x),
                                                cx,
                                            );
                                        },
                                    ),
                                ),
                        )
                        .child(
                            div()
                                .id(("bar-resize-end", raw_id))
                                .absolute()
                                .top_0()
                                .right_0()
                                .w(px(7.0))
                                .h_full()
                                .cursor_ew_resize()
                                .hover(move |s| s.bg(theme.accent.opacity(0.28)))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(
                                        move |this, event: &gpui::MouseDownEvent, _window, cx| {
                                            cx.stop_propagation();
                                            this.start_bar_drag(
                                                task_id,
                                                BarDragMode::ResizeEnd,
                                                f32::from(event.position.x),
                                                cx,
                                            );
                                        },
                                    ),
                                ),
                        )
                    })
                })
                .when(has_pipeline_segments, |el| {
                    el.children(fills).child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .w(px(3.5))
                            .h_full()
                            .bg(bar_color),
                    )
                })
                .when(has_pipeline_segments && can_drag_bar, |el| {
                    el.child(
                        div()
                            .id(("bar-resize-start-pipe", raw_id))
                            .absolute()
                            .top_0()
                            .left_0()
                            .w(px(6.0))
                            .h_full()
                            .cursor_ew_resize()
                            .hover(move |s| s.bg(theme.accent.opacity(0.28)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(
                                    move |this, event: &gpui::MouseDownEvent, _window, cx| {
                                        cx.stop_propagation();
                                        this.start_bar_drag(
                                            task_id,
                                            BarDragMode::ResizeStart,
                                            f32::from(event.position.x),
                                            cx,
                                        );
                                    },
                                ),
                            ),
                    )
                    .child(
                        div()
                            .id(("bar-resize-end-pipe", raw_id))
                            .absolute()
                            .top_0()
                            .right_0()
                            .w(px(7.0))
                            .h_full()
                            .cursor_ew_resize()
                            .hover(move |s| s.bg(theme.accent.opacity(0.28)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(
                                    move |this, event: &gpui::MouseDownEvent, _window, cx| {
                                        cx.stop_propagation();
                                        this.start_bar_drag(
                                            task_id,
                                            BarDragMode::ResizeEnd,
                                            f32::from(event.position.x),
                                            cx,
                                        );
                                    },
                                ),
                            ),
                    )
                }),
        )
        .when(show_outside_title && bar_drag_preview.is_none(), |el| {
            let mut title_left = bar_left + bar_width + 8.0;
            if let Some(marker_x) = launch_marker_left
                && marker_x >= bar_left + bar_width - 2.0
                && marker_x <= title_left + 120.0
            {
                title_left = title_left.max(marker_x + 9.0);
            }
            el.child(
                div()
                    .absolute()
                    .top(px(11.0))
                    .left(px(title_left))
                    .h(px(18.0))
                    .max_w(px(180.0))
                    .overflow_hidden()
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(theme.font_px(12.0))
                            .text_color(theme.text_secondary)
                            .truncate()
                            .child(task.title.clone()),
                    ),
            )
        })
        .when_some(bar_drag_preview, |el, label| {
            el.child(
                div()
                    .absolute()
                    .top(px(9.0))
                    .left(px(bar_left + bar_width + 8.0))
                    .h(px(22.0))
                    .px_2()
                    .rounded(px(5.0))
                    .bg(theme.accent_fill)
                    .flex()
                    .items_center()
                    .whitespace_nowrap()
                    .text_size(theme.font_px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.on_accent)
                    .child(label),
            )
        })
        .when_some(selected_cell_offset, |el, offset| {
            el.child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(f32_from_i64(offset) * day_width))
                    .w(px(day_width))
                    .h_full()
                    .bg(theme.accent.opacity(0.10))
                    .border_1()
                    .border_color(theme.accent),
            )
        })
        .children(render_expected_delivery_markers(
            view,
            task,
            timeline_start,
            total_days,
            day_width,
            today,
            theme,
            cx,
        ))
        .when_some(launch_marker_left, |el, left| {
            el.child(
                div()
                    .absolute()
                    .top(px(4.0))
                    .left(px(left))
                    .w(px(3.0))
                    .h(px(ROW_HEIGHT - 8.0))
                    .rounded_full()
                    .bg(launch_color),
            )
        })
        .when(cx.has_active_drag(), |el| {
            let half_h = ROW_HEIGHT * 0.5;
            el.child(
                div()
                    .id(("timeline-drop-before", raw_id))
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(half_h))
                    .drag_over::<DraggedGroup>(move |style, _, _, _| {
                        style.border_t_2().border_color(theme.accent)
                    })
                    .drag_over::<DraggedTask>(move |style, _, _, _| {
                        style.border_t_2().border_color(theme.accent)
                    })
                    .on_drop(
                        cx.listener(move |this, dragged: &DraggedGroup, _window, cx| {
                            this.reorder_group(dragged.group_id, task_id, false, cx);
                        }),
                    )
                    .on_drop(
                        cx.listener(move |this, dragged: &DraggedTask, _window, cx| {
                            this.move_tasks_to_target(&dragged.task_ids, task_id, false, cx);
                        }),
                    ),
            )
            .child(
                div()
                    .id(("timeline-drop-after", raw_id))
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .h(px(half_h))
                    .drag_over::<DraggedGroup>(move |style, _, _, _| {
                        style.border_b_2().border_color(theme.accent)
                    })
                    .drag_over::<DraggedTask>(move |style, _, _, _| {
                        style.border_b_2().border_color(theme.accent)
                    })
                    .on_drop(
                        cx.listener(move |this, dragged: &DraggedGroup, _window, cx| {
                            this.reorder_group(dragged.group_id, task_id, true, cx);
                        }),
                    )
                    .on_drop(
                        cx.listener(move |this, dragged: &DraggedTask, _window, cx| {
                            this.move_tasks_to_target(&dragged.task_ids, task_id, true, cx);
                        }),
                    ),
            )
        })
}

#[allow(clippy::too_many_lines)]
pub(super) fn render_expected_delivery_markers(
    view: &WorkspaceView,
    task: &Task,
    timeline_start: CivilDate,
    total_days: usize,
    day_width: f32,
    today: CivilDate,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Vec<Stateful<Div>> {
    let task_id = task.id;
    let mut entries: Vec<(usize, CivilDate)> = Vec::new();
    for (stage_index, stage) in task.stages.iter().enumerate() {
        if stage.skipped {
            continue;
        }
        let Some(planned) = stage.planned_end else {
            continue;
        };
        let display_date = view
            .expected_marker_drag()
            .filter(|drag| drag.task_id == task_id && drag.stage_id == stage.id)
            .map_or(planned, |drag| drag.current_date);
        let offset = timeline_start.days_between(display_date);
        if offset >= 0 && usize::try_from(offset).is_ok_and(|offset| offset < total_days) {
            entries.push((stage_index, display_date));
        }
    }

    entries
        .iter()
        .enumerate()
        .filter_map(|(entry_index, (stage_index, display_date))| {
            let stage = task.stages.get(*stage_index)?;
            let planned = stage.planned_end?;
            let status = stage.expected_delivery_status(
                today,
                EXPECTED_NEAR_DAYS,
                &view.calendar,
                task.project_id,
            );
            let stage_color: Hsla = theme.stage_pair(stage.stage_key).text;
            let (status_color, glow) = expected_status_color_and_glow(status, stage_color, theme);
            let count = entries
                .iter()
                .filter(|(_, date)| date == display_date)
                .count()
                .max(1);
            let slot = entries
                .iter()
                .take(entry_index)
                .filter(|(_, date)| date == display_date)
                .count();
            let offset = timeline_start.days_between(*display_date);
            let slot_spacing = if count > 1 { 18.0 } else { 0.0 };
            let slot_offset =
                (f32_from_usize(slot) - (f32_from_usize(count) - 1.0) / 2.0) * slot_spacing;
            let left = (f32_from_i64(offset) + 0.5) * day_width + slot_offset - 12.0;
            let stage_id = stage.id;
            let display_date = *display_date;
            let marker_key = u64::try_from(stage_id.as_i64()).unwrap_or(0);
            let stem_opacity = match status {
                ExpectedDeliveryStatus::Overdue | ExpectedDeliveryStatus::NearDue => 0.7,
                _ => 0.45,
            };
            let delay_days = match status {
                ExpectedDeliveryStatus::Overdue => Some(
                    stage
                        .delivery_overdue_workdays(today, &view.calendar, task.project_id)
                        .max(1),
                ),
                ExpectedDeliveryStatus::DoneLate => Some(
                    stage
                        .delivery_completion_delta_workdays(&view.calendar, task.project_id)
                        .unwrap_or(0)
                        .saturating_neg()
                        .max(1),
                ),
                _ => None,
            };
            let mut pin_head = if let Some(days) = delay_days {
                div()
                    .relative()
                    .min_w(px(15.0))
                    .h(px(15.0))
                    .px(px(3.0))
                    .rounded_full()
                    .bg(status_color)
                    .border_1()
                    .border_color(theme.surface)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .text_size(px(9.0))
                            .line_height(px(10.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme.on_accent)
                            .child(format!("{days}")),
                    )
            } else {
                div()
                    .relative()
                    .size(px(14.0))
                    .rounded_full()
                    .bg(status_color)
                    .border_1()
                    .border_color(theme.surface)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .text_size(px(8.5))
                            .text_color(theme.on_accent)
                            .child("◆"),
                    )
            };
            if let Some(glow) = glow {
                pin_head = pin_head.shadow(vec![glow]);
            }
            Some(
                div()
                    .id(("expected-marker", marker_key))
                    .absolute()
                    .top(px(1.0))
                    .left(px(left))
                    .w(px(24.0))
                    .h(px(34.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .cursor_pointer()
                    .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                        this.set_hovered_expected_stage(task_id, stage_id, *hovered, window, cx);
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                            cx.stop_propagation();
                            let start_x: f32 = event.position.x.into();
                            this.start_expected_marker_drag(
                                task_id, stage_id, planned, start_x, cx,
                            );
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                            cx.stop_propagation();
                            this.open_task_context_menu(task_id, display_date, event.position, cx);
                        }),
                    )
                    .child(pin_head)
                    .child(
                        div()
                            .w(px(1.5))
                            .flex_1()
                            .rounded_full()
                            .bg(status_color.opacity(stem_opacity)),
                    ),
            )
        })
        .collect()
}

pub(super) fn render_timeline_horizontal_scrollbar(
    view: &WorkspaceView,
    total_timeline_width: f32,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let max_scroll = f32::from(view.timeline_h_scroll.max_offset().x).max(0.0);
    let current_scroll = (-f32::from(view.timeline_h_scroll.offset().x)).clamp(0.0, max_scroll);
    let ratio = if max_scroll > 0.0 {
        (current_scroll / max_scroll).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let viewport_est = (total_timeline_width - max_scroll).max(120.0);
    let thumb_fraction = (viewport_est / total_timeline_width.max(1.0)).clamp(0.08, 1.0);
    let left_pct = ratio * (1.0 - thumb_fraction);

    div()
        .h(px(H_SCROLLBAR_HEIGHT))
        .w_full()
        .px_1()
        .flex_shrink_0()
        .flex()
        .items_center()
        .bg(theme.sidebar)
        .border_t_1()
        .border_color(theme.grid_line)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|_this, _event, _window, cx| {
                cx.stop_propagation();
            }),
        )
        .child(
            div()
                .relative()
                .flex_1()
                .h(px(H_SCROLLBAR_THUMB_HEIGHT))
                .child(
                    div()
                        .id("timeline-h-scrollbar-thumb")
                        .absolute()
                        .top_0()
                        .left(gpui::relative(left_pct))
                        .w(gpui::relative(thumb_fraction))
                        .h(px(H_SCROLLBAR_THUMB_HEIGHT))
                        .rounded_full()
                        .bg(theme.text_muted.opacity(0.5))
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.text_muted.opacity(0.8)))
                        .active(move |s| s.bg(theme.text_secondary))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, event: &gpui::MouseDownEvent, _window, cx| {
                                cx.stop_propagation();
                                let start_x: f32 = event.position.x.into();
                                this.start_timeline_scrollbar_drag(start_x, cx);
                            }),
                        ),
                ),
        )
}

pub(super) fn render_calendar_track(
    ctx: &TimelineRenderCtx<'_>,
    timeline_scroll_left: f32,
    visible_days: (usize, usize),
    calendar_spans: &[CalendarSpan],
) -> Div {
    let TimelineRenderCtx {
        timeline_start,
        total_days,
        day_width,
        theme,
        ..
    } = *ctx;
    let last_offset = i64::try_from(total_days.saturating_sub(1)).unwrap_or(0);
    let (first_day, end_day) = visible_days;
    let visible_start = timeline_start.add_days(i64::try_from(first_day).unwrap_or(0));
    let visible_end =
        timeline_start.add_days(i64::try_from(end_day.saturating_sub(1)).unwrap_or(last_offset));
    let spans: Vec<(usize, &CalendarSpan)> = calendar_spans
        .iter()
        .enumerate()
        .filter(|(_, span)| span.end >= visible_start && span.start <= visible_end)
        .collect();

    let total_w = f32_from_usize(total_days) * day_width;
    let visible_left = (-timeline_scroll_left).max(0.0);
    let visible_right = visible_left + ctx.timeline_viewport_width;

    div()
        .relative()
        .h(px(CALENDAR_TRACK_HEIGHT))
        .w_full()
        .flex_shrink_0()
        .min_w_0()
        .overflow_hidden()
        .bg(theme.sidebar)
        .child(
            div()
                .absolute()
                .top_0()
                .left(px(timeline_scroll_left))
                .w(px(total_w))
                .h_full()
                .children(spans.into_iter().filter_map(|(index, span)| {
                    render_calendar_span(ctx, index, span, visible_left, visible_right)
                })),
        )
}

#[allow(clippy::too_many_lines)]
pub(super) fn render_calendar_span(
    ctx: &TimelineRenderCtx<'_>,
    index: usize,
    span: &CalendarSpan,
    visible_left: f32,
    visible_right: f32,
) -> Option<Stateful<Div>> {
    let TimelineRenderCtx {
        timeline_start,
        total_days,
        day_width,
        theme,
        ..
    } = *ctx;
    let start_offset = timeline_start.days_between(span.start);
    let end_offset = timeline_start.days_between(span.end);
    let total = i64::try_from(total_days).unwrap_or(i64::MAX);
    if end_offset < 0 || start_offset >= total {
        return None;
    }
    let clipped_start = start_offset.max(0);
    let clipped_end = end_offset.min(total.saturating_sub(1));
    if clipped_end < clipped_start {
        return None;
    }
    let visible_days = clipped_end - clipped_start + 1;
    let x = f32_from_i64(clipped_start) * day_width;
    let width = (f32_from_i64(visible_days) * day_width).max(day_width);
    let pair = theme.calendar_span_pair(span.kind);
    let is_single = span.calendar_days() == 1 || visible_days == 1;
    let is_event = span.kind == CalendarSpanKind::Event;
    let key = u64::try_from(index).unwrap_or(0);

    let container = div()
        .id(("calendar-span", key))
        .absolute()
        .top_0()
        .left(px(x))
        .w(px(width))
        .h_full();

    if day_width < 12.0 {
        return Some(
            container
                .flex()
                .items_center()
                .justify_center()
                .child(div().size(px(5.0)).rounded_full().bg(pair.fill)),
        );
    }

    if is_single {
        let label = single_day_span_label(span, day_width);
        return Some(
            container.flex().items_center().justify_center().child(
                div()
                    .h(px(16.0))
                    .px_1p5()
                    .rounded_full()
                    .border_1()
                    .border_color(if is_event {
                        pair.text.opacity(0.65)
                    } else {
                        pair.fill.opacity(0.85)
                    })
                    .bg(theme.surface)
                    .flex()
                    .items_center()
                    .justify_center()
                    .whitespace_nowrap()
                    .text_size(theme.font_px(10.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pair.text)
                    .child(label),
            ),
        );
    }

    let line_left = day_width * 0.5;
    let line_width = (width - day_width).max(0.0);
    let node_size = 6.0_f32;
    let node_top = (CALENDAR_TRACK_HEIGHT - node_size) * 0.5 - 0.5;
    let line_top = node_top + node_size * 0.5 - 0.75;
    let start_node_left = line_left - node_size * 0.5;
    let end_node_left = width - day_width * 0.5 - node_size * 0.5;
    let clipped_left = (visible_left - x).max(0.0);
    let clipped_right = (x + width - visible_right).max(0.0);
    let visible_width = (width - clipped_left - clipped_right).max(0.0);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let max_chars = (((visible_width - 26.0) / 11.0).max(1.0)) as usize;
    let show_label = visible_width >= 56.0;
    let label = shorten_chars(&span.name, max_chars.max(2));
    let mut view_el = container.child(
        div()
            .absolute()
            .top(px(line_top))
            .left(px(line_left))
            .w(px(line_width))
            .h(px(1.5))
            .rounded_full()
            .bg(pair.fill.opacity(0.55)),
    );
    for node_left in [start_node_left, end_node_left] {
        view_el = view_el.child(
            div()
                .absolute()
                .top(px(node_top))
                .left(px(node_left))
                .size(px(node_size))
                .rounded_full()
                .bg(pair.fill)
                .border_1()
                .border_color(theme.sidebar),
        );
    }
    if show_label {
        let label_chip = div()
            .px_1()
            .py(px(0.5))
            .rounded(px(3.0))
            .bg(theme.sidebar)
            .whitespace_nowrap()
            .text_size(theme.font_px(10.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(pair.text)
            .child(label);
        let label_layer = if clipped_left > 0.0 && clipped_right == 0.0 {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(clipped_left))
                .w(px(visible_width))
                .flex()
                .items_center()
                .justify_start()
                .pl(px(6.0))
                .child(label_chip)
        } else if clipped_right > 0.0 && clipped_left == 0.0 {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(0.0))
                .w(px(visible_width))
                .flex()
                .items_center()
                .justify_end()
                .pr(px(6.0))
                .child(label_chip)
        } else {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(clipped_left))
                .w(px(visible_width))
                .flex()
                .items_center()
                .justify_center()
                .child(label_chip)
        };
        view_el = view_el.child(label_layer);
    }
    Some(view_el)
}

pub(super) fn single_day_span_label(span: &CalendarSpan, day_width: f32) -> String {
    let max_chars = if day_width >= 46.0 {
        3
    } else if day_width >= 30.0 {
        2
    } else {
        1
    };
    let raw = match span.kind {
        CalendarSpanKind::MakeupWorkday | CalendarSpanKind::Overtime => {
            if span.name.chars().count() <= max_chars {
                span.name.clone()
            } else {
                match span.kind {
                    CalendarSpanKind::MakeupWorkday => "班".to_string(),
                    _ => "加".to_string(),
                }
            }
        }
        CalendarSpanKind::ManualRest => {
            if span.name.chars().count() <= max_chars {
                span.name.clone()
            } else {
                "休".to_string()
            }
        }
        CalendarSpanKind::Holiday | CalendarSpanKind::Event => span.name.clone(),
    };
    shorten_chars(&raw, max_chars)
}

pub(super) fn shorten_chars(value: &str, max_chars: usize) -> String {
    let count = value.chars().count();
    if count <= max_chars {
        return value.to_string();
    }
    if max_chars <= 1 {
        return value.chars().take(1).collect();
    }
    let mut out: String = value.chars().take(max_chars - 1).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::{ProjectReleaseMilestone, header_height_with_track, plan_release_flags};
    use crate::Theme;
    use flux_core::CivilDate;

    #[test]
    fn release_flags_collapse_with_accurate_count_and_anchor_bounds() {
        let start = CivilDate::new(2026, 12, 1).unwrap_or_else(CivilDate::today);
        let theme = Theme::dark();

        // Milestone track height is permanently fixed at 66px even with zero releases.
        assert!((header_height_with_track(false) - 66.0).abs() < f32::EPSILON);
        assert!((header_height_with_track(true) - 66.0).abs() < f32::EPSILON);

        // Single flag preserves exact label and anchors near day center.
        let single = vec![ProjectReleaseMilestone {
            date: start.add_days(5),
            label: "◆ 1.0.0".into(),
        }];
        let placed = plan_release_flags(&single, start, 60, 28.0, 0.0, 600.0, theme);
        assert_eq!(placed.len(), 1);
        assert_eq!(placed[0].label.as_ref(), "◆ 1.0.0");
        assert!(placed[0].left >= 4.0 && placed[0].right <= 596.0);

        // Adjacent overlapping flags collapse to "+1" (not "+2") and stay anchored near first flag.
        let pair = vec![
            ProjectReleaseMilestone {
                date: start.add_days(5),
                label: "◆ 1.0.0".into(),
            },
            ProjectReleaseMilestone {
                date: start.add_days(6),
                label: "◆ 1.1.0".into(),
            },
        ];
        let placed_pair = plan_release_flags(&pair, start, 60, 28.0, 0.0, 600.0, theme);
        assert_eq!(placed_pair.len(), 1);
        assert_eq!(placed_pair[0].label.as_ref(), "◆ 1.0.0 +1");
        assert!((placed_pair[0].left - (placed_pair[0].anchor_x - 10.0)).abs() < 1.0);
        assert!(placed_pair[0].right <= 596.0);

        // Chained overlap of 3 flags collapses to "+2" and clamps right edge within viewport.
        let near_edge = vec![
            ProjectReleaseMilestone {
                date: start.add_days(18),
                label: "◆ 2.0.0".into(),
            },
            ProjectReleaseMilestone {
                date: start.add_days(19),
                label: "◆ 2.1.0".into(),
            },
            ProjectReleaseMilestone {
                date: start.add_days(20),
                label: "◆ 2.2.0".into(),
            },
        ];
        let placed_edge = plan_release_flags(&near_edge, start, 60, 28.0, 0.0, 600.0, theme);
        assert_eq!(placed_edge.len(), 1);
        assert_eq!(placed_edge[0].label.as_ref(), "◆ 2.0.0 +2");
        assert!(placed_edge[0].right <= 596.0);
    }
}
