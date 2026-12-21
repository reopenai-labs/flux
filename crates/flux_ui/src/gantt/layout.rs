use crate::Theme;
use crate::workspace::WorkspaceView;
use flux_core::{
    CalendarSpan, CivilDate, DayKind, Project, ProjectRelease, Task, TaskGroup, TaskId,
    WorkdayOverride,
};
use gpui::{
    Context, FontWeight, Hsla, IntoElement, Render, SharedString, Window, div, prelude::*, px, rgb,
};
use std::collections::HashMap;

pub(crate) const INSPECTOR_RAIL_WIDTH: f32 = 36.0;
pub(crate) const INSPECTOR_DRAWER_WIDTH: f32 = 340.0;
pub(crate) const MIN_INSPECTOR_WIDTH: f32 = 280.0;
pub(crate) const MAX_INSPECTOR_WIDTH: f32 = 640.0;
pub(crate) const MIN_TIMELINE_WIDTH: f32 = 240.0;

/// Clamps the inspector drawer width so the timeline and sidebar keep usable space.
pub(crate) fn clamp_inspector_width(width: f32, viewport_width: f32, sidebar_reserved: f32) -> f32 {
    let available = (viewport_width - sidebar_reserved - INSPECTOR_RAIL_WIDTH - 160.0).max(0.0);
    if available < MIN_INSPECTOR_WIDTH {
        return width.clamp(0.0, available);
    }
    let max = MAX_INSPECTOR_WIDTH.min(available);
    width.clamp(MIN_INSPECTOR_WIDTH, max)
}

pub(super) const HEADER_HEIGHT: f32 = 46.0;

pub(super) const ROW_HEIGHT: f32 = 40.0;

pub(super) const GROUP_HEADER_HEIGHT: f32 = 28.0;

pub(super) const GROUP_MARGIN_Y: f32 = 5.0;

pub(super) const MILESTONE_TRACK_HEIGHT: f32 = 20.0;

/// Height of the bottom holiday calendar track.
pub(super) const CALENDAR_TRACK_HEIGHT: f32 = 26.0;

/// Height of the slim horizontal scrollbar row.
pub(super) const H_SCROLLBAR_HEIGHT: f32 = 14.0;

/// Height of the macOS-style horizontal scrollbar track and thumb.
pub(super) const H_SCROLLBAR_THUMB_HEIGHT: f32 = 8.0;

pub(super) fn header_height_with_track(_has_track: bool) -> f32 {
    HEADER_HEIGHT + MILESTONE_TRACK_HEIGHT
}

/// Horizontal padding between the date range edges and the outer capsule.
pub(super) const GANTT_BAR_PADDING_X: f32 = 5.0;

/// Inner inset for every pipeline segment; adjacent segments keep a 2px gap.
pub(super) const SEGMENT_INSET_X: f32 = 1.0;

/// Days within which an uncompleted expected delivery date is considered near due.
pub(super) const EXPECTED_NEAR_DAYS: i64 = 3;

#[derive(Clone)]
pub(super) struct ProjectReleaseMilestone {
    pub(super) date: CivilDate,
    pub(super) label: SharedString,
}

pub(super) const COLUMN_HEADERS: [&str; 8] = [
    "任务名称",
    "优先级",
    "负责人",
    "当前阶段",
    "预计上线",
    "开始日期",
    "结束日期",
    "备注",
];

pub(super) const WEEKDAY_LABELS: [&str; 7] = ["一", "二", "三", "四", "五", "六", "日"];

pub(super) struct DragTaskPreview {
    pub(super) title: SharedString,
}

impl Render for DragTaskPreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        div()
            .px_3()
            .py_1p5()
            .rounded(px(7.0))
            .bg(theme.surface_elevated)
            .border_1()
            .border_color(theme.accent)
            .shadow_md()
            .text_size(theme.font_px(13.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.text_primary)
            .child(self.title.clone())
    }
}

pub(super) struct DragGroupPreview {
    pub(super) name: SharedString,
    pub(super) color_hex: u32,
}

impl Render for DragGroupPreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let accent: Hsla = rgb(self.color_hex).into();
        let label: SharedString = if self.name.trim().is_empty() {
            "未命名分组".into()
        } else {
            self.name.clone()
        };
        div()
            .px_3()
            .py_1p5()
            .rounded(px(8.0))
            .bg(theme.surface_elevated)
            .border_1()
            .border_color(accent)
            .shadow_md()
            .flex()
            .items_center()
            .gap_1p5()
            .child(div().size(px(8.0)).rounded_full().bg(accent))
            .child(
                div()
                    .text_size(theme.font_px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text_primary)
                    .child(label),
            )
    }
}

