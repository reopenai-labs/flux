use crate::Theme;
use crate::workspace::WorkspaceView;
use flux_core::{
    CalendarSpan, CivilDate, DayKind, Project, ProjectRelease, ProjectReleaseId, Task, TaskGroup,
    TaskId, TaskLifecycleTier, WorkdayOverride, group_lifecycle_tier,
};
use gpui::{
    Context, FontWeight, Hsla, IntoElement, Render, SharedString, Window, div, prelude::*, px, rgb,
};
use std::collections::{HashMap, HashSet};

pub(crate) const INSPECTOR_RAIL_WIDTH: f32 = 36.0;
pub(crate) const INSPECTOR_RAIL_WIDTH_LABELED: f32 = 54.0;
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

pub(crate) const ROW_HEIGHT: f32 = 40.0;

pub(crate) const HISTORY_RELEASE_HEADER_HEIGHT: f32 = 26.0;

pub(super) const HISTORY_ANCHOR_BAR_HEIGHT: f32 = 32.0;

pub(super) const HISTORY_BUFFER_DAYS: i64 = 0;

pub(super) const HISTORY_EVICT_DAYS: i64 = 3;

pub(crate) const GROUP_HEADER_HEIGHT: f32 = 28.0;

pub(super) const GROUP_MARGIN_Y: f32 = 5.0;

pub(super) const MILESTONE_TRACK_HEIGHT: f32 = 24.0;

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
    pub(super) id: ProjectReleaseId,
    pub(super) date: CivilDate,
    pub(super) label: SharedString,
    pub(super) released: bool,
}

