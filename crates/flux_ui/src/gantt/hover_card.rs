use super::layout::{EXPECTED_NEAR_DAYS, timeline_date_at_x};
use crate::Theme;
use crate::workspace::{CalendarIdentity, TimelineScale, WorkspaceView};
use flux_config::{FontSizePreset, ThemeMode};
use flux_core::{
    CivilDate, DayKind, ExpectedDeliveryStatus, ProjectId, StageId, StageState, Task, TaskId,
    WorkCalendar, WorkScope, format_assignees,
};
use gpui::{
    BoxShadow, Context, Div, Entity, FontWeight, Hsla, IntoElement, Render, SharedString,
    Subscription, WeakEntity, Window, anchored, deferred, div, point, prelude::*, px,
};

pub(super) fn render_detail_field(
    label: &'static str,
    value: SharedString,
    color: Hsla,
    theme: Theme,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_0p5()
        .child(
            div()
                .text_size(theme.font_px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child(label),
        )
        .child(
            div()
                .text_size(theme.font_px(12.0))
                .text_color(color)
                .child(value),
        )
}

pub(super) fn expected_status_color_and_glow(
    status: ExpectedDeliveryStatus,
    stage_color: Hsla,
    theme: Theme,
) -> (Hsla, Option<BoxShadow>) {
    let near_color: Hsla = theme.warning.text;
    match status {
        ExpectedDeliveryStatus::Pending => (stage_color, None),
        ExpectedDeliveryStatus::NearDue => (
            near_color,
            Some(BoxShadow {
                color: near_color.opacity(0.45),
                offset: point(px(0.0), px(0.0)),
                blur_radius: px(5.0),
                spread_radius: px(0.0),
                inset: false,
            }),
        ),
        ExpectedDeliveryStatus::Overdue => (
            theme.danger,
            Some(BoxShadow {
                color: theme.danger.opacity(0.55),
                offset: point(px(0.0), px(0.0)),
                blur_radius: px(6.0),
                spread_radius: px(0.0),
                inset: false,
            }),
        ),
        ExpectedDeliveryStatus::DoneOnTime => (theme.success, None),
        ExpectedDeliveryStatus::DoneLate => (
            theme.danger,
            Some(BoxShadow {
                color: theme.danger.opacity(0.32),
                offset: point(px(0.0), px(0.0)),
                blur_radius: px(4.0),
                spread_radius: px(0.0),
                inset: false,
            }),
        ),
        ExpectedDeliveryStatus::NotSet | ExpectedDeliveryStatus::Skipped => (theme.border, None),
    }
}

pub(super) fn expected_status_text(
    stage: &flux_core::TaskStage,
    today: CivilDate,
    calendar: &WorkCalendar,
    project_id: ProjectId,
) -> Option<String> {
    stage.planned_end?;
    match stage.expected_delivery_status(today, EXPECTED_NEAR_DAYS, calendar, project_id) {
        ExpectedDeliveryStatus::NotSet | ExpectedDeliveryStatus::Skipped => None,
        ExpectedDeliveryStatus::Pending | ExpectedDeliveryStatus::NearDue => {
            let remaining = stage.delivery_remaining_workdays(today, calendar, project_id);
            Some(if remaining == 0 {
                "今日到期".to_string()
            } else {
                format!("剩 {remaining} 个工作日")
            })
        }
        ExpectedDeliveryStatus::Overdue => {
            let late = stage
                .delivery_overdue_workdays(today, calendar, project_id)
                .max(1);
            Some(format!("已延期 {late} 个工作日"))
        }
        ExpectedDeliveryStatus::DoneOnTime => {
            let early = stage
                .delivery_completion_delta_workdays(calendar, project_id)
                .unwrap_or(0);
            Some(if early > 0 {
                format!("提前 {early} 个工作日完成")
            } else {
                "按期完成".to_string()
            })
        }
        ExpectedDeliveryStatus::DoneLate => {
            let late = stage
                .delivery_completion_delta_workdays(calendar, project_id)
                .unwrap_or(0)
                .saturating_neg()
                .max(1);
            Some(format!("延期 {late} 个工作日完成"))
        }
    }
}

#[allow(clippy::too_many_lines)]
#[allow(clippy::too_many_arguments)]
pub(super) fn render_timeline_hover_card(
    task: &Task,
    release: Option<&flux_core::ProjectRelease>,
    markdown_cache: &crate::markdown::MarkdownCache,
    calendar: &WorkCalendar,
    hovered_date: CivilDate,
    cursor: gpui::Point<gpui::Pixels>,
    hovered_stage: Option<flux_core::StageId>,
    hovered_wait_stage: Option<flux_core::StageId>,
    hovered_expected_stage: Option<flux_core::StageId>,
    cached_metrics: Option<HoverCardTaskMetrics>,
    today: CivilDate,
    theme: Theme,
) -> impl IntoElement {
    let pos = point(cursor.x + px(14.0), cursor.y + px(16.0));

    let format_stage_owner = |stage: &flux_core::TaskStage| -> (SharedString, Hsla) {
        if !stage.assignees.is_empty() {
            (
                format_assignees(&stage.assignees).into(),
                theme.text_primary,
            )
        } else if !task.assignees.is_empty() {
            (
                format!("{}（沿用任务）", format_assignees(&task.assignees)).into(),
                theme.text_muted,
            )
        } else {
            ("未分配".into(), theme.text_muted)
        }
    };

    // Optional top highlighted focus block matching the exact hovered region
    // (expected pin, wait segment, or stage block), using one unified visual style.
    let top_focus: Option<Div> = if let Some(stage_id) = hovered_expected_stage
        && let Some(stage) = task.stages.iter().find(|s| s.id == stage_id)
        && let Some(planned) = stage.planned_end
    {
        let status =
            stage.expected_delivery_status(today, EXPECTED_NEAR_DAYS, calendar, task.project_id);
        let stage_color = theme.stage_pair(stage.stage_key).text;
        let (status_color, _) = expected_status_color_and_glow(status, stage_color, theme);
        let status_text =
            expected_status_text(stage, today, calendar, task.project_id).unwrap_or_default();
        let (stage_owner, stage_owner_color) = format_stage_owner(stage);
        let completed_text = stage.completed_date().map(CivilDate::format_iso);

        let focus_box = div()
            .p_2p5()
            .rounded(px(8.0))
            .bg(if theme.is_dark {
                theme.surface
            } else {
                theme.opaque_tint_on_light(status_color, 0.08, 0.0)
            })
            .border_1()
            .border_color(status_color.opacity(0.28))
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
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .min_w_0()
                            .child(
                                div()
                                    .size(px(8.0))
                                    .rounded_full()
                                    .flex_shrink_0()
                                    .bg(status_color),
                            )
                            .child(
                                div()
                                    .text_size(theme.font_px(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.text_primary)
                                    .truncate()
                                    .child(format!("{} · 期望交付", stage.stage_key.label())),
                            ),
                    )
                    .when(!status_text.is_empty(), |el| {
                        el.child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded(px(4.0))
                                .flex_shrink_0()
                                .bg(if theme.is_dark {
                                    theme.surface_elevated
                                } else {
                                    theme.opaque_tint_on_light(status_color, 0.10, 0.0)
                                })
                                .border_1()
                                .border_color(status_color.opacity(0.32))
                                .text_size(theme.font_px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(status_color)
                                .child(status_text),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .gap_3()
                    .child(div().flex_1().min_w_0().child(render_detail_field(
                        "目标日期",
                        planned.format_iso().into(),
                        theme.text_primary,
                        theme,
                    )))
                    .child(div().flex_1().min_w_0().child(render_detail_field(
                        "阶段负责人",
                        stage_owner,
                        stage_owner_color,
                        theme,
                    ))),
            )
            .when_some(completed_text, |el, done| {
                el.child(render_detail_field(
                    "实际完成",
                    done.into(),
                    theme.text_secondary,
                    theme,
                ))
            });
        Some(focus_box)
    } else if let Some(stage_id) = hovered_wait_stage
        && let Some(stage) = task.stages.iter().find(|s| s.id == stage_id)
    {
        let wait_color = theme.warning.text;
        let days = stage.wait_workdays(today, calendar, task.project_id);
        let calendar_days = stage.wait_calendar_days(today);
        let rest_days = stage.wait_rest_days(today, calendar, task.project_id);
        let wait_badge = if days > 0 {
            format!("已等待 {days} 个工作日")
        } else {
            "无工作日等待".to_string()
        };
        let reason_text: SharedString = stage
            .wait_reason
            .clone()
            .filter(|r| !r.trim().is_empty())
            .map_or_else(|| "未填写等待原因".into(), SharedString::from);
        let has_reason = stage
            .wait_reason
            .as_ref()
            .is_some_and(|r| !r.trim().is_empty());
        let (stage_owner, stage_owner_color) = format_stage_owner(stage);
        let ready_range: SharedString = match (stage.ready_date(), stage.started_date()) {
            (Some(r), Some(s)) => format!("{} → {}", r.format_short(), s.format_short()).into(),
            (Some(r), None) => format!("{} 起等待", r.format_short()).into(),
            _ => "等待中".into(),
        };

        let focus_box = div()
            .p_2p5()
            .rounded(px(8.0))
            .bg(wait_color.opacity(0.08))
            .border_1()
            .border_color(wait_color.opacity(0.24))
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
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(div().size(px(8.0)).rounded_full().bg(wait_color))
                            .child(
                                div()
                                    .text_size(theme.font_px(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.text_primary)
                                    .child(format!("等待{}", stage.stage_key.label())),
                            ),
                    )
                    .child(
                        div()
                            .px_1p5()
                            .py_0p5()
                            .rounded(px(4.0))
                            .bg(wait_color.opacity(0.16))
                            .text_size(theme.font_px(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(wait_color)
                            .child(wait_badge),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap_3()
                    .child(div().flex_1().min_w_0().child(render_detail_field(
                        "阶段负责人",
                        stage_owner,
                        stage_owner_color,
                        theme,
                    )))
                    .child(div().flex_1().min_w_0().child(render_detail_field(
                        "等待周期",
                        ready_range,
                        theme.text_primary,
                        theme,
                    ))),
            )
            .child(render_detail_field(
                "等待原因",
                reason_text,
                if has_reason {
                    wait_color
                } else {
                    theme.text_muted
                },
                theme,
            ))
            .when(rest_days > 0, |el| {
                el.child(render_detail_field(
                    "等待构成",
                    format!("日历 {calendar_days} 天 · 工作日 {days} 天 · 非工作日 {rest_days} 天")
                        .into(),
                    theme.text_secondary,
                    theme,
                ))
            });
        Some(focus_box)
    } else if let Some(stage_id) = hovered_stage
        && let Some(stage) = task.stages.iter().find(|s| s.id == stage_id)
    {
        let stage_color = theme.stage_pair(stage.stage_key).text;
        let state_label = stage.state().label();
        let span_days = stage.active_workdays(today, calendar, task.project_id);
        let date_range: SharedString = match (stage.started_date(), stage.completed_date()) {
            (Some(s), Some(e)) => format!(
                "{} → {} ({span_days}天)",
                s.format_short(),
                e.format_short()
            )
            .into(),
            (Some(s), None) => format!("{} → 进行中 ({span_days}天)", s.format_short()).into(),
            _ => "未开始".into(),
        };
        let (stage_owner, stage_owner_color) = format_stage_owner(stage);
        let stage_note = stage.note.clone().filter(|n| !n.trim().is_empty());

        let focus_box = div()
            .p_2p5()
            .rounded(px(8.0))
            .bg(stage_color.opacity(0.08))
            .border_1()
            .border_color(stage_color.opacity(0.24))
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
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(div().size(px(8.0)).rounded_full().bg(stage_color))
                            .child(
                                div()
                                    .text_size(theme.font_px(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.text_primary)
                                    .child(format!("{}阶段", stage.stage_key.label())),
                            ),
                    )
                    .child(
                        div()
                            .px_1p5()
                            .py_0p5()
                            .rounded(px(4.0))
                            .bg(stage_color.opacity(0.16))
                            .text_size(theme.font_px(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(stage_color)
                            .child(state_label),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap_3()
                    .child(div().flex_1().min_w_0().child(render_detail_field(
                        "阶段负责人",
                        stage_owner,
                        stage_owner_color,
                        theme,
                    )))
                    .child(div().flex_1().min_w_0().child(render_detail_field(
                        "阶段周期",
                        date_range,
                        theme.text_primary,
                        theme,
                    ))),
            )
            .when_some(stage_note, |el, note| {
                el.child(render_detail_field(
                    "阶段备注",
                    note.into(),
                    theme.text_secondary,
                    theme,
                ))
            });
        Some(focus_box)
    } else {
        None
    };

    // Full Task Detail section (always shown below any hovered region focus block).
    let color_idx = usize::try_from(task.id.as_i64().rem_euclid(6)).unwrap_or(0);
    let accent: Hsla = theme.gantt_bar_color(color_idx);
    let priority_color = theme.priority_pair(task.priority).text;
    let status_color = theme.task_stage_pair(task).text;
    let stage_label: SharedString = task.stage_display_label().into();
    let assignees: SharedString = if task.assignees.is_empty() {
        "未分配".into()
    } else {
        format_assignees(&task.assignees).into()
    };
    let remarks: SharedString = if task.description.trim().is_empty() {
        "无".into()
    } else {
        markdown_cache.get_or_parse_preview(
            crate::markdown::MarkdownEntityKey::Task(task.id),
            &task.description,
        )
    };
    let (release_text, release_color): (SharedString, Hsla) = if let Some(rel) = release {
        if rel.released {
            let text = match rel.release_date {
                Some(d) => format!("{} · {} 已上线", rel.version, d.format_short()),
                None => format!("{} · 已上线", rel.version),
            };
            (text.into(), theme.success_text)
        } else if let Some(overdue) = task.release_overdue_days(rel.release_date) {
            let date_part = rel
                .release_date
                .map_or_else(String::new, |d| format!(" · 预计 {}", d.format_iso()));
            (
                format!("{}{date_part}（排期晚于里程碑 {overdue} 天）", rel.version).into(),
                theme.danger,
            )
        } else if task.status != flux_core::TaskStatus::Done
            && rel.release_date.is_some_and(|d| {
                let days = today.days_between(d);
                (0..=EXPECTED_NEAR_DAYS).contains(&days)
            })
        {
            let date_part = rel
                .release_date
                .map_or_else(String::new, |d| format!(" · 预计 {}", d.format_iso()));
            (
                format!("{}{date_part}（临近里程碑）", rel.version).into(),
                theme.warning.text,
            )
        } else {
            let date_part = rel.release_date.map_or_else(
                || " · 日期待定".to_string(),
                |d| format!(" · 预计 {}", d.format_iso()),
            );
            (
                format!("{}{date_part}", rel.version).into(),
                theme.text_primary,
            )
        }
    } else {
        ("未分配".into(), theme.text_muted)
    };
    let note = task
        .stages
        .iter()
        .rev()
        .find_map(|stage| stage.note.clone().filter(|text| !text.trim().is_empty()));

    let day_scope = WorkScope::task(task.project_id, task.id);
    let day_kind = calendar.day_kind(hovered_date, day_scope);
    let event_names: Vec<String> = calendar
        .event_spans_in(hovered_date, hovered_date, day_scope)
        .into_iter()
        .map(|span| span.name)
        .collect();
    let day_annotation_spec = match &day_kind {
        DayKind::Workday => {
            if event_names.is_empty() {
                None
            } else {
                Some((
                    "日程",
                    "仅展示 · 不影响排期",
                    theme.calendar_event,
                    Some(event_names.join("、")),
                    false,
                ))
            }
        }
        DayKind::Weekend => Some(("周末", "休息 · 不计入排期", theme.priority_p2, None, true)),
        DayKind::Holiday { name, .. } => Some((
            "节假日",
            "休息 · 不计入排期",
            theme.holiday,
            (!name.trim().is_empty()).then(|| name.trim().to_string()),
            true,
        )),
        DayKind::ManualRest { name } => {
            let trimmed = name.trim();
            Some((
                "休息日",
                "休息 · 不计入排期",
                theme.holiday,
                (!trimmed.is_empty() && trimmed != "休息").then(|| trimmed.to_string()),
                true,
            ))
        }
        DayKind::MakeupWorkday { name, .. } => Some((
            "调休补班",
            "上班 · 计入排期",
            theme.makeup,
            (!name.trim().is_empty()).then(|| name.trim().to_string()),
            true,
        )),
        DayKind::Overtime { name } => {
            let trimmed = name.trim();
            Some((
                "加班",
                "上班 · 计入排期",
                theme.overtime,
                (!trimmed.is_empty() && trimmed != "加班").then(|| trimmed.to_string()),
                true,
            ))
        }
    };
    let day_annotation =
        day_annotation_spec.map(|(kind_label, impact_label, pair, name, show_event_line)| {
            div()
                .px_2p5()
                .py_2()
                .rounded(px(8.0))
                .bg(pair.fill.opacity(if theme.is_dark { 0.12 } else { 0.08 }))
                .border_1()
                .border_color(pair.fill.opacity(0.22))
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .min_w_0()
                                .child(
                                    div()
                                        .size(px(6.0))
                                        .rounded_full()
                                        .flex_shrink_0()
                                        .bg(pair.fill),
                                )
                                .child(
                                    div()
                                        .whitespace_nowrap()
                                        .text_size(theme.font_px(11.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pair.text)
                                        .child(format!(
                                            "{} · {}",
                                            hovered_date.format_short(),
                                            kind_label
                                        )),
                                )
                                .when_some(name, |el, name| {
                                    el.child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(theme.font_px(11.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme.text_primary)
                                            .child(name),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .text_size(theme.font_px(10.5))
                                .text_color(theme.text_muted)
                                .child(impact_label),
                        ),
                )
                .when(show_event_line && !event_names.is_empty(), |el| {
                    el.child(
                        div()
                            .pl(px(15.0))
                            .text_size(theme.font_px(11.0))
                            .text_color(theme.text_secondary)
                            .child(format!("日程 · {}", event_names.join("、"))),
                    )
                })
        });

    let mut card = div()
        .w(px(336.0))
        .p_3()
        .rounded(px(10.0))
        .bg(theme.surface_elevated)
        .border_1()
        .border_color(theme.border)
        .shadow_lg()
        .flex()
        .flex_col()
        .gap_2p5()
        .when_some(top_focus, gpui::ParentElement::child)
        .child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .child(
                    div()
                        .size(px(9.0))
                        .rounded_full()
                        .flex_shrink_0()
                        .bg(accent),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(theme.font_px(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_primary)
                        .truncate()
                        .child(task.title.clone()),
                )
                .child(
                    div()
                        .px_1p5()
                        .py_0p5()
                        .rounded(px(4.0))
                        .flex_shrink_0()
                        .bg(theme.priority_badge_bg(task.priority))
                        .text_size(theme.font_px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(priority_color)
                        .child(task.priority.as_str()),
                )
                .child(
                    div()
                        .px_1p5()
                        .py_0p5()
                        .rounded(px(4.0))
                        .flex_shrink_0()
                        .bg(status_color.opacity(0.14))
                        .text_size(theme.font_px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(status_color)
                        .child(stage_label),
                ),
        )
        .when_some(day_annotation, gpui::ParentElement::child)
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(
                    div()
                        .flex()
                        .gap_3()
                        .child(div().flex_1().min_w_0().child(render_detail_field(
                            "负责人",
                            assignees,
                            theme.text_primary,
                            theme,
                        )))
                        .child(div().flex_1().min_w_0().child(render_detail_field(
                            "备注",
                            remarks,
                            theme.text_primary,
                            theme,
                        ))),
                )
                .child(
                    div()
                        .flex()
                        .gap_3()
                        .child(
                            div().flex_1().min_w_0().child(render_detail_field(
                                "排期周期",
                                match task.scheduled_dates() {
                                    Some((start, end)) => format!(
                                        "{} → {} ({}天)",
                                        start.format_short(),
                                        end.format_short(),
                                        task.duration_workdays(calendar)
                                    ),
                                    None => "规划事项（未排期）".to_string(),
                                }
                                .into(),
                                theme.text_primary,
                                theme,
                            )),
                        )
                        .child(div().flex_1().min_w_0().child(render_detail_field(
                            "所属里程碑",
                            release_text,
                            release_color,
                            theme,
                        ))),
                ),
        );

    if !task.links.is_empty() {
        let shown = task.links.iter().take(4);
        let rest = task.links.len().saturating_sub(4);
        let mut pills = div().flex().flex_wrap().gap_1();
        for link in shown {
            pills = pills.child(
                div()
                    .h(px(20.0))
                    .max_w(px(136.0))
                    .px_1p5()
                    .rounded(px(5.0))
                    .bg(theme.surface_selected)
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        gpui::svg()
                            .path("link.svg")
                            .size(px(11.0))
                            .flex_shrink_0()
                            .text_color(theme.accent_text),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(theme.font_px(11.0))
                            .text_color(theme.text_secondary)
                            .child(link.display_title()),
                    ),
            );
        }
        if rest > 0 {
            pills = pills.child(
                div()
                    .h(px(20.0))
                    .px_1p5()
                    .rounded(px(5.0))
                    .bg(theme.surface_selected)
                    .flex()
                    .items_center()
                    .text_size(theme.font_px(11.0))
                    .text_color(theme.text_muted)
                    .child(format!("+{rest}")),
            );
        }
        card = card.child(
            div()
                .pt_2()
                .border_t_1()
                .border_color(theme.grid_line)
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_size(theme.font_px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_muted)
                        .child("关联链接"),
                )
                .child(pills),
        );
    }

    if !task.stages.is_empty() {
        card = card.child(
            div()
                .pt_2()
                .border_t_1()
                .border_color(theme.grid_line)
                .child(render_stage_summary_section(
                    task,
                    calendar,
                    today,
                    cached_metrics,
                    theme,
                )),
        );
    }
    if let Some(section) = render_expected_delivery_section(task, today, calendar, theme) {
        card = card.child(
            div()
                .pt_2()
                .border_t_1()
                .border_color(theme.grid_line)
                .child(section),
        );
    }
    if let Some(note) = note {
        card = card.child(
            div()
                .pt_2()
                .border_t_1()
                .border_color(theme.grid_line)
                .child(render_detail_field(
                    "阶段备注",
                    note.into(),
                    theme.text_primary,
                    theme,
                )),
        );
    }

    deferred(
        anchored()
            .position(pos)
            .snap_to_window_with_margin(px(12.0))
            .child(card),
    )
    .with_priority(3)
}

pub(super) fn render_expected_delivery_section(
    task: &Task,
    today: CivilDate,
    calendar: &WorkCalendar,
    theme: Theme,
) -> Option<Div> {
    let stages: Vec<&flux_core::TaskStage> = task
        .stages
        .iter()
        .filter(|stage| !stage.skipped && stage.planned_end.is_some())
        .collect();
    if stages.is_empty() {
        return None;
    }
    let rows: Vec<Div> = stages
        .into_iter()
        .filter_map(|stage| {
            let planned = stage.planned_end?;
            let status = stage.expected_delivery_status(
                today,
                EXPECTED_NEAR_DAYS,
                calendar,
                task.project_id,
            );
            let stage_color: Hsla = theme.stage_pair(stage.stage_key).text;
            let (status_color, _) = expected_status_color_and_glow(status, stage_color, theme);
            let status_text =
                expected_status_text(stage, today, calendar, task.project_id).unwrap_or_default();
            Some(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .text_size(theme.font_px(11.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .min_w_0()
                            .child(
                                div()
                                    .size(px(6.0))
                                    .rounded_full()
                                    .flex_shrink_0()
                                    .bg(stage_color),
                            )
                            .child(
                                div()
                                    .text_color(theme.text_secondary)
                                    .child(stage.stage_key.label()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .flex_shrink_0()
                            .child(
                                div()
                                    .text_color(theme.text_muted)
                                    .child(planned.format_short()),
                            )
                            .child(div().text_color(status_color).child(status_text)),
                    ),
            )
        })
        .collect();
    Some(
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_size(theme.font_px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text_muted)
                    .child("期望交付"),
            )
            .children(rows),
    )
}

#[allow(clippy::too_many_lines)]
pub(super) fn render_stage_summary_section(
    task: &Task,
    calendar: &WorkCalendar,
    today: CivilDate,
    cached_metrics: Option<HoverCardTaskMetrics>,
    theme: Theme,
) -> Div {
    let current_id = task.current_stage().map(|stage| stage.id);
    let metrics =
        cached_metrics.unwrap_or_else(|| compute_hover_card_metrics(task, today, calendar));
    let total_days = metrics.total;
    let total_wait_days = metrics.wait;
    let overtime_days = metrics.overtime;
    let dash = "—".to_string();
    let mut rows: Vec<Div> = vec![
        div()
            .flex()
            .items_center()
            .gap_1()
            .h(px(16.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(theme.font_px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text_muted)
                    .child("阶段"),
            )
            .child(stage_table_cell(
                "开始".into(),
                38.0,
                theme.text_muted,
                false,
                theme,
            ))
            .child(stage_table_cell(
                "结束".into(),
                48.0,
                theme.text_muted,
                false,
                theme,
            ))
            .child(stage_table_cell(
                "天数".into(),
                36.0,
                theme.text_muted,
                false,
                theme,
            ))
            .child(stage_table_cell(
                "占比".into(),
                38.0,
                theme.text_muted,
                true,
                theme,
            )),
    ];
    let mut ordered_stages: Vec<&flux_core::TaskStage> = task.stages.iter().collect();
    ordered_stages.sort_by_key(|stage| stage.order_key());
    for stage in ordered_stages {
        let state = stage.state();
        if matches!(state, StageState::Skipped) {
            continue;
        }
        if matches!(state, StageState::NotStarted) && current_id != Some(stage.id) {
            continue;
        }
        let color: Hsla = theme.stage_pair(stage.stage_key).text;
        let active_days = stage_counted_active_days(stage, today, calendar, task.project_id);
        let wait_days = stage_counted_wait_days(stage, today, calendar, task.project_id);
        let active_pct = format_share_percent(active_days, total_days);
        let wait_pct = format_share_percent(wait_days, total_days);
        let started_text = stage
            .started_date()
            .map_or_else(|| dash.clone(), CivilDate::format_short);
        let completed_text = stage
            .completed_date()
            .map_or_else(|| dash.clone(), CivilDate::format_short);
        let (start_text, end_text, days_text, pct_text, end_color, label_color) =
            if state == StageState::NotStarted {
                (
                    dash.clone(),
                    dash.clone(),
                    dash.clone(),
                    dash.clone(),
                    theme.text_muted,
                    theme.text_primary,
                )
            } else if state == StageState::Waiting {
                let days_text = if wait_days > 0 {
                    format!("{wait_days}天")
                } else {
                    dash.clone()
                };
                (
                    dash.clone(),
                    "等待中".to_string(),
                    days_text,
                    wait_pct.unwrap_or_else(|| dash.clone()),
                    theme.warning.text,
                    theme.text_primary,
                )
            } else if state == StageState::InProgress {
                (
                    started_text,
                    "进行中".to_string(),
                    format!("{active_days}天"),
                    active_pct.unwrap_or_else(|| dash.clone()),
                    theme.text_secondary,
                    theme.text_primary,
                )
            } else {
                (
                    started_text,
                    completed_text,
                    format!("{active_days}天"),
                    active_pct.unwrap_or_else(|| dash.clone()),
                    theme.text_muted,
                    theme.text_primary,
                )
            };
        rows.push(
            div()
                .flex()
                .items_center()
                .gap_1()
                .h(px(19.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(div().size(px(7.0)).rounded_full().flex_shrink_0().bg(color))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(theme.font_px(11.0))
                                .text_color(label_color)
                                .child(if stage.assignees.is_empty() {
                                    SharedString::from(stage.stage_key.label())
                                } else {
                                    format!(
                                        "{} · {}",
                                        stage.stage_key.label(),
                                        format_assignees(&stage.assignees)
                                    )
                                    .into()
                                }),
                        ),
                )
                .child(stage_table_cell(
                    start_text,
                    38.0,
                    theme.text_muted,
                    false,
                    theme,
                ))
                .child(stage_table_cell(end_text, 48.0, end_color, false, theme))
                .child(stage_table_cell(
                    days_text,
                    36.0,
                    theme.text_muted,
                    false,
                    theme,
                ))
                .child(stage_table_cell(
                    pct_text,
                    38.0,
                    theme.text_secondary,
                    true,
                    theme,
                )),
        );
    }
    if total_wait_days > 0 {
        let wait_pct =
            format_share_percent(total_wait_days, total_days).unwrap_or_else(|| "0%".into());
        rows.push(
            div()
                .mt_1()
                .pt_1()
                .border_t_1()
                .border_color(theme.grid_line)
                .flex()
                .items_center()
                .gap_1()
                .h(px(19.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .size(px(7.0))
                                .rounded_full()
                                .flex_shrink_0()
                                .bg(theme.text_muted.opacity(0.55)),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(theme.font_px(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text_secondary)
                                .child("等待合计"),
                        ),
                )
                .child(stage_table_cell(
                    dash.clone(),
                    38.0,
                    theme.text_muted,
                    false,
                    theme,
                ))
                .child(stage_table_cell(
                    dash.clone(),
                    48.0,
                    theme.text_muted,
                    false,
                    theme,
                ))
                .child(stage_table_cell(
                    format!("{total_wait_days}天"),
                    36.0,
                    theme.text_secondary,
                    false,
                    theme,
                ))
                .child(stage_table_cell(
                    wait_pct,
                    38.0,
                    theme.text_secondary,
                    true,
                    theme,
                )),
        );
    }
    if overtime_days > 0 {
        let overtime_pct =
            format_share_percent(overtime_days, total_days).unwrap_or_else(|| "0%".into());
        rows.push(
            div()
                .mt_1()
                .pt_1()
                .border_t_1()
                .border_color(theme.grid_line)
                .flex()
                .items_center()
                .gap_1()
                .h(px(19.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .size(px(7.0))
                                .rounded_full()
                                .flex_shrink_0()
                                .bg(theme.overtime.fill),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(theme.font_px(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.overtime.text)
                                .child("加班合计"),
                        ),
                )
                .child(stage_table_cell(
                    dash.clone(),
                    38.0,
                    theme.text_muted,
                    false,
                    theme,
                ))
                .child(stage_table_cell(
                    dash.clone(),
                    48.0,
                    theme.text_muted,
                    false,
                    theme,
                ))
                .child(stage_table_cell(
                    format!("{overtime_days}天"),
                    36.0,
                    theme.overtime.text,
                    false,
                    theme,
                ))
                .child(stage_table_cell(
                    overtime_pct,
                    38.0,
                    theme.text_secondary,
                    true,
                    theme,
                )),
        );
    }
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_size(theme.font_px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_muted)
                        .child("交付阶段"),
                )
                .when(total_days > 0, |el| {
                    el.child(
                        div()
                            .text_size(theme.font_px(11.0))
                            .text_color(theme.text_muted)
                            .child(format!("合计 {total_days}天")),
                    )
                }),
        )
        .children(rows)
}

pub(super) fn stage_table_cell(
    value: String,
    width: f32,
    color: Hsla,
    align_right: bool,
    theme: Theme,
) -> Div {
    let cell = div()
        .w(px(width))
        .flex_shrink_0()
        .flex()
        .whitespace_nowrap()
        .text_size(theme.font_px(11.0))
        .text_color(color);
    let cell = if align_right {
        cell.justify_end()
    } else {
        cell
    };
    cell.child(value)
}

pub(super) fn task_overtime_days(task: &Task, today: CivilDate, calendar: &WorkCalendar) -> i64 {
    let scope = WorkScope::task(task.project_id, task.id);
    let mut days = std::collections::BTreeSet::new();
    let mut ordered_stages: Vec<&flux_core::TaskStage> = task.stages.iter().collect();
    ordered_stages.sort_by_key(|stage| stage.order_key());
    for stage in ordered_stages {
        if stage.skipped {
            continue;
        }
        let Some(started) = stage.started_date() else {
            continue;
        };
        let end = match stage.completed_date() {
            Some(completed) => completed.max(started),
            None => today.max(started),
        };
        let mut day = started;
        while day <= end {
            if matches!(calendar.day_kind(day, scope), DayKind::Overtime { .. }) {
                days.insert(day.to_epoch_days());
            }
            day = day.add_days(1);
        }
    }
    i64::try_from(days.len()).unwrap_or(0)
}

pub(super) fn task_recorded_total_days(
    task: &Task,
    today: CivilDate,
    calendar: &WorkCalendar,
) -> i64 {
    task.stages
        .iter()
        .map(|stage| {
            stage_counted_active_days(stage, today, calendar, task.project_id)
                + stage_counted_wait_days(stage, today, calendar, task.project_id)
        })
        .sum()
}

pub(super) fn stage_counted_active_days(
    stage: &flux_core::TaskStage,
    today: CivilDate,
    calendar: &WorkCalendar,
    project_id: ProjectId,
) -> i64 {
    if matches!(stage.state(), StageState::Done | StageState::InProgress) {
        stage.active_workdays(today, calendar, project_id)
    } else {
        0
    }
}

pub(super) fn stage_counted_wait_days(
    stage: &flux_core::TaskStage,
    today: CivilDate,
    calendar: &WorkCalendar,
    project_id: ProjectId,
) -> i64 {
    if matches!(
        stage.state(),
        StageState::Done | StageState::InProgress | StageState::Waiting
    ) {
        stage.wait_workdays(today, calendar, project_id).max(0)
    } else {
        0
    }
}

pub(super) fn format_share_percent(days: i64, total: i64) -> Option<String> {
    if days <= 0 || total <= 0 {
        return None;
    }
    let rounded = days.saturating_mul(100).saturating_add(total / 2) / total;
    Some(if rounded <= 0 {
        "<1%".to_string()
    } else {
        format!("{rounded}%")
    })
}

/// Cached per-task hover card statistics decoupled from cursor `(x, y)` coordinates
/// so 1px mouse motion never re-runs the day-by-day overtime/wait scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct HoverCardTaskMetrics {
    pub(super) total: i64,
    pub(super) wait: i64,
    pub(super) overtime: i64,
}

#[derive(PartialEq)]
struct HoverCardMetricsKey {
    task_id: TaskId,
    tasks_version: u64,
    calendar: CalendarIdentity,
    today: CivilDate,
}

fn compute_hover_card_metrics(
    task: &Task,
    today: CivilDate,
    calendar: &WorkCalendar,
) -> HoverCardTaskMetrics {
    let total = task_recorded_total_days(task, today, calendar);
    let wait: i64 = task
        .stages
        .iter()
        .map(|stage| stage_counted_wait_days(stage, today, calendar, task.project_id))
        .sum();
    let overtime = task_overtime_days(task, today, calendar);
    HoverCardTaskMetrics {
        total,
        wait,
        overtime,
    }
}

/// Independent GPUI entity rendering the timeline task hover card.
pub(crate) struct HoverCardView {
    workspace: WeakEntity<WorkspaceView>,
    last_key: Option<HoverCardKey>,
    metrics_cache: Option<(HoverCardMetricsKey, HoverCardTaskMetrics)>,
    _subscription: Subscription,
}

#[derive(PartialEq)]
enum HoverCardKey {
    Hidden,
    Visible(Box<HoverCardVisibleKey>),
}

#[derive(PartialEq)]
struct HoverCardVisibleKey {
    task_id: TaskId,
    tasks_version: u64,
    project_meta_version: u64,
    hovered_stage: Option<(TaskId, StageId)>,
    hovered_wait_stage: Option<(TaskId, StageId)>,
    hovered_expected_stage: Option<(TaskId, StageId)>,
    anchor_x_bits: u32,
    anchor_y_bits: u32,
    origin_x_bits: u32,
    today: CivilDate,
    timeline_start: CivilDate,
    total_days: usize,
    timeline_scale: TimelineScale,
    calendar: CalendarIdentity,
    is_dark: bool,
    theme_mode: ThemeMode,
    font_size: FontSizePreset,
    sidebar_transparency: u8,
}

impl HoverCardKey {
    fn capture(view: &WorkspaceView, theme: Theme) -> Self {
        if view.should_hide_hover_card() || view.group_name_edit().is_some() {
            return Self::Hidden;
        }
        let Some(hovered_id) = view.hovered_timeline_task else {
            return Self::Hidden;
        };
        if !view.is_task_rendered_on_timeline(hovered_id) {
            return Self::Hidden;
        }
        let today = CivilDate::today();
        let (timeline_start, total_days) = view.compute_timeline_window_at(today);
        Self::Visible(Box::new(HoverCardVisibleKey {
            task_id: hovered_id,
            tasks_version: view.tasks_version,
            project_meta_version: view.project_meta_version,
            hovered_stage: view.hovered_stage,
            hovered_wait_stage: view.hovered_wait_stage,
            hovered_expected_stage: view.hovered_expected_stage,
            anchor_x_bits: f32::from(view.hover_anchor.x).to_bits(),
            anchor_y_bits: f32::from(view.hover_anchor.y).to_bits(),
            origin_x_bits: view.timeline_origin_x.get().to_bits(),
            today,
            timeline_start,
            total_days,
            timeline_scale: view.timeline_scale,
            calendar: CalendarIdentity::new(&view.calendar),
            is_dark: theme.is_dark,
            theme_mode: view.config.theme,
            font_size: view.config.font_size,
            sidebar_transparency: view.config.sidebar_transparency,
        }))
    }
}

impl HoverCardView {
    pub(crate) fn new(workspace: &Entity<WorkspaceView>, cx: &mut Context<'_, Self>) -> Self {
        let subscription = cx.observe(workspace, |this, entity, cx| {
            let theme = *cx.global::<Theme>();
            let key = entity.read_with(cx, |view, _app| HoverCardKey::capture(view, theme));
            if key == HoverCardKey::Hidden
                && entity.read_with(cx, |view, _app| view.hovered_timeline_task.is_some())
            {
                let weak = entity.downgrade();
                cx.spawn(async move |_, cx| {
                    let _ = weak.update(cx, |view, cx| {
                        if view.clear_timeline_hover() {
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
            if this.last_key.as_ref() == Some(&key) {
                return;
            }
            this.last_key = Some(key);
            cx.notify();
        });
        Self {
            workspace: workspace.downgrade(),
            last_key: None,
            metrics_cache: None,
            _subscription: subscription,
        }
    }
}

impl Render for HoverCardView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let Some(workspace) = self.workspace.upgrade() else {
            return div().into_any_element();
        };
        let theme = *cx.global::<Theme>();
        workspace.read_with(cx, |view, _app| {
            if view.should_hide_hover_card() || view.group_name_edit().is_some() {
                return div().into_any_element();
            }
            let Some(hovered_id) = view.hovered_timeline_task else {
                return div().into_any_element();
            };
            if !view.is_task_rendered_on_timeline(hovered_id) {
                return div().into_any_element();
            }
            let Some(task) = view.tasks.iter().find(|task| task.id == hovered_id) else {
                return div().into_any_element();
            };
            let hovered_stage = view
                .hovered_stage
                .and_then(|(task_id, stage_id)| (task_id == task.id).then_some(stage_id));
            let hovered_wait = view
                .hovered_wait_stage
                .and_then(|(task_id, stage_id)| (task_id == task.id).then_some(stage_id));
            let hovered_expected = view
                .hovered_expected_stage
                .and_then(|(task_id, stage_id)| (task_id == task.id).then_some(stage_id));
            let today = CivilDate::today();
            let (timeline_start, _) = view.compute_timeline_window_at(today);
            let hovered_date = timeline_date_at_x(
                view.timeline_origin_x.get(),
                f32::from(view.hover_anchor.x),
                timeline_start,
                view.day_width(),
            );
            let release = task
                .release_id
                .and_then(|rid| view.project_releases.iter().find(|r| r.id == rid));
            let metrics_key = HoverCardMetricsKey {
                task_id: task.id,
                tasks_version: view.tasks_version,
                calendar: CalendarIdentity::new(&view.calendar),
                today,
            };
            let metrics = match self.metrics_cache.as_ref() {
                Some((cached_key, cached)) if *cached_key == metrics_key => *cached,
                _ => {
                    let computed = compute_hover_card_metrics(task, today, &view.calendar);
                    self.metrics_cache = Some((metrics_key, computed));
                    computed
                }
            };
            render_timeline_hover_card(
                task,
                release,
                &view.markdown_cache,
                &view.calendar,
                hovered_date,
                view.hover_anchor,
                hovered_stage,
                hovered_wait,
                hovered_expected,
                Some(metrics),
                today,
                theme,
            )
            .into_any_element()
        })
    }
}