pub(super) struct DragColumnPreview {
    pub(super) label: SharedString,
}

impl Render for DragColumnPreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        div()
            .px_2p5()
            .py_1()
            .rounded(px(7.0))
            .bg(theme.surface_elevated)
            .border_1()
            .border_color(theme.accent)
            .shadow_md()
            .text_size(theme.font_px(12.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.text_primary)
            .child(self.label.clone())
    }
}

pub(super) enum VisualBlock<'a> {
    Solo(&'a Task),
    Group {
        group: &'a TaskGroup,
        tasks: Vec<&'a Task>,
    },
}

pub(super) fn build_visual_blocks<'a>(
    tasks: &[&'a Task],
    groups: &'a [TaskGroup],
) -> Vec<VisualBlock<'a>> {
    let mut blocks: Vec<VisualBlock<'a>> = Vec::new();
    for &task in tasks {
        if let Some(gid) = task.group_id
            && let Some(group) = groups.iter().find(|g| g.id == gid)
        {
            if let Some(VisualBlock::Group {
                group: existing,
                tasks: group_tasks,
            }) = blocks.last_mut()
                && existing.id == gid
            {
                group_tasks.push(task);
                continue;
            }
            blocks.push(VisualBlock::Group {
                group,
                tasks: vec![task],
            });
            continue;
        }
        blocks.push(VisualBlock::Solo(task));
    }
    blocks
}

pub(super) fn group_box_height(task_count: usize) -> f32 {
    GROUP_HEADER_HEIGHT + f32_from_usize(task_count) * ROW_HEIGHT
}

pub(super) fn blocks_total_height(blocks: &[VisualBlock<'_>], blank_rows: usize) -> f32 {
    let content: f32 = blocks
        .iter()
        .map(|block| match block {
            VisualBlock::Solo(_) => ROW_HEIGHT,
            VisualBlock::Group { tasks, .. } => {
                group_box_height(tasks.len()) + GROUP_MARGIN_Y * 2.0
            }
        })
        .sum();
    content + f32_from_usize(blank_rows) * ROW_HEIGHT
}

pub(super) const HORIZONTAL_OVERSCAN_DAYS: usize = 7;

pub(super) const VERTICAL_OVERSCAN_PX: f32 = 400.0;

pub(super) fn visual_block_outer_height(block: &VisualBlock<'_>) -> f32 {
    match block {
        VisualBlock::Solo(_) => ROW_HEIGHT,
        VisualBlock::Group { tasks, .. } => group_box_height(tasks.len()) + GROUP_MARGIN_Y * 2.0,
    }
}

pub(super) struct VisibleBlockRange {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) top_spacer: f32,
    pub(super) bottom_spacer: f32,
}