pub(super) const COLUMN_HEADERS: [&str; 8] = [
    "任务名称",
    "优先级",
    "负责人",
    "当前阶段",
    "里程碑",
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

pub(crate) enum VisualBlock<'a> {
    Solo(&'a Task),
    Group {
        group: &'a TaskGroup,
        tasks: Vec<&'a Task>,
    },
    /// Lightweight release chapter header grouping historical tasks by release version.
    HistoryReleaseHeader {
        release_id: Option<ProjectReleaseId>,
        version: SharedString,
        release_date: Option<CivilDate>,
        count: usize,
    },
    /// Blank quick-add task row anchored at the end of the active iteration section.
    ActiveQuickAddRow(usize),
}

pub(crate) fn build_visual_blocks<'a>(
    tasks: &[&'a Task],
    groups: &'a [TaskGroup],
) -> Vec<VisualBlock<'a>> {
    let group_map: std::collections::HashMap<flux_core::TaskGroupId, &'a TaskGroup> =
        groups.iter().map(|g| (g.id, g)).collect();
    let mut blocks: Vec<VisualBlock<'a>> = Vec::with_capacity(tasks.len());
    for &task in tasks {
        if let Some(gid) = task.group_id
            && let Some(&group) = group_map.get(&gid)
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

pub(crate) fn blocks_total_height(blocks: &[VisualBlock<'_>], blank_rows: usize) -> f32 {
    let content: f32 = blocks.iter().map(visual_block_outer_height).sum();
    content + f32_from_usize(blank_rows) * ROW_HEIGHT
}

pub(crate) fn blocks_total_height_for_workspace(blocks: &[VisualBlock<'_>]) -> f32 {
    blocks_total_height(blocks, 0)
}

pub(super) const HORIZONTAL_OVERSCAN_DAYS: usize = 2;

pub(super) const VERTICAL_OVERSCAN_PX: f32 = 400.0;

pub(super) fn visual_block_outer_height(block: &VisualBlock<'_>) -> f32 {
    match block {
        VisualBlock::Solo(_) | VisualBlock::ActiveQuickAddRow(_) => ROW_HEIGHT,
        VisualBlock::Group { tasks, .. } => group_box_height(tasks.len()) + GROUP_MARGIN_Y * 2.0,
        VisualBlock::HistoryReleaseHeader { .. } => HISTORY_RELEASE_HEADER_HEIGHT,
    }
}

/// Cache key for skipping per-frame historical release grouping/sorting during 120Hz scrolling.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct PartitionCacheKey {
    pub(crate) view_start: CivilDate,
    pub(crate) view_end: CivilDate,
    pub(crate) today: CivilDate,
    pub(crate) tasks_version: u64,
    pub(crate) filter_version: u64,
    pub(crate) releases_hash: u64,
    pub(crate) filters_active: bool,
    pub(crate) dragged_task_id: Option<TaskId>,
    pub(crate) retained_revision: u64,
}

/// Index-based cached block so `WorkspaceView` can reuse partition results without borrows.
#[derive(Clone)]
pub(crate) enum CachedVisualBlock {
    Solo(usize),
    Group {
        group_idx: usize,
        task_indices: Vec<usize>,
    },
    HistoryReleaseHeader {
        release_id: Option<ProjectReleaseId>,
        version: SharedString,
        release_date: Option<CivilDate>,
        count: usize,
    },
    ActiveQuickAddRow(usize),
}

#[derive(Clone)]
pub(crate) struct CachedViewportPartition {
    pub(crate) key: PartitionCacheKey,
    pub(crate) blocks: Vec<CachedVisualBlock>,
    pub(crate) prefix_heights: Vec<f32>,
    pub(crate) active_task_count: usize,
    pub(crate) collapse_active_to_sticky_bar: bool,
}

impl CachedViewportPartition {
    pub(crate) fn from_partition(
        key: PartitionCacheKey,
        partition: &ViewportPartition<'_>,
        visible_tasks: &[&Task],
        task_groups: &[TaskGroup],
    ) -> Self {
        let task_idx_map: HashMap<TaskId, usize> = visible_tasks
            .iter()
            .enumerate()
            .map(|(i, t)| (t.id, i))
            .collect();
        let group_idx_map: HashMap<flux_core::TaskGroupId, usize> = task_groups
            .iter()
            .enumerate()
            .map(|(i, g)| (g.id, i))
            .collect();
        let blocks = partition
            .blocks
            .iter()
            .filter_map(|block| match block {
                VisualBlock::Solo(task) => task_idx_map
                    .get(&task.id)
                    .copied()
                    .map(CachedVisualBlock::Solo),
                VisualBlock::Group { group, tasks } => {
                    let group_idx = *group_idx_map.get(&group.id)?;
                    let task_indices: Vec<usize> = tasks
                        .iter()
                        .filter_map(|t| task_idx_map.get(&t.id).copied())
                        .collect();
                    (!task_indices.is_empty()).then_some(CachedVisualBlock::Group {
                        group_idx,
                        task_indices,
                    })
                }
                VisualBlock::HistoryReleaseHeader {
                    release_id,
                    version,
                    release_date,
                    count,
                } => Some(CachedVisualBlock::HistoryReleaseHeader {
                    release_id: *release_id,
                    version: version.clone(),
                    release_date: *release_date,
                    count: *count,
                }),
                VisualBlock::ActiveQuickAddRow(idx) => {
                    Some(CachedVisualBlock::ActiveQuickAddRow(*idx))
                }
            })
            .collect();
        let prefix_heights = build_block_prefix_heights(&partition.blocks);
        Self {
            key,
            blocks,
            prefix_heights,
            active_task_count: partition.active_task_count,
            collapse_active_to_sticky_bar: partition.collapse_active_to_sticky_bar,
        }
    }

    pub(crate) fn materialize<'a>(
        &self,
        visible_tasks: &[&'a Task],
        task_groups: &'a [TaskGroup],
    ) -> Vec<VisualBlock<'a>> {
        self.blocks
            .iter()
            .filter_map(|block| match block {
                CachedVisualBlock::Solo(idx) => {
                    visible_tasks.get(*idx).copied().map(VisualBlock::Solo)
                }
                CachedVisualBlock::Group {
                    group_idx,
                    task_indices,
                } => {
                    let group = task_groups.get(*group_idx)?;
                    let tasks: Vec<&'a Task> = task_indices
                        .iter()
                        .filter_map(|&idx| visible_tasks.get(idx).copied())
                        .collect();
                    (!tasks.is_empty()).then_some(VisualBlock::Group { group, tasks })
                }
                CachedVisualBlock::HistoryReleaseHeader {
                    release_id,
                    version,
                    release_date,
                    count,
                } => Some(VisualBlock::HistoryReleaseHeader {
                    release_id: *release_id,
                    version: version.clone(),
                    release_date: *release_date,
                    count: *count,
                }),
                CachedVisualBlock::ActiveQuickAddRow(idx) => {
                    Some(VisualBlock::ActiveQuickAddRow(*idx))
                }
            })
            .collect()
    }
}

/// Partitioned viewport layout for daily scheduling vs. historical timeline evolution (PRD Module 1).
pub(crate) struct ViewportPartition<'a> {
    pub(crate) blocks: Vec<VisualBlock<'a>>,
    pub(crate) active_task_count: usize,
    pub(crate) collapse_active_to_sticky_bar: bool,
    pub(crate) in_buffer_history_ids: HashSet<TaskId>,
    pub(crate) evict_keep_history_ids: HashSet<TaskId>,
}

fn block_date_span(block: &VisualBlock<'_>) -> Option<(CivilDate, CivilDate)> {
    match block {
        VisualBlock::Solo(task) => task
            .scheduled_dates()
            .map(|(start, end)| (start, end.max(start))),
        VisualBlock::Group { tasks, .. } => {
            let min_start = tasks.iter().filter_map(|t| t.start_date()).min()?;
            let max_end = tasks
                .iter()
                .filter_map(|t| t.scheduled_dates().map(|(s, e)| e.max(s)))
                .max()?;
            Some((min_start, max_end))
        }
        VisualBlock::HistoryReleaseHeader { .. } | VisualBlock::ActiveQuickAddRow(_) => None,
    }
}

fn block_primary_release_id(
    block: &VisualBlock<'_>,
    release_map: &std::collections::HashMap<flux_core::ProjectReleaseId, &ProjectRelease>,
) -> Option<ProjectReleaseId> {
    match block {
        VisualBlock::Solo(task) => task.release_id,
        VisualBlock::Group { tasks, .. } => {
            tasks.iter().filter_map(|t| t.release_id).max_by_key(|rid| {
                (
                    release_map.get(rid).and_then(|r| r.release_date),
                    rid.as_i64(),
                )
            })
        }
        VisualBlock::HistoryReleaseHeader { .. } | VisualBlock::ActiveQuickAddRow(_) => None,
    }
}

fn push_block_task_ids(block: &VisualBlock<'_>, out: &mut Vec<TaskId>) {
    match block {
        VisualBlock::Solo(task) => out.push(task.id),
        VisualBlock::Group { tasks, .. } => out.extend(tasks.iter().map(|t| t.id)),
        VisualBlock::HistoryReleaseHeader { .. } | VisualBlock::ActiveQuickAddRow(_) => {}
    }
}

fn block_task_ids(block: &VisualBlock<'_>) -> Vec<TaskId> {
    let mut out = Vec::new();
    push_block_task_ids(block, &mut out);
    out
}

fn block_is_historical(
    block: &VisualBlock<'_>,
    releases: &[ProjectRelease],
    today: CivilDate,
    dragged_task_id: Option<TaskId>,
) -> bool {
    match block {
        VisualBlock::Solo(task) => {
            if dragged_task_id == Some(task.id) {
                return false;
            }
            task.lifecycle_tier(releases, today) == TaskLifecycleTier::Historical
        }
        VisualBlock::Group { tasks, .. } => {
            if let Some(drag_id) = dragged_task_id
                && tasks.iter().any(|t| t.id == drag_id)
            {
                return false;
            }
            group_lifecycle_tier(tasks, releases, today) == TaskLifecycleTier::Historical
        }
        VisualBlock::HistoryReleaseHeader { .. } | VisualBlock::ActiveQuickAddRow(_) => false,
    }
}

struct GroupedHistory<'a> {
    blocks: Vec<VisualBlock<'a>>,
    in_buffer_ids: HashSet<TaskId>,
    evict_keep_ids: HashSet<TaskId>,
}

