use super::layout::{EXPECTED_NEAR_DAYS, ROW_HEIGHT, f32_from_i64, timeline_date_at_x};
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

fn expected_status_text(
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
    releases: &[flux_core::ProjectRelease],
    calendar: &WorkCalendar,
    hovered_date: CivilDate,
    guide_x: f32,
    cursor: gpui::Point<gpui::Pixels>,
    hovered_stage: Option<StageId>,
    hovered_wait_stage: Option<StageId>,
    hovered_expected_stage: Option<StageId>,
    today: CivilDate,
    theme: Theme,
) -> impl IntoElement {
    const HUD_WIDTH: f32 = 256.0;
    const HUD_EST_HEIGHT: f32 = 118.0;
    let flip_below = f32::from(cursor.y) < 186.0;
    let hud_pos = point(
        px((guide_x - HUD_WIDTH * 0.5).max(8.0)),
        if flip_below {
            cursor.y + px(24.0)
        } else {
            (cursor.y - px(24.0 + HUD_EST_HEIGHT)).max(px(8.0))
        },
    );
    let release = task
        .release_id
        .and_then(|rid| releases.iter().find(|r| r.id == rid));
    let delay_info = super::task_delay_info(task, releases, today, calendar);

    let priority_color: Hsla = theme.priority_pair(task.priority).text;
    let status_color: Hsla = theme.task_stage_pair(task).text;
    let stage_label: SharedString = task.stage_display_label().into();

    let hovered_day_kind =
        calendar.day_kind(hovered_date, WorkScope::task(task.project_id, task.id));
    let day_tag: Option<(SharedString, Hsla)> = match hovered_day_kind {
        DayKind::Workday => None,
        DayKind::Weekend => Some(("周末".into(), theme.text_muted)),
        DayKind::Holiday { name, .. } | DayKind::ManualRest { name } => Some((
            if name.trim().is_empty() {
                "休假".to_string()
            } else {
                name
            }
            .into(),
            theme.holiday.text,
        )),
        DayKind::Overtime { name } | DayKind::MakeupWorkday { name, .. } => Some((
            if name.trim().is_empty() {
                "加班".to_string()
            } else {
                name
            }
            .into(),
            theme.overtime.text,
        )),
    };

    let micro_bar = render_micro_lifecycle_bar(task, theme);

    let focus_section: Div = if let Some(stage_id) = hovered_expected_stage
        && let Some(stage) = task.stages.iter().find(|s| s.id == stage_id)
        && let Some(planned) = stage.planned_end
    {
        let status =
            stage.expected_delivery_status(today, EXPECTED_NEAR_DAYS, calendar, task.project_id);
        let stage_color = theme.stage_pair(stage.stage_key).text;
        let (sc, _) = expected_status_color_and_glow(status, stage_color, theme);
        let status_text =
            expected_status_text(stage, today, calendar, task.project_id).unwrap_or_default();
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
                    .child(div().size(px(6.0)).rounded_full().flex_shrink_0().bg(sc))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(theme.font_px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text_primary)
                            .child(format!(
                                "{}期望 · {}",
                                stage.stage_key.label(),
                                planned.format_short()
                            )),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(theme.font_px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(sc)
                    .child(status_text),
            )
    } else if let Some(stage_id) = hovered_wait_stage
        && let Some(stage) = task.stages.iter().find(|s| s.id == stage_id)
    {
        let days = stage.wait_workdays(today, calendar, task.project_id);
        let reason = stage
            .wait_reason
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let badge = if days > 0 {
            format!("等待 {days} 个工作日")
        } else {
            "等待中".to_string()
        };
        div()
            .flex()
            .flex_col()
            .gap_0p5()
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
                            .text_color(theme.warning.text)
                            .child(format!("等待「{}」", stage.stage_key.label())),
                    )
                    .child(
                        div()
                            .text_size(theme.font_px(11.0))
                            .text_color(theme.warning.text)
                            .whitespace_nowrap()
                            .child(badge),
                    ),
            )
            .when_some(reason, |el, text| {
                el.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(theme.font_px(10.5))
                        .text_color(theme.text_secondary)
                        .child(text.to_string()),
                )
            })
    } else if let Some(stage_id) = hovered_stage
        && let Some(stage) = task.stages.iter().find(|s| s.id == stage_id)
    {
        let stage_color = theme.stage_pair(stage.stage_key).text;
        let active_days = stage.active_workdays(today, calendar, task.project_id);
        let range = match (stage.started_date(), stage.completed_date()) {
            (Some(s), Some(e)) => format!("{} → {}", s.format_short(), e.format_short()),
            (Some(s), None) => format!("{} 起进行中", s.format_short()),
            _ => "未开始".to_string(),
        };
        let owner = if !stage.assignees.is_empty() {
            format_assignees(&stage.assignees)
        } else if !task.assignees.is_empty() {
            format_assignees(&task.assignees)
        } else {
            "未分配".to_string()
        };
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
                            .bg(stage_color),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(theme.font_px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text_primary)
                            .child(format!("{} · {range}", stage.stage_key.label())),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(theme.font_px(10.5))
                    .text_color(theme.text_muted)
                    .child(format!("{active_days}天 · {owner}")),
            )
    } else {
        let schedule_text: SharedString = match task.scheduled_dates() {
            Some((start, end)) => format!(
                "{} → {} ({}天)",
                start.format_short(),
                end.format_short(),
                task.duration_workdays(calendar)
            )
            .into(),
            None => "规划事项".into(),
        };
        let schedule_color = if delay_info
            .as_ref()
            .is_some_and(|info| info.past_end_days.is_some())
        {
            theme.danger
        } else {
            theme.text_secondary
        };
        let right_text: SharedString = if let Some(rel) = release {
            rel.version.clone().into()
        } else if !task.assignees.is_empty() {
            format_assignees(&task.assignees).into()
        } else {
            "未分配".into()
        };
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(theme.font_px(11.0))
                    .text_color(schedule_color)
                    .child(schedule_text),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .max_w(px(96.0))
                    .truncate()
                    .text_size(theme.font_px(11.0))
                    .text_color(theme.text_muted)
                    .child(right_text),
            )
    };

    let card = div()
        .w(px(HUD_WIDTH))
        .px_2p5()
        .py_2()
        .rounded(px(9.0))
        .bg(theme.surface_elevated)
        .border_1()
        .border_color(theme.border)
        .shadow_md()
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
                        .text_size(theme.font_px(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_muted)
                        .child(hovered_date.format_iso()),
                )
                .when_some(day_tag, |el, (tag, color)| {
                    el.child(
                        div()
                            .text_size(theme.font_px(10.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(color)
                            .child(tag),
                    )
                }),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(theme.font_px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_primary)
                        .truncate()
                        .child(task.title.clone()),
                )
                .child(
                    div()
                        .px_1()
                        .py(px(1.0))
                        .rounded(px(3.5))
                        .flex_shrink_0()
                        .bg(theme.priority_badge_bg(task.priority))
                        .text_size(theme.font_px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(priority_color)
                        .child(task.priority.as_str()),
                )
                .child(
                    div()
                        .px_1()
                        .py(px(1.0))
                        .rounded(px(3.5))
                        .flex_shrink_0()
                        .bg(status_color.opacity(0.14))
                        .text_size(theme.font_px(10.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(status_color)
                        .child(stage_label),
                ),
        )
        .child(micro_bar)
        .when_some(delay_info.as_ref(), |el, info| {
            let headline = if info.ready_to_ship_milestone_overdue {
                info.release_overdue_days.map_or_else(
                    || "里程碑已逾期".to_string(),
                    |days| format!("里程碑已逾期 {days} 天"),
                )
            } else if let Some(days) = info.past_end_days {
                format!("已延期 {days} 天")
            } else if let Some(days) = info.overdue_stages.iter().map(|&(_, _, d)| d).max() {
                format!("阶段逾期 {days} 个工作日")
            } else {
                "里程碑风险".to_string()
            };
            el.child(
                div()
                    .px_1p5()
                    .py_0p5()
                    .rounded(px(4.5))
                    .bg(theme.danger.opacity(0.12))
                    .border_1()
                    .border_color(theme.danger.opacity(0.32))
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .size(px(5.0))
                            .rounded_full()
                            .flex_shrink_0()
                            .bg(theme.danger),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(theme.font_px(10.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.danger)
                            .child(format!("{headline} · {}", info.tooltip_summary())),
                    ),
            )
        })
        .child(
            div()
                .pt_1()
                .border_t_1()
                .border_color(theme.grid_line)
                .child(focus_section),
        );

    let guide_top = (f32::from(cursor.y) - ROW_HEIGHT * 0.5).max(0.0);
    deferred(
        div()
            .child(
                anchored()
                    .position(point(px(guide_x), px(guide_top)))
                    .child(
                        div()
                            .w(px(1.0))
                            .h(px(ROW_HEIGHT))
                            .bg(theme.accent.opacity(0.55)),
                    ),
            )
            .child(
                anchored()
                    .position(hud_pos)
                    .snap_to_window_with_margin(px(8.0))
                    .child(card),
            ),
    )
    .with_priority(1)
}

fn render_micro_lifecycle_bar(task: &Task, theme: Theme) -> Div {
    let stages: Vec<&flux_core::TaskStage> = task.stages.iter().filter(|s| !s.skipped).collect();
    if stages.is_empty() {
        let pct = f32::from(task.status.progress_percent()) / 100.0;
        return div()
            .w_full()
            .h(px(3.0))
            .rounded_full()
            .bg(theme.grid_line)
            .overflow_hidden()
            .child(
                div()
                    .h_full()
                    .w(gpui::relative(pct))
                    .bg(theme.task_stage_pair(task).fill),
            );
    }
    let mut bar = div()
        .w_full()
        .h(px(3.0))
        .rounded_full()
        .overflow_hidden()
        .flex()
        .gap(px(1.5));
    for stage in stages {
        let color = match stage.state() {
            StageState::Done => theme.stage_pair(stage.stage_key).fill.opacity(0.85),
            StageState::InProgress => theme.stage_pair(stage.stage_key).fill,
            StageState::Waiting if stage.stage_key == flux_core::StageKey::Release => {
                theme.success.opacity(0.75)
            }
            StageState::Blocked => theme.danger,
            StageState::Waiting => theme.warning.fill.opacity(0.8),
            StageState::NotStarted | StageState::Skipped => theme.grid_line,
        };
        bar = bar.child(div().flex_1().h_full().rounded_full().bg(color));
    }
    bar
}

/// Independent GPUI entity rendering the read-only timeline Scrubbing HUD.
pub(crate) struct HoverCardView {
    workspace: WeakEntity<WorkspaceView>,
    last_key: Option<HoverCardKey>,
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
            let day_width = view.day_width();
            let origin_x = view.timeline_origin_x.get();
            let hovered_date = timeline_date_at_x(
                origin_x,
                f32::from(view.hover_anchor.x),
                timeline_start,
                day_width,
            );
            let guide_x = origin_x
                + (f32_from_i64(timeline_start.days_between(hovered_date)) + 0.5) * day_width;
            render_timeline_hover_card(
                task,
                &view.project_releases,
                &view.calendar,
                hovered_date,
                guide_x,
                view.hover_anchor,
                hovered_stage,
                hovered_wait,
                hovered_expected,
                today,
                theme,
            )
            .into_any_element()
        })
    }
}