pub(super) fn compute_visible_block_range(
    blocks: &[VisualBlock<'_>],
    content_height: f32,
    scroll_y: f32,
    viewport_height: f32,
) -> VisibleBlockRange {
    let upper = (scroll_y - VERTICAL_OVERSCAN_PX).max(0.0);
    let lower = scroll_y + viewport_height.max(ROW_HEIGHT) + VERTICAL_OVERSCAN_PX;
    let mut cursor = 0.0_f32;
    let mut first: Option<(usize, f32)> = None;
    let mut last_end = 0.0_f32;
    let mut last_index = 0_usize;
    for (index, block) in blocks.iter().enumerate() {
        let height = visual_block_outer_height(block);
        let end = cursor + height;
        if end > upper && cursor < lower {
            if first.is_none() {
                first = Some((index, cursor));
            }
            last_end = end;
            last_index = index;
        }
        cursor += height;
    }
    if let Some((start, top_spacer)) = first {
        VisibleBlockRange {
            start,
            end: last_index + 1,
            top_spacer,
            bottom_spacer: (content_height - last_end).max(0.0),
        }
    } else {
        VisibleBlockRange {
            start: 0,
            end: 0,
            top_spacer: content_height.max(0.0),
            bottom_spacer: 0.0,
        }
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub(super) fn compute_visible_day_range(
    total_days: usize,
    day_width: f32,
    timeline_scroll_left: f32,
    viewport_width: f32,
) -> (usize, usize) {
    if total_days == 0 || !day_width.is_finite() || day_width <= 0.0 {
        return (0, 0);
    }
    let scroll_x = (-timeline_scroll_left).max(0.0);
    let overscan_px = f32_from_usize(HORIZONTAL_OVERSCAN_DAYS) * day_width;
    let start_px = (scroll_x - overscan_px).max(0.0);
    let end_px = scroll_x + viewport_width.max(day_width) + overscan_px;
    let start = ((start_px / day_width).floor() as usize).min(total_days.saturating_sub(1));
    let end = ((end_px / day_width).ceil() as usize).clamp(start + 1, total_days);
    (start, end)
}

pub(super) fn compute_month_spans(
    timeline_start: CivilDate,
    total_days: usize,
) -> Vec<(i32, u8, usize)> {
    let mut month_spans: Vec<(i32, u8, usize)> = Vec::new();
    for offset in 0..total_days {
        let date = timeline_start.add_days(i64::try_from(offset).unwrap_or(0));
        if let Some(last) = month_spans.last_mut()
            && last.0 == date.year()
            && last.1 == date.month()
        {
            last.2 += 1;
        } else {
            month_spans.push((date.year(), date.month(), 1));
        }
    }
    month_spans
}

#[allow(clippy::cast_possible_truncation)]
pub(super) fn timeline_date_at_x(
    content_origin_x: f32,
    x: f32,
    timeline_start: CivilDate,
    day_width: f32,
) -> CivilDate {
    if !day_width.is_finite() || day_width <= 0.0 {
        return timeline_start;
    }
    let offset = ((x - content_origin_x) / day_width).floor() as i64;
    timeline_start.add_days(offset)
}

pub(super) fn build_project_release_summary(
    project: &Project,
    upcoming: Option<&ProjectRelease>,
) -> Option<String> {
    let cur = project.current_version.trim();
    let next = upcoming.map_or("", |release| release.version.trim());
    let mut parts = Vec::new();
    match (cur.is_empty(), next.is_empty()) {
        (false, false) => parts.push(format!("{cur} → {next}")),
        (false, true) => parts.push(format!("当前 {cur}")),
        (true, false) => parts.push(format!("下版 {next}")),
        (true, true) => {}
    }
    if let Some(date) = upcoming.and_then(|release| release.release_date) {
        parts.push(format!("预计发布 {}", date.format_iso()));
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" · "))
    }
}

/// Computes the exact rendered table-pane width (0 when calendar-only mode is active).
pub(crate) fn compute_effective_pane_width(view: &WorkspaceView) -> f32 {
    if view.calendar_only {
        return 0.0;
    }
    let base_total = view.total_table_columns_width();
    view.table_pane_width.min(base_total)
}

#[allow(clippy::cast_precision_loss)]
pub(super) fn f32_from_usize(value: usize) -> f32 {
    value as f32
}

#[allow(clippy::cast_precision_loss)]
pub(super) fn f32_from_i64(value: i64) -> f32 {
    value as f32
}

/// Shared timeline geometry, theme, and precomputed per-task override index.
pub(super) struct TimelineRenderCtx<'a> {
    pub(super) view: &'a WorkspaceView,
    pub(super) timeline_start: CivilDate,
    pub(super) total_days: usize,
    pub(super) day_width: f32,
    pub(super) timeline_viewport_width: f32,
    pub(super) today: CivilDate,
    pub(super) theme: Theme,
    pub(super) task_overrides: &'a HashMap<TaskId, Vec<usize>>,
    pub(super) calendar_overrides: &'a [WorkdayOverride],
}

/// Extra inputs needed by the Gantt body renderer beyond the shared timeline context.
pub(super) struct GanttBodyProps<'a> {
    pub(super) window_height: f32,
    pub(super) visible_tasks: &'a [&'a Task],
    pub(super) day_kinds: &'a [DayKind],
    pub(super) calendar_spans: &'a [CalendarSpan],
    pub(super) gantt_width: f32,
}

#[cfg(test)]
mod tests {
    use super::{
        INSPECTOR_RAIL_WIDTH, MAX_INSPECTOR_WIDTH, MIN_INSPECTOR_WIDTH, clamp_inspector_width,
    };

    #[test]
    fn clamps_inspector_width_to_bounds_and_viewport() {
        assert_eq!(clamp_inspector_width(340.0, 1400.0, 250.0), 340.0);
        assert_eq!(
            clamp_inspector_width(100.0, 1400.0, 250.0),
            MIN_INSPECTOR_WIDTH
        );
        assert_eq!(
            clamp_inspector_width(900.0, 1400.0, 250.0),
            MAX_INSPECTOR_WIDTH
        );
        let narrow = clamp_inspector_width(600.0, 700.0, 0.0);
        let expected_available = 700.0 - INSPECTOR_RAIL_WIDTH - 160.0;
        assert!((narrow - expected_available).abs() < f32::EPSILON);
        assert!(narrow >= MIN_INSPECTOR_WIDTH);
    }
}