#[allow(clippy::too_many_lines)]
fn group_visible_history_by_release<'a>(
    historical_blocks: Vec<VisualBlock<'a>>,
    releases: &[ProjectRelease],
    view_start: CivilDate,
    view_end: CivilDate,
    retained_history_ids: &HashSet<TaskId>,
) -> GroupedHistory<'a> {
    let buf_start = view_start.add_days(-HISTORY_BUFFER_DAYS);
    let buf_end = view_end.add_days(HISTORY_BUFFER_DAYS);
    let evict_start = view_start.add_days(-HISTORY_EVICT_DAYS);
    let evict_end = view_end.add_days(HISTORY_EVICT_DAYS);

    let release_map: HashMap<ProjectReleaseId, &ProjectRelease> =
        releases.iter().map(|r| (r.id, r)).collect();

    let mut in_buffer_ids = HashSet::new();
    let mut evict_keep_ids = HashSet::new();

    // Step 1: Aggregate release-bound historical blocks by primary_release_id so
    // each release milestone activates/evicts atomically as a whole (UX-1 & UX-2),
    // preventing task counts from jumping while panning across a milestone.
    let mut release_groups: Vec<(ProjectReleaseId, Vec<VisualBlock<'a>>, Vec<TaskId>)> = Vec::new();
    let mut release_group_index: HashMap<ProjectReleaseId, usize> = HashMap::new();
    let mut unbound_blocks: Vec<VisualBlock<'a>> = Vec::new();

    for block in historical_blocks {
        let rid = block_primary_release_id(&block, &release_map)
            .filter(|id| release_map.contains_key(id));
        if let Some(rid) = rid {
            if let Some(&idx) = release_group_index.get(&rid) {
                push_block_task_ids(&block, &mut release_groups[idx].2);
                release_groups[idx].1.push(block);
            } else {
                let idx = release_groups.len();
                release_group_index.insert(rid, idx);
                let mut ids = Vec::new();
                push_block_task_ids(&block, &mut ids);
                release_groups.push((rid, vec![block], ids));
            }
        } else {
            unbound_blocks.push(block);
        }
    }

    let mut release_buckets: Vec<(Option<ProjectReleaseId>, Vec<VisualBlock<'a>>, usize)> =
        Vec::new();

    for (rid, group_blocks, all_ids) in release_groups {
        let release_date = release_map.get(&rid).and_then(|rel| rel.release_date);
        let mut min_start: Option<CivilDate> = release_date;
        let mut max_end: Option<CivilDate> = release_date;
        for block in &group_blocks {
            if let Some((start, end)) = block_date_span(block) {
                min_start = Some(min_start.map_or(start, |cur| cur.min(start)));
                max_end = Some(max_end.map_or(end, |cur| cur.max(end)));
            }
        }
        let span = min_start.zip(max_end);
        let in_buf = span.is_some_and(|(start, end)| end >= buf_start && start <= buf_end);
        let in_evict = span.is_some_and(|(start, end)| end >= evict_start && start <= evict_end);
        if in_buf {
            in_buffer_ids.extend(all_ids.iter().copied());
        }
        if in_evict {
            evict_keep_ids.extend(all_ids.iter().copied());
        }
        let retained = in_evict && all_ids.iter().any(|id| retained_history_ids.contains(id));
        if in_buf || retained {
            let count = all_ids.len();
            release_buckets.push((Some(rid), group_blocks, count));
        }
    }

    // Step 2: Unbound historical blocks ("其他已上线") keep per-block viewport
    // intersection so an ancient orphan task does not pull in unrelated history.
    let mut visible_unbound: Vec<VisualBlock<'a>> = Vec::new();
    let mut visible_unbound_count = 0usize;
    for block in unbound_blocks {
        let ids = block_task_ids(&block);
        let span = block_date_span(&block);
        let in_buf = span.is_some_and(|(start, end)| end >= buf_start && start <= buf_end);
        let in_evict = span.is_some_and(|(start, end)| end >= evict_start && start <= evict_end);
        if in_buf {
            in_buffer_ids.extend(ids.iter().copied());
        }
        if in_evict {
            evict_keep_ids.extend(ids.iter().copied());
        }
        let retained = in_evict && ids.iter().any(|id| retained_history_ids.contains(id));
        if in_buf || retained {
            let count = ids.len();
            visible_unbound_count += count;
            visible_unbound.push(block);
        }
    }
    if !visible_unbound.is_empty() {
        release_buckets.push((None, visible_unbound, visible_unbound_count));
    }

    // Sort release chapters: dated releases desc -> undated releases desc -> unbound ("其他已上线") last.
    release_buckets.sort_by(|a, b| {
        let key_for = |rid: Option<ProjectReleaseId>| -> (u8, Option<CivilDate>, i64) {
            match rid.and_then(|id| release_map.get(&id).copied()) {
                Some(rel) if rel.release_date.is_some() => (2, rel.release_date, rel.id.as_i64()),
                Some(rel) => (1, None, rel.id.as_i64()),
                None => (0, None, 0),
            }
        };
        key_for(b.0).cmp(&key_for(a.0))
    });

    let mut blocks: Vec<VisualBlock<'a>> = Vec::new();
    for (rid, bucket_blocks, bucket_count) in release_buckets {
        let (version, release_date): (SharedString, Option<CivilDate>) =
            match rid.and_then(|id| release_map.get(&id).copied()) {
                Some(rel) => (rel.version.clone().into(), rel.release_date),
                None => ("其他已上线".into(), None),
            };
        blocks.push(VisualBlock::HistoryReleaseHeader {
            release_id: rid,
            version,
            release_date,
            count: bucket_count,
        });
        blocks.extend(bucket_blocks);
    }

    GroupedHistory {
        blocks,
        in_buffer_ids,
        evict_keep_ids,
    }
}

/// Partitions visual blocks into active/cooling-off workspace and viewport-driven
/// historical evolution blocks grouped by release version (release date desc),
/// with strict `[view_start, view_end]` intersection (±3d drag eviction) and
/// sticky-bar collapse detection.
#[allow(clippy::too_many_arguments)]
pub(crate) fn partition_viewport_blocks<'a>(
    raw_blocks: Vec<VisualBlock<'a>>,
    releases: &[ProjectRelease],
    today: CivilDate,
    view_start: CivilDate,
    view_end: CivilDate,
    retained_history_ids: &HashSet<TaskId>,
    dragged_task_id: Option<TaskId>,
) -> ViewportPartition<'a> {
    let mut active_blocks = Vec::new();
    let mut historical_blocks = Vec::new();
    let mut active_task_count = 0usize;
    let mut any_active_in_view = false;
    let mut all_active_to_right = true;

    for block in raw_blocks {
        if block_is_historical(&block, releases, today, dragged_task_id) {
            historical_blocks.push(block);
        } else {
            let count = match &block {
                VisualBlock::Solo(_) => 1,
                VisualBlock::Group { tasks, .. } => tasks.len(),
                VisualBlock::HistoryReleaseHeader { .. } | VisualBlock::ActiveQuickAddRow(_) => 0,
            };
            active_task_count += count;
            if let Some((start, end)) = block_date_span(&block) {
                if end >= view_start && start <= view_end {
                    any_active_in_view = true;
                }
                if start <= view_end {
                    all_active_to_right = false;
                }
            }
            active_blocks.push(block);
        }
    }

    let grouped = group_visible_history_by_release(
        historical_blocks,
        releases,
        view_start,
        view_end,
        retained_history_ids,
    );

    let today_near_viewport = today >= view_start.add_days(-7) && today <= view_end.add_days(7);
    let collapse_active_to_sticky_bar =
        active_task_count > 0 && !today_near_viewport && !any_active_in_view && all_active_to_right;

    let mut blocks = Vec::new();
    if collapse_active_to_sticky_bar {
        blocks.extend(grouped.blocks);
    } else {
        blocks.extend(active_blocks);
        blocks.push(VisualBlock::ActiveQuickAddRow(0));
        blocks.push(VisualBlock::ActiveQuickAddRow(1));
        blocks.push(VisualBlock::ActiveQuickAddRow(2));
        if !grouped.blocks.is_empty() {
            blocks.extend(grouped.blocks);
        }
    }

    ViewportPartition {
        blocks,
        active_task_count,
        collapse_active_to_sticky_bar,
        in_buffer_history_ids: grouped.in_buffer_ids,
        evict_keep_history_ids: grouped.evict_keep_ids,
    }
}

/// Finds the first visible task at or below `scroll_y` and its Y offset for Scroll Anchoring.
pub(super) fn find_top_anchor_task(
    blocks: &[VisualBlock<'_>],
    scroll_y: f32,
) -> Option<(TaskId, f32)> {
    let mut y = 0.0_f32;
    for block in blocks {
        let h = visual_block_outer_height(block);
        if y + h > scroll_y {
            match block {
                VisualBlock::Solo(task) => return Some((task.id, y)),
                VisualBlock::Group { tasks, .. } => {
                    if let Some(first) = tasks.first() {
                        return Some((first.id, y));
                    }
                }
                VisualBlock::HistoryReleaseHeader { .. } | VisualBlock::ActiveQuickAddRow(_) => {}
            }
        }
        y += h;
    }
    None
}

/// Finds the current Y offset of `anchor_task_id` within `blocks`.
pub(crate) fn find_task_y_offset(
    blocks: &[VisualBlock<'_>],
    anchor_task_id: TaskId,
) -> Option<f32> {
    let mut y = 0.0_f32;
    for block in blocks {
        match block {
            VisualBlock::Solo(task) if task.id == anchor_task_id => return Some(y),
            VisualBlock::Group { tasks, .. } if tasks.iter().any(|t| t.id == anchor_task_id) => {
                return Some(y);
            }
            _ => {}
        }
        y += visual_block_outer_height(block);
    }
    None
}

pub(super) struct VisibleBlockRange {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) top_spacer: f32,
    pub(super) bottom_spacer: f32,
}

/// Precomputes cumulative outer heights (`prefix[0] = 0.0`, `prefix[i + 1] = prefix[i] + h_i`)
/// for `O(log B)` visible block lookup.
pub(super) fn build_block_prefix_heights(blocks: &[VisualBlock<'_>]) -> Vec<f32> {
    let mut prefix = Vec::with_capacity(blocks.len() + 1);
    let mut cursor = 0.0_f32;
    prefix.push(0.0);
    for block in blocks {
        cursor += visual_block_outer_height(block);
        prefix.push(cursor);
    }
    prefix
}

/// `O(log B)` visible block range lookup over precomputed block prefix heights.
pub(super) fn compute_visible_block_range_indexed(
    prefix_heights: &[f32],
    scroll_y: f32,
    viewport_height: f32,
) -> VisibleBlockRange {
    let block_count = prefix_heights.len().saturating_sub(1);
    let content_height = prefix_heights.last().copied().unwrap_or(0.0);
    if block_count == 0 {
        return VisibleBlockRange {
            start: 0,
            end: 0,
            top_spacer: 0.0,
            bottom_spacer: 0.0,
        };
    }
    let upper = (scroll_y - VERTICAL_OVERSCAN_PX).max(0.0);
    let lower = scroll_y + viewport_height.max(ROW_HEIGHT) + VERTICAL_OVERSCAN_PX;
    let start = prefix_heights[1..].partition_point(|&end_y| end_y <= upper);
    let end = prefix_heights[..block_count].partition_point(|&start_y| start_y < lower);
    if start < end {
        VisibleBlockRange {
            start,
            end,
            top_spacer: prefix_heights[start],
            bottom_spacer: (content_height - prefix_heights[end]).max(0.0),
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

/// Secondary row-level virtualization range inside a `VisualBlock::Group`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct VisibleGroupRows {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) top_spacer: f32,
    pub(super) bottom_spacer: f32,
}

/// Clips the visible task row indices inside a group block so very large groups
/// (hundreds or thousands of tasks) only mount rows overlapping the viewport.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub(super) fn compute_visible_group_rows(
    task_count: usize,
    group_top_y: f32,
    scroll_y: f32,
    viewport_height: f32,
) -> VisibleGroupRows {
    if task_count == 0 {
        return VisibleGroupRows {
            start: 0,
            end: 0,
            top_spacer: 0.0,
            bottom_spacer: 0.0,
        };
    }
    let rows_origin_y = group_top_y + GROUP_MARGIN_Y + GROUP_HEADER_HEIGHT;
    let upper = (scroll_y - VERTICAL_OVERSCAN_PX - rows_origin_y).max(0.0);
    let lower = (scroll_y + viewport_height.max(ROW_HEIGHT) + VERTICAL_OVERSCAN_PX - rows_origin_y)
        .max(0.0);
    let start = ((upper / ROW_HEIGHT).floor() as usize).min(task_count);
    let end = ((lower / ROW_HEIGHT).ceil() as usize).clamp(start, task_count);
    VisibleGroupRows {
        start,
        end,
        top_spacer: f32_from_usize(start) * ROW_HEIGHT,
        bottom_spacer: f32_from_usize(task_count.saturating_sub(end)) * ROW_HEIGHT,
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
        parts.push(format!("预计上线 {}", date.format_iso()));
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

    #[test]
    #[allow(clippy::too_many_lines)]
    fn viewport_partition_handles_history_band_sticky_bar_and_scroll_anchoring() {
        use super::{
            VisualBlock, build_visual_blocks, find_task_y_offset, find_top_anchor_task,
            partition_viewport_blocks,
        };
        use flux_core::{
            CivilDate, ProjectId, ProjectRelease, ProjectReleaseId, Task, TaskId, TaskPriority,
            TaskStatus,
        };
        use std::collections::HashSet;

        let today = CivilDate::from_epoch_days(20_200);
        let make =
            |id: i64, start_off: i64, end_off: i64, status: TaskStatus, rid: Option<i64>| Task {
                id: TaskId(id),
                project_id: ProjectId(1),
                title: format!("T{id}"),
                priority: TaskPriority::P1,
                assignees: Vec::new(),
                release_id: rid.map(ProjectReleaseId),
                completed_at: (status == TaskStatus::Done).then(|| today.add_days(end_off)),
                schedule: flux_core::TaskSchedule::Scheduled {
                    start_date: today.add_days(start_off),
                    end_date: today.add_days(end_off),
                },
                status,
                sort_order: id,
                group_id: None,
                stages: Vec::new(),
                milestones: Vec::new(),
                description: String::new(),
                links: Vec::new(),
                links_raw_corrupted: None,
            };
        let releases = vec![
            ProjectRelease {
                id: ProjectReleaseId(1),
                project_id: ProjectId(1),
                version: "v1.0".into(),
                release_date: Some(today.add_days(-40)),
                released: true,
                notes: String::new(),
                links: Vec::new(),
                links_raw_corrupted: None,
            },
            ProjectRelease {
                id: ProjectReleaseId(2),
                project_id: ProjectId(1),
                version: "v1.1".into(),
                release_date: Some(today.add_days(10)),
                released: false,
                notes: String::new(),
                links: Vec::new(),
                links_raw_corrupted: None,
            },
        ];
        let active_task = make(1, -2, 5, TaskStatus::InProgress, Some(2));
        let old_task = make(2, -45, -40, TaskStatus::Done, Some(1));
        let refs = vec![&active_task, &old_task];

        // 1. Daily scheduling view around today: active stays visible, distant history hidden.
        let daily = partition_viewport_blocks(
            build_visual_blocks(&refs, &[]),
            &releases,
            today,
            today.add_days(-5),
            today.add_days(15),
            &HashSet::new(),
            None,
        );
        assert!(!daily.collapse_active_to_sticky_bar);
        assert_eq!(daily.active_task_count, 1);
        assert_eq!(daily.blocks.len(), 4);
        assert!(matches!(daily.blocks[1], VisualBlock::ActiveQuickAddRow(0)));
        assert!(matches!(daily.blocks[2], VisualBlock::ActiveQuickAddRow(1)));
        assert!(matches!(daily.blocks[3], VisualBlock::ActiveQuickAddRow(2)));

        // 2. Dragged left into history: active collapses into sticky bar, release header + history appear at top.
        let history = partition_viewport_blocks(
            build_visual_blocks(&refs, &[]),
            &releases,
            today,
            today.add_days(-55),
            today.add_days(-35),
            &HashSet::new(),
            None,
        );
        assert!(history.collapse_active_to_sticky_bar);
        assert_eq!(history.active_task_count, 1);
        assert_eq!(history.blocks.len(), 2);
        assert!(matches!(
            &history.blocks[0],
            VisualBlock::HistoryReleaseHeader {
                release_id: Some(ProjectReleaseId(1)),
                count: 1,
                ..
            }
        ));
        assert!(matches!(history.blocks[1], VisualBlock::Solo(t) if t.id == TaskId(2)));

        // 3. E12: project with 0 active tasks never collapses into a "0 项" sticky bar.
        let only_old = vec![&old_task];
        let zero_active = partition_viewport_blocks(
            build_visual_blocks(&only_old, &[]),
            &releases,
            today,
            today.add_days(-55),
            today.add_days(-35),
            &HashSet::new(),
            None,
        );
        assert!(!zero_active.collapse_active_to_sticky_bar);
        assert_eq!(zero_active.active_task_count, 0);

        // 4. Scroll anchoring includes the 26px release header height deterministically.
        let anchor = find_top_anchor_task(&history.blocks, 0.0);
        assert_eq!(
            anchor,
            Some((TaskId(2), super::HISTORY_RELEASE_HEADER_HEIGHT))
        );
        assert_eq!(
            find_task_y_offset(&history.blocks, TaskId(2)),
            Some(super::HISTORY_RELEASE_HEADER_HEIGHT)
        );
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn viewport_partition_tight_intersection_and_eviction() {
        use super::{VisualBlock, build_visual_blocks, partition_viewport_blocks};
        use flux_core::{
            CivilDate, ProjectId, ProjectRelease, ProjectReleaseId, Task, TaskId, TaskPriority,
            TaskStatus,
        };
        use std::collections::HashSet;

        let today = CivilDate::from_epoch_days(20_200);
        let make =
            |id: i64, start_off: i64, end_off: i64, status: TaskStatus, rid: Option<i64>| Task {
                id: TaskId(id),
                project_id: ProjectId(1),
                title: format!("T{id}"),
                priority: TaskPriority::P1,
                assignees: Vec::new(),
                release_id: rid.map(ProjectReleaseId),
                completed_at: (status == TaskStatus::Done).then(|| today.add_days(end_off)),
                schedule: flux_core::TaskSchedule::Scheduled {
                    start_date: today.add_days(start_off),
                    end_date: today.add_days(end_off),
                },
                status,
                sort_order: id,
                group_id: None,
                stages: Vec::new(),
                milestones: Vec::new(),
                description: String::new(),
                links: Vec::new(),
                links_raw_corrupted: None,
            };
        let releases = vec![
            ProjectRelease {
                id: ProjectReleaseId(1),
                project_id: ProjectId(1),
                version: "v1.0".into(),
                release_date: Some(today.add_days(-40)),
                released: true,
                notes: String::new(),
                links: Vec::new(),
                links_raw_corrupted: None,
            },
            ProjectRelease {
                id: ProjectReleaseId(2),
                project_id: ProjectId(1),
                version: "v1.1".into(),
                release_date: Some(today.add_days(-12)),
                released: true,
                notes: String::new(),
                links: Vec::new(),
                links_raw_corrupted: None,
            },
            ProjectRelease {
                id: ProjectReleaseId(3),
                project_id: ProjectId(1),
                version: "v1.2".into(),
                release_date: Some(today.add_days(10)),
                released: false,
                notes: String::new(),
                links: Vec::new(),
                links_raw_corrupted: None,
            },
        ];
        let active_task = make(1, -2, 5, TaskStatus::InProgress, Some(3));
        let old_task = make(2, -45, -40, TaskStatus::Done, Some(1));
        let dec_early_task = make(3, -21, -12, TaskStatus::Done, Some(2));
        let all_refs = vec![&active_task, &old_task, &dec_early_task];

        // Strict [view_start, view_end] intersection: ended at today - 12 (< view_start = today - 11) -> excluded.
        let clean_first_screen = partition_viewport_blocks(
            build_visual_blocks(&all_refs, &[]),
            &releases,
            today,
            today.add_days(-11),
            today.add_days(4),
            &HashSet::new(),
            None,
        );
        assert_eq!(clean_first_screen.blocks.len(), 4);
        assert!(matches!(clean_first_screen.blocks[0], VisualBlock::Solo(t) if t.id == TaskId(1)));
        assert!(matches!(
            clean_first_screen.blocks[1],
            VisualBlock::ActiveQuickAddRow(0)
        ));
        assert!(matches!(
            clean_first_screen.blocks[2],
            VisualBlock::ActiveQuickAddRow(1)
        ));
        assert!(matches!(
            clean_first_screen.blocks[3],
            VisualBlock::ActiveQuickAddRow(2)
        ));

        // Dragged left to old_task's month with dec_early_task still in retained_history_ids:
        // dec_early_task is > 3d past view_end so it is immediately evicted and old_task's chapter is at top.
        let stale_retained = HashSet::from([TaskId(3)]);
        let switched_month = partition_viewport_blocks(
            build_visual_blocks(&all_refs, &[]),
            &releases,
            today,
            today.add_days(-50),
            today.add_days(-35),
            &stale_retained,
            None,
        );
        assert!(switched_month.collapse_active_to_sticky_bar);
        assert_eq!(switched_month.blocks.len(), 2);
        assert!(matches!(
            &switched_month.blocks[0],
            VisualBlock::HistoryReleaseHeader {
                release_id: Some(ProjectReleaseId(1)),
                ..
            }
        ));
        assert!(matches!(switched_month.blocks[1], VisualBlock::Solo(t) if t.id == TaskId(2)));
        assert!(!switched_month.evict_keep_history_ids.contains(&TaskId(3)));
    }

    #[test]
    fn indexed_visible_block_range_handles_100k_blocks_and_matches_linear() {
        let count = 100_000_usize;
        let mut prefix = Vec::with_capacity(count + 1);
        prefix.push(0.0_f32);
        for i in 1..=count {
            prefix.push(super::f32_from_usize(i) * super::ROW_HEIGHT);
        }
        let scroll_y = 2_000_000.0_f32;
        let viewport_h = 800.0_f32;
        let range = super::compute_visible_block_range_indexed(&prefix, scroll_y, viewport_h);
        assert!(range.end > range.start);
        assert!(range.end - range.start < 64);
        assert!((range.top_spacer - prefix[range.start]).abs() < 0.01);
        assert!((range.bottom_spacer - (prefix[count] - prefix[range.end])).abs() < 0.01);
    }

    #[test]
    fn group_row_virtualization_clips_10k_task_group_to_viewport() {
        let rows = super::compute_visible_group_rows(10_000, 0.0, 40_000.0, 800.0);
        assert!(rows.end > rows.start);
        assert!(rows.end - rows.start < 64);
        assert!(rows.top_spacer > 39_000.0);
        assert!(rows.bottom_spacer > 300_000.0);
    }
}
