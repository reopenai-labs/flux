use super::BarDragMode;
use super::BarDragState;
use super::MAX_SIDEBAR_WIDTH;
use super::MAX_TABLE_PANE_WIDTH;
use super::MIN_COL_WIDTHS;
use super::MIN_SIDEBAR_WIDTH;
use super::MIN_TABLE_PANE_WIDTH;
use super::SIDEBAR_RESIZABLE;
use super::StageDragState;
use super::WorkspaceView;
use super::calendar::noon_timestamp;
use super::compute_default_left_date;
use crate::gantt::ProgressBucket;
use crate::gantt::{MIN_TIMELINE_WIDTH, clamp_inspector_width};
use flux_core::CivilDate;
use flux_core::StageId;
use flux_core::StageState;
use flux_core::TaskId;
use flux_core::TaskPatch;
use flux_core::TaskStatus;
use flux_core::UpdateStage;
use gpui::Context;
use gpui::MouseMoveEvent;
use gpui::MouseUpEvent;
use gpui::Window;
use gpui::point;
use gpui::px;
use std::sync::Arc;
use std::time::Duration;

/// Computes the maximum table-pane width while dragging the split divider.
/// The pane always stops at the summed width of the visible columns (and the
/// available window space).
pub(super) fn max_split_pane_width(
    total_cols_width: f32,
    sidebar_reserved: f32,
    viewport_width: f32,
) -> f32 {
    let available_max = (viewport_width - sidebar_reserved - 240.0)
        .clamp(MIN_TABLE_PANE_WIDTH, MAX_TABLE_PANE_WIDTH);
    total_cols_width.clamp(MIN_TABLE_PANE_WIDTH, available_max)
}

impl WorkspaceView {
    pub(crate) fn start_sidebar_resize(&mut self, start_x: f32, cx: &mut Context<'_, Self>) {
        if !SIDEBAR_RESIZABLE {
            return;
        }
        self.set_resizing_sidebar(Some((start_x, self.sidebar_width)));
        cx.notify();
    }

    pub(crate) fn start_split_resize(&mut self, start_x: f32, cx: &mut Context<'_, Self>) {
        self.set_resizing_split(Some((start_x, self.table_pane_width)));
        cx.notify();
    }

    pub(crate) fn start_inspector_resize(&mut self, start_x: f32, cx: &mut Context<'_, Self>) {
        self.set_resizing_inspector(Some((start_x, self.inspector_width)));
        cx.notify();
    }

    pub(crate) fn start_inspector_desc_resize(&mut self, start_y: f32, cx: &mut Context<'_, Self>) {
        let (min_h, max_h) = self.inspector_notes_bounds;
        let current_h = self.inspector_desc_height.clamp(min_h, max_h);
        self.inspector_desc_height = current_h;
        self.set_resizing_inspector_desc_height(Some((start_y, current_h)));
        cx.notify();
    }

    pub(crate) fn start_table_scrollbar_drag(&mut self, start_x: f32, cx: &mut Context<'_, Self>) {
        let current_scroll: f32 = (-f32::from(self.table_h_scroll.offset().x)).max(0.0);
        self.set_dragging_table_scrollbar(Some((start_x, current_scroll)));
        cx.notify();
    }

    pub(crate) fn set_hovered_stage(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        hovered: bool,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if hovered {
            if self.hovered_stage != Some((task_id, stage_id)) {
                self.hovered_stage = Some((task_id, stage_id));
                self.hover_anchor = window.mouse_position();
                cx.notify();
            }
        } else if self.hovered_stage == Some((task_id, stage_id)) {
            self.hovered_stage = None;
            cx.notify();
        }
    }

    pub(crate) fn toggle_progress_filter(
        &mut self,
        bucket: ProgressBucket,
        cx: &mut Context<'_, Self>,
    ) {
        let next = if self.filter_progress == Some(bucket) {
            None
        } else {
            Some(bucket)
        };
        self.filter_progress = next;
        if next.is_some() {
            self.filter_risky_only = false;
        }
        self.bump_filter_version();
        cx.notify();
    }

    pub(crate) fn toggle_delayed_filter(&mut self, cx: &mut Context<'_, Self>) {
        let next = !self.filter_risky_only;
        self.filter_risky_only = next;
        if next {
            self.filter_progress = None;
        }
        self.bump_filter_version();
        cx.notify();
    }

    pub(crate) fn set_hovered_wait_stage(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        hovered: bool,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if hovered {
            if self.hovered_wait_stage != Some((task_id, stage_id)) {
                self.hovered_wait_stage = Some((task_id, stage_id));
                self.hover_anchor = window.mouse_position();
                cx.notify();
            }
        } else if self.hovered_wait_stage == Some((task_id, stage_id)) {
            self.hovered_wait_stage = None;
            cx.notify();
        }
    }

    pub(crate) fn set_hovered_expected_stage(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        hovered: bool,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if hovered {
            self.hovered_expected_stage = Some((task_id, stage_id));
            self.hover_pending_task = None;
            self.hover_task_timer = None;
            self.hovered_timeline_task = Some(task_id);
            self.hover_anchor = window.mouse_position();
            cx.notify();
        } else if self.hovered_expected_stage == Some((task_id, stage_id)) {
            self.hovered_expected_stage = None;
            if self.bar_hovered_task == Some(task_id) {
                self.hovered_timeline_task = Some(task_id);
                self.hover_anchor = window.mouse_position();
            } else if self.hovered_timeline_task == Some(task_id) {
                self.hovered_timeline_task = None;
            }
            cx.notify();
        }
    }

    pub(crate) fn set_hovered_releases(
        &mut self,
        release_ids: Vec<flux_core::ProjectReleaseId>,
        date: Option<CivilDate>,
        hovered: bool,
        cx: &mut Context<'_, Self>,
    ) {
        if hovered {
            if self.hovered_release_ids != release_ids || self.hovered_release_date != date {
                self.hovered_release_ids = release_ids;
                self.hovered_release_date = date;
                cx.notify();
            }
        } else if self.hovered_release_ids == release_ids && self.hovered_release_date == date {
            self.hovered_release_ids.clear();
            self.hovered_release_date = None;
            cx.notify();
        }
    }

    /// Clears all timeline hover, pending-timer, and stage/expected-marker hover states.
    ///
    /// Returns `true` when any hover field was previously populated.
    pub(crate) fn clear_timeline_hover(&mut self) -> bool {
        let had_any = self.hovered_timeline_task.is_some()
            || self.hover_pending_task.is_some()
            || self.hover_task_timer.is_some()
            || self.bar_hovered_task.is_some()
            || self.hovered_stage.is_some()
            || self.hovered_wait_stage.is_some()
            || self.hovered_expected_stage.is_some();
        self.hovered_timeline_task = None;
        self.hover_pending_task = None;
        self.hover_task_timer = None;
        self.bar_hovered_task = None;
        self.hovered_stage = None;
        self.hovered_wait_stage = None;
        self.hovered_expected_stage = None;
        had_any
    }

    /// Dismisses any visible or pending hover card during active scrolling while
    /// preserving `bar_hovered_task` and stage hover state so moving slightly over
    /// the same bar after scrolling stops re-triggers the card smoothly.
    pub(crate) fn dismiss_hover_card_on_scroll(&mut self) -> bool {
        let had_any = self.hovered_timeline_task.is_some()
            || self.hover_pending_task.is_some()
            || self.hover_task_timer.is_some();
        self.hovered_timeline_task = None;
        self.hover_pending_task = None;
        self.hover_task_timer = None;
        had_any
    }

    /// Lightweight re-trigger on mouse move over a task bar after scrolling dismissed
    /// the hover card: starts a fresh 150ms timer only when no card is visible or pending.
    pub(crate) fn retrigger_hover_card_on_bar_move(
        &mut self,
        task_id: TaskId,
        position: gpui::Point<gpui::Pixels>,
        cx: &mut Context<'_, Self>,
    ) {
        if self.hovered_timeline_task.is_some()
            || self.hover_pending_task.is_some()
            || self.should_hide_hover_card()
            || !self.is_task_rendered_on_timeline(task_id)
        {
            return;
        }
        self.bar_hovered_task = Some(task_id);
        self.hover_anchor = position;
        self.hover_pending_task = Some(task_id);
        self.hover_task_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.hover_pending_task == Some(task_id) {
                    this.hover_pending_task = None;
                    if this.bar_hovered_task == Some(task_id)
                        && this.is_task_rendered_on_timeline(task_id)
                    {
                        this.hovered_timeline_task = Some(task_id);
                        cx.notify();
                    }
                }
            });
        }));
    }

    /// Returns `true` when `task_id` is currently eligible to be rendered as a
    /// timeline bar (passes active filters and is not an unmounted historical or
    /// sticky-collapsed row).
    pub(crate) fn is_task_rendered_on_timeline(&self, task_id: TaskId) -> bool {
        let visible = self.visible_tasks_cached_or_computed();
        let Some(task) = visible.into_iter().find(|task| task.id == task_id) else {
            return false;
        };
        if self.filters_active() {
            return true;
        }
        if self.history_mode_active.get() {
            return self.retained_history_tasks.contains(&task_id);
        }
        let today = CivilDate::today();
        task.lifecycle_tier(&self.project_releases, today)
            != flux_core::TaskLifecycleTier::Historical
            || self.retained_history_tasks.contains(&task_id)
    }

    pub(crate) fn set_hovered_timeline_task(
        &mut self,
        task_id: TaskId,
        hovered: bool,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if hovered {
            if !self.is_task_rendered_on_timeline(task_id) {
                return;
            }
            let bar_changed = self.bar_hovered_task != Some(task_id);
            self.bar_hovered_task = Some(task_id);
            self.hover_anchor = window.mouse_position();
            if self.hovered_timeline_task == Some(task_id) {
                // Cancel any pending exit hysteresis timer when re-entering the same row.
                self.hover_task_timer = None;
                return;
            }
            // Cross-row switch while HUD is already visible: 0ms instant response.
            if self.hovered_timeline_task.is_some() {
                self.hover_pending_task = None;
                self.hover_task_timer = None;
                self.hovered_timeline_task = Some(task_id);
                cx.notify();
                return;
            }
            if self.hover_pending_task == Some(task_id) {
                return;
            }
            // Cold start delay: 160ms.
            self.hover_pending_task = Some(task_id);
            self.hover_task_timer = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(160))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if this.hover_pending_task == Some(task_id) {
                        this.hover_pending_task = None;
                        if this.bar_hovered_task == Some(task_id)
                            && this.is_task_rendered_on_timeline(task_id)
                        {
                            this.hovered_timeline_task = Some(task_id);
                            cx.notify();
                        }
                    }
                });
            }));
            if bar_changed {
                cx.notify();
            }
        } else {
            let mut changed = false;
            if self.bar_hovered_task == Some(task_id) {
                self.bar_hovered_task = None;
                changed = true;
            }
            if self.hover_pending_task == Some(task_id) {
                self.hover_pending_task = None;
                self.hover_task_timer = None;
            }
            if self.hovered_timeline_task == Some(task_id)
                && self
                    .hovered_expected_stage
                    .is_none_or(|(expected_task, _)| expected_task != task_id)
            {
                // Exit hysteresis: 70ms grace window prevents flicker when scrubbing across rows.
                self.hover_task_timer = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(70))
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        if this.bar_hovered_task.is_none()
                            && this.hovered_timeline_task == Some(task_id)
                            && this
                                .hovered_expected_stage
                                .is_none_or(|(expected_task, _)| expected_task != task_id)
                        {
                            this.hovered_timeline_task = None;
                            cx.notify();
                        }
                    });
                }));
            }
            if changed {
                cx.notify();
            }
        }
    }

    /// Positions the timeline viewport at the adaptive default left date.
    #[allow(clippy::cast_precision_loss)]
    pub(crate) fn scroll_timeline_to_default(&self) {
        let today = CivilDate::today();
        let earliest_start = self
            .tasks
            .iter()
            .filter(|task| !task.is_in_backlog())
            .filter_map(flux_core::Task::start_date)
            .min();
        let default_left = compute_default_left_date(today, earliest_start);
        let (timeline_start, _) = self.compute_timeline_window();
        let offset_days = timeline_start.days_between(default_left).max(0);
        let scroll_x = (offset_days as f32) * self.day_width();
        self.set_timeline_horizontal_scroll(scroll_x);
        let needs_deferred_reapply =
            scroll_x > 0.0 && f32::from(self.timeline_h_scroll.max_offset().x) <= 0.0;
        self.pending_default_scroll.set(needs_deferred_reapply);
    }

    pub(crate) fn start_timeline_pan(&mut self, start_x: f32, cx: &mut Context<'_, Self>) {
        self.dismiss_hover_card_on_scroll();
        let current_scroll = (-f32::from(self.timeline_h_scroll.offset().x)).max(0.0);
        self.set_panning_timeline(Some((start_x, current_scroll)));
        cx.notify();
    }

    pub(crate) fn start_timeline_scrollbar_drag(
        &mut self,
        start_x: f32,
        cx: &mut Context<'_, Self>,
    ) {
        self.dismiss_hover_card_on_scroll();
        let current_scroll = (-f32::from(self.timeline_h_scroll.offset().x)).max(0.0);
        self.set_dragging_timeline_scrollbar(Some((start_x, current_scroll)));
        cx.notify();
    }

    pub(crate) fn jump_timeline_to_today(&mut self, cx: &mut Context<'_, Self>) {
        self.clear_timeline_hover();
        self.retained_history_tasks.clear();
        self.retained_history_revision = self.retained_history_revision.wrapping_add(1);
        self.cached_history_view_range = None;
        self.history_partition_cache.borrow_mut().take();
        self.history_fade_in.clear();
        self.history_fade_task = None;
        self.history_prune_task = None;
        self.history_anchor_row.set(None);
        self.history_mode_active.set(false);
        if self.timeline_release_menu().is_some() {
            self.active_overlay = None;
        }
        if self.timeline_release_editor.is_some() {
            self.close_timeline_release_editor(cx);
        }
        self.scroll_timeline_to_default();
        self.task_v_scroll.set_offset(point(px(0.0), px(0.0)));
        let scroll_x = f32::from(self.timeline_h_scroll.offset().x);
        self.last_history_scroll_x.set(scroll_x);
        cx.notify();
    }

    pub(super) fn set_timeline_horizontal_scroll(&self, next_scroll: f32) {
        self.timeline_h_scroll
            .set_offset(point(px(-next_scroll), px(0.0)));
    }

    pub(crate) fn apply_timeline_horizontal_scroll(
        &mut self,
        next_scroll: f32,
        cx: &mut Context<'_, Self>,
    ) {
        let today = CivilDate::today();
        let (_, total_days) = self.compute_timeline_window_at(today);
        let day_width = self.day_width().max(1.0);
        let viewport_w = f32::from(self.timeline_h_scroll.bounds().size.width).max(day_width);
        #[allow(clippy::cast_precision_loss)]
        let max_h = (total_days.max(1) as f32 * day_width - viewport_w).max(0.0);
        let clamped_x = -next_scroll.clamp(0.0, max_h);
        self.timeline_h_scroll
            .set_offset(point(px(clamped_x), px(0.0)));
        if (self.last_history_scroll_x.get() - clamped_x).abs() > 0.5 {
            self.dismiss_hover_card_on_scroll();
            self.last_history_scroll_x.set(clamped_x);
            if self.timeline_release_menu().is_some() {
                self.active_overlay = None;
            }
            if self.timeline_release_editor.is_some() {
                self.close_timeline_release_editor(cx);
            }
            self.on_timeline_viewport_moved(clamped_x, cx);
        }
    }

    fn active_dragged_task_id(&self) -> Option<TaskId> {
        self.bar_drag()
            .map(|drag| drag.task_id)
            .or_else(|| self.stage_drag().map(|drag| drag.task_id))
            .or_else(|| self.expected_marker_drag().map(|drag| drag.task_id))
    }

    pub(super) fn timeline_viewport_date_range(
        &self,
        today: CivilDate,
        scroll_left: f32,
    ) -> (CivilDate, CivilDate) {
        let (timeline_start, _) = self.compute_timeline_window_at(today);
        let day_width = self.day_width();
        let viewport_w = f32::from(self.timeline_h_scroll.bounds().size.width).max(day_width);
        #[allow(clippy::cast_possible_truncation)]
        let view_start_offset = ((-scroll_left).max(0.0) / day_width).floor() as i64;
        #[allow(clippy::cast_possible_truncation)]
        let view_span_days = (viewport_w / day_width).ceil().max(1.0) as i64;
        let view_start = timeline_start.add_days(view_start_offset);
        let view_end = view_start.add_days(view_span_days);
        (view_start, view_end)
    }

    fn visible_tasks_cached_or_computed(&self) -> Vec<&flux_core::Task> {
        if let Some(cache) = self.derived_gantt_cache.as_ref()
            && cache.tasks_version == self.tasks_version
            && cache.filter_version == self.filter_version
        {
            return cache
                .visible_task_indices
                .iter()
                .filter_map(|&idx| self.tasks.get(idx))
                .collect();
        }
        self.visible_tasks()
    }

    fn apply_scroll_anchor_after_partition(
        &self,
        anchor_before: Option<(TaskId, f32)>,
        force_reset_top: bool,
        today: CivilDate,
        view_start: CivilDate,
        view_end: CivilDate,
        dragged_task_id: Option<TaskId>,
    ) {
        if force_reset_top {
            self.task_v_scroll.set_offset(point(px(0.0), px(0.0)));
            return;
        }
        let visible_tasks = self.visible_tasks_cached_or_computed();
        let after_raw =
            crate::gantt::build_visual_blocks_for_workspace(&visible_tasks, &self.task_groups);
        let after_partition = crate::gantt::partition_blocks_for_workspace(
            after_raw,
            &self.project_releases,
            today,
            view_start,
            view_end,
            &self.retained_history_tasks,
            dragged_task_id,
        );
        let cur_y = -f32::from(self.task_v_scroll.offset().y);
        let new_content_h =
            crate::gantt::blocks_total_height_for_workspace(&after_partition.blocks);
        if cur_y >= new_content_h && cur_y > 0.5 {
            self.task_v_scroll.set_offset(point(px(0.0), px(0.0)));
            return;
        }
        let Some((anchor_id, y_before)) = anchor_before else {
            return;
        };
        if let Some(y_after) = crate::gantt::find_task_y_offset(&after_partition.blocks, anchor_id)
        {
            let delta = y_after - y_before;
            if delta.abs() > 0.5 {
                let max_y = f32::from(self.task_v_scroll.max_offset().y).max(0.0);
                let next_y = (cur_y + delta).clamp(0.0, max_y);
                self.task_v_scroll.set_offset(point(px(0.0), px(-next_y)));
            }
        } else if cur_y > 0.5 {
            // The anchored task left the viewport (crossed into another period):
            // snap to top so the current month's history fills the top of the screen.
            self.task_v_scroll.set_offset(point(px(0.0), px(0.0)));
        }
    }

    fn ensure_history_fade_ticker(&mut self, cx: &mut Context<'_, Self>) {
        if self.history_fade_task.is_some() || self.history_fade_in.is_empty() {
            return;
        }
        self.history_fade_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(16))
                    .await;
                let keep_going = this
                    .update(cx, |this, cx| {
                        let cutoff = std::time::Instant::now();
                        this.history_fade_in.retain(|_, started| {
                            cutoff.saturating_duration_since(*started)
                                < std::time::Duration::from_millis(120)
                        });
                        cx.notify();
                        if this.history_fade_in.is_empty() {
                            this.history_fade_task = None;
                            false
                        } else {
                            true
                        }
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        }));
    }

    /// Handles horizontal scrolling in the left task table so the sticky header
    /// and custom horizontal scrollbar stay in sync.
    pub(crate) fn on_task_table_scroll(&mut self, cx: &mut Context<'_, Self>) {
        let total_w = self.total_table_columns_width();
        let pane_w = self.table_pane_width.min(total_w);
        let max_h = (total_w - pane_w).max(0.0);
        let cur_h = self.table_h_scroll.offset();
        let clamped_x = f32::from(cur_h.x).clamp(-max_h, 0.0);
        if (f32::from(cur_h.x) - clamped_x).abs() > 0.5 || f32::from(cur_h.y).abs() > 0.5 {
            self.table_h_scroll
                .set_offset(point(px(clamped_x), px(0.0)));
        }
        let prev_x = self.last_table_h_scroll_x.get();
        if (clamped_x - prev_x).abs() > 0.5 {
            self.last_table_h_scroll_x.set(clamped_x);
            cx.notify();
        }
    }

    /// Handles horizontal scrolling in the timeline pane so the sticky header
    /// and custom horizontal scrollbar stay in sync, closing transient release
    /// menus and driving viewport history hysteresis + 200ms scroll-anchored prune.
    pub(crate) fn on_timeline_scroll(&mut self, cx: &mut Context<'_, Self>) {
        let max_h = f32::from(self.timeline_h_scroll.max_offset().x).max(0.0);
        let offset = self.timeline_h_scroll.offset();
        let clamped_x = f32::from(offset.x).clamp(-max_h, 0.0);
        let corrected =
            (f32::from(offset.x) - clamped_x).abs() > 0.5 || f32::from(offset.y).abs() > 0.5;
        if corrected {
            self.timeline_h_scroll
                .set_offset(point(px(clamped_x), px(0.0)));
        }
        let delta_x = (self.last_history_scroll_x.get() - clamped_x).abs();
        if delta_x > 0.5 {
            self.dismiss_hover_card_on_scroll();
            self.last_history_scroll_x.set(clamped_x);
            if self.timeline_release_menu().is_some() {
                self.active_overlay = None;
            }
            if self.timeline_release_editor.is_some() {
                self.close_timeline_release_editor(cx);
            }
            self.on_timeline_viewport_moved(clamped_x, cx);
            cx.notify();
        } else if delta_x > 0.1 || corrected {
            cx.notify();
        }
    }

    pub(super) fn on_timeline_viewport_moved(
        &mut self,
        scroll_left: f32,
        cx: &mut Context<'_, Self>,
    ) {
        let today = CivilDate::today();
        let (raw_view_start, view_end) = self.timeline_viewport_date_range(today, scroll_left);
        if let Some((_, zoom_start)) = self.history_zoom_lock
            && raw_view_start < zoom_start
        {
            // User actively scrolled left into history: release the zoom lock.
            self.history_zoom_lock = None;
        }
        let view_start = self
            .history_zoom_lock
            .map_or(raw_view_start, |(floor, _)| raw_view_start.max(floor));
        // Day-boundary caching: skip all historical filtering/sorting when scrolling within the same day window.
        if self.cached_history_view_range == Some((view_start, view_end)) {
            return;
        }
        self.dismiss_hover_card_on_scroll();
        self.cached_history_view_range = Some((view_start, view_end));

        let dragged_task_id = self.active_dragged_task_id();
        let anchor_before = self.history_anchor_row.get();
        let prev_collapsed = self.history_mode_active.get();

        let (in_buffer_ids, evict_keep_ids, next_collapsed) = {
            let visible_tasks = self.visible_tasks_cached_or_computed();
            let raw_blocks =
                crate::gantt::build_visual_blocks_for_workspace(&visible_tasks, &self.task_groups);
            let partition = crate::gantt::partition_blocks_for_workspace(
                raw_blocks,
                &self.project_releases,
                today,
                view_start,
                view_end,
                &self.retained_history_tasks,
                dragged_task_id,
            );
            (
                partition.in_buffer_history_ids,
                partition.evict_keep_history_ids,
                partition.collapse_active_to_sticky_bar,
            )
        };
        let prev_len = self.retained_history_tasks.len();
        self.retained_history_tasks
            .retain(|id| evict_keep_ids.contains(id));
        let evicted_any = self.retained_history_tasks.len() != prev_len;
        if evicted_any {
            self.history_fade_in
                .retain(|id, _| self.retained_history_tasks.contains(id));
        }

        let now = std::time::Instant::now();
        let mut entered_any = false;
        for id in in_buffer_ids {
            if self.retained_history_tasks.insert(id) {
                self.history_fade_in.insert(id, now);
                entered_any = true;
            }
        }
        let collapse_changed = prev_collapsed != next_collapsed;
        if entered_any || evicted_any {
            self.retained_history_revision = self.retained_history_revision.wrapping_add(1);
        }
        if entered_any || evicted_any || collapse_changed {
            self.apply_scroll_anchor_after_partition(
                anchor_before,
                collapse_changed,
                today,
                view_start,
                view_end,
                dragged_task_id,
            );
            if entered_any {
                self.ensure_history_fade_ticker(cx);
            }
        }
        self.history_prune_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(150))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.prune_offscreen_history_tasks(cx);
            });
        }));
    }

    fn prune_offscreen_history_tasks(&mut self, cx: &mut Context<'_, Self>) {
        if self.retained_history_tasks.is_empty() {
            return;
        }
        let anchor_before = self.history_anchor_row.get();
        let today = CivilDate::today();
        let scroll_left = f32::from(self.timeline_h_scroll.offset().x);
        let (view_start, view_end) = self.timeline_viewport_date_range(today, scroll_left);
        let dragged_task_id = self.active_dragged_task_id();

        let next_retained = {
            let visible_tasks = self.visible_tasks_cached_or_computed();
            let raw_blocks =
                crate::gantt::build_visual_blocks_for_workspace(&visible_tasks, &self.task_groups);
            let current = crate::gantt::partition_blocks_for_workspace(
                raw_blocks,
                &self.project_releases,
                today,
                view_start,
                view_end,
                &self.retained_history_tasks,
                dragged_task_id,
            );
            current.in_buffer_history_ids
        };
        if self.retained_history_tasks == next_retained {
            return;
        }
        let hovered_pruned = [
            self.hovered_timeline_task,
            self.hover_pending_task,
            self.bar_hovered_task,
        ]
        .into_iter()
        .flatten()
        .any(|id| self.retained_history_tasks.contains(&id) && !next_retained.contains(&id));
        if hovered_pruned {
            self.clear_timeline_hover();
        }
        self.retained_history_tasks = next_retained;
        self.retained_history_revision = self.retained_history_revision.wrapping_add(1);
        self.history_fade_in
            .retain(|id, _| self.retained_history_tasks.contains(id));

        // Scroll Anchoring (or reset to top if anchored row left viewport).
        self.apply_scroll_anchor_after_partition(
            anchor_before,
            false,
            today,
            view_start,
            view_end,
            dragged_task_id,
        );
        cx.notify();
    }

    /// Starts dragging a task bar (move body, or resize from an edge handle).
    pub(crate) fn start_bar_drag(
        &mut self,
        task_id: TaskId,
        mode: BarDragMode,
        start_x: f32,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.flush_inspector_drafts(cx) {
            return;
        }
        let Some(task) = self.tasks.iter().find(|task| task.id == task_id) else {
            return;
        };
        if task.status == TaskStatus::Done {
            return;
        }
        let Some((original_start, original_end)) = task.scheduled_dates() else {
            return;
        };
        let original_end = original_end.max(original_start);
        let original_workdays = self.calendar.workdays_inclusive(
            original_start,
            original_end,
            Self::scope_for_task(task),
        );
        let original_calendar_days = original_start.days_between(original_end) + 1;
        self.clear_all_popovers();
        self.selected_group_id = None;
        self.selected_task_id = Some(task_id);
        self.selected_task_ids = vec![task_id];
        self.sync_inspector_inputs(cx);
        self.set_bar_drag(Some(BarDragState {
            task_id,
            mode,
            start_x,
            original_start,
            original_end,
            original_workdays,
            original_calendar_days,
            current_start: original_start,
            current_end: original_end,
            last_delta_days: 0,
        }));
        cx.notify();
    }

    /// Starts dragging an in-progress pipeline stage block to adjust its start date.
    pub(crate) fn start_stage_drag(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        start_x: f32,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(task) = self.tasks.iter().find(|task| task.id == task_id) else {
            return;
        };
        let Some(stage_idx) = task.stages.iter().position(|stage| stage.id == stage_id) else {
            return;
        };
        let stage = &task.stages[stage_idx];
        if stage.state() != StageState::InProgress {
            return;
        }
        let Some(original_start) = stage.started_date() else {
            return;
        };
        let prev_completed = task.stages[..stage_idx]
            .iter()
            .rev()
            .find_map(|prev| (!prev.skipped).then(|| prev.completed_date()).flatten());
        let min_start = stage.ready_date().or(prev_completed);
        let max_start = match min_start {
            Some(min_s) => CivilDate::today().max(original_start).max(min_s),
            None => CivilDate::today().max(original_start),
        };
        if !self.flush_inspector_drafts(cx) {
            return;
        }

        self.clear_all_popovers();
        self.selected_group_id = None;
        self.selected_task_id = Some(task_id);
        self.selected_task_ids = vec![task_id];
        self.sync_inspector_inputs(cx);
        self.set_stage_drag(Some(StageDragState {
            task_id,
            stage_id,
            start_x,
            original_start,
            current_start: original_start,
            min_start,
            max_start,
        }));
        cx.notify();
    }

    #[allow(clippy::cast_possible_truncation)]
    #[allow(clippy::too_many_lines)]
    pub(super) fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.hover_pending_task.is_some() {
            self.hover_anchor = event.position;
        }
        // Release any active pointer drag if the mouse button was released outside
        // the window (e.g. Cmd+Tab or moving off-screen).
        if self.active_drag.is_some() && !event.dragging() {
            if let Some(drag) = self.active_drag.take() {
                match drag {
                    super::ActiveDrag::SidebarResize { .. }
                    | super::ActiveDrag::SplitResize { .. }
                    | super::ActiveDrag::InspectorResize { .. }
                    | super::ActiveDrag::InspectorDescHeightResize { .. }
                    | super::ActiveDrag::ColumnResize(_) => {
                        self.persist_ui_state(cx);
                    }
                    super::ActiveDrag::TransparencySlider => {
                        self.persist_config(cx);
                    }
                    _ => {}
                }
            }
            cx.notify();
            return;
        }
        let current_x: f32 = event.position.x.into();
        if self.dragging_transparency_slider() {
            self.update_transparency_from_x(current_x, window, cx);
            return;
        }
        let viewport_width = f32::from(window.viewport_size().width);
        let safe_day_width = self.day_width().max(1.0);
        if let Some(mut drag) = self.stage_drag() {
            let delta_days = ((current_x - drag.start_x) / safe_day_width).round() as i64;
            let mut next = drag.original_start.add_days(delta_days).min(drag.max_start);
            if let Some(min_start) = drag.min_start {
                next = next.max(min_start);
            }
            if next != drag.current_start {
                drag.current_start = next;
                self.set_stage_drag(Some(drag));
                cx.notify();
            }
            return;
        }
        if let Some(mut drag) = self.bar_drag() {
            let day_width = safe_day_width;
            let delta_days = ((current_x - drag.start_x) / day_width).round() as i64;
            if delta_days == drag.last_delta_days {
                return;
            }
            drag.last_delta_days = delta_days;
            let calendar = Arc::clone(&self.calendar);
            let scope = self.scope_for_task_id(drag.task_id);
            let (start, end) = match drag.mode {
                BarDragMode::Move => {
                    if delta_days == 0 {
                        (drag.original_start, drag.original_end)
                    } else {
                        let raw_start = drag.original_start.add_days(delta_days);
                        let snapped_start =
                            calendar.snap_near_reference(raw_start, drag.original_start, scope);
                        let snapped_end = if drag.original_workdays <= 0 {
                            snapped_start.add_days((drag.original_calendar_days - 1).max(0))
                        } else {
                            calendar.shift_workdays(
                                snapped_start,
                                drag.original_workdays - 1,
                                scope,
                            )
                        };
                        (snapped_start, snapped_end.max(snapped_start))
                    }
                }
                BarDragMode::ResizeStart => {
                    if delta_days == 0 {
                        (drag.original_start, drag.original_end)
                    } else {
                        let raw = drag
                            .original_start
                            .add_days(delta_days)
                            .min(drag.original_end);
                        let mut snapped =
                            calendar.snap_near_reference(raw, drag.original_start, scope);
                        if snapped > drag.original_end {
                            snapped = drag.original_end;
                        }
                        (snapped, drag.original_end)
                    }
                }
                BarDragMode::ResizeEnd => {
                    if delta_days == 0 {
                        (drag.original_start, drag.original_end)
                    } else {
                        let raw = drag
                            .original_end
                            .add_days(delta_days)
                            .max(drag.original_start);
                        let mut snapped =
                            calendar.snap_near_reference(raw, drag.original_end, scope);
                        if snapped < drag.original_start {
                            snapped = drag.original_start;
                        }
                        (drag.original_start, snapped)
                    }
                }
            };
            if start != drag.current_start || end != drag.current_end {
                drag.current_start = start;
                drag.current_end = end;
                cx.notify();
            }
            self.set_bar_drag(Some(drag));
            return;
        }
        if let Some(mut drag) = self.expected_marker_drag() {
            let delta_days =
                ((current_x - drag.start_x) / self.day_width().max(1.0)).round() as i64;
            let timeline_start = drag.timeline_start;
            let max_date = drag.max_date;
            let raw_date = drag
                .original_date
                .add_days(delta_days)
                .clamp(timeline_start, max_date);
            let scope = self.scope_for_task_id(drag.task_id);
            let mut next_date = if raw_date == drag.original_date {
                drag.original_date
            } else {
                self.calendar
                    .snap_near_reference(raw_date, drag.original_date, scope)
            };
            if next_date > max_date {
                next_date = self
                    .calendar
                    .prev_workday_on_or_before(max_date, scope)
                    .max(timeline_start);
            } else if next_date < timeline_start {
                next_date = self
                    .calendar
                    .next_workday_on_or_after(timeline_start, scope)
                    .min(max_date);
            }
            if next_date != drag.current_date {
                drag.current_date = next_date;
                self.set_expected_marker_drag(Some(drag));
                cx.notify();
            }
            return;
        }
        if let Some((start_x, start_width)) = self.resizing_inspector() {
            let sidebar_reserved = if self.sidebar_visible {
                self.sidebar_width
            } else {
                0.0
            };
            let target = start_width + (start_x - current_x);
            self.inspector_width = clamp_inspector_width(target, viewport_width, sidebar_reserved);
            cx.notify();
            return;
        }
        if let Some((start_y, start_height)) = self.resizing_inspector_desc_height() {
            let current_y: f32 = event.position.y.into();
            let (min_h, max_h) = self.inspector_notes_bounds;
            self.inspector_desc_height = (start_height + (current_y - start_y)).clamp(min_h, max_h);
            self.inspector_desc_resized = true;
            cx.notify();
            return;
        }
        if let Some((start_x, start_width)) = self.resizing_sidebar() {
            let available_max = (viewport_width - MIN_TABLE_PANE_WIDTH - 240.0)
                .clamp(MIN_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH);
            self.sidebar_width =
                (start_width + (current_x - start_x)).clamp(MIN_SIDEBAR_WIDTH, available_max);
            cx.notify();
            return;
        }
        if let Some((start_x, start_width)) = self.resizing_split() {
            let sidebar_reserved = if self.sidebar_visible {
                self.sidebar_width
            } else {
                0.0
            };
            let max_w = max_split_pane_width(
                self.total_table_columns_width(),
                sidebar_reserved,
                viewport_width,
            );
            self.table_pane_width =
                (start_width + (current_x - start_x)).clamp(MIN_TABLE_PANE_WIDTH, max_w);
            let max_scroll = (self.total_table_columns_width() - self.table_pane_width).max(0.0);
            let cur_scroll = (-f32::from(self.table_h_scroll.offset().x)).clamp(0.0, max_scroll);
            self.table_h_scroll
                .set_offset(point(px(-cur_scroll), px(0.0)));
            cx.notify();
            return;
        }
        if let Some((start_x, start_scroll)) = self.dragging_table_scrollbar() {
            let total_w = self.total_table_columns_width();
            let pane_w = self.table_pane_width.min(total_w);
            let max_scroll = (total_w - pane_w).max(0.0);
            if max_scroll > 0.0 {
                let track_w = (pane_w - 8.0).max(40.0);
                let thumb_w = ((pane_w / total_w) * track_w).clamp(32.0, track_w);
                let movable = (track_w - thumb_w).max(1.0);
                let delta_scroll = ((current_x - start_x) / movable) * max_scroll;
                let next_scroll = (start_scroll + delta_scroll).clamp(0.0, max_scroll);
                self.table_h_scroll
                    .set_offset(point(px(-next_scroll), px(0.0)));
                cx.notify();
            }
            return;
        }
        if let Some((start_x, start_scroll)) = self.panning_timeline() {
            let max_scroll = f32::from(self.timeline_h_scroll.max_offset().x).max(0.0);
            let next_scroll = (start_scroll - (current_x - start_x)).clamp(0.0, max_scroll);
            self.apply_timeline_horizontal_scroll(next_scroll, cx);
            cx.notify();
            return;
        }
        if let Some((start_x, start_scroll)) = self.dragging_timeline_scrollbar() {
            let max_scroll = f32::from(self.timeline_h_scroll.max_offset().x).max(0.0);
            if max_scroll > 0.0 {
                let (_, total_days) = self.compute_timeline_window();
                #[allow(clippy::cast_precision_loss)]
                let total_w = (total_days as f32) * self.day_width();
                let viewport_w = (total_w - max_scroll).max(120.0);
                let track_w = (viewport_w - 64.0).max(80.0);
                let thumb_w = ((viewport_w / total_w) * track_w).clamp(36.0, track_w);
                let movable = (track_w - thumb_w).max(1.0);
                let delta_scroll = ((current_x - start_x) / movable) * max_scroll;
                let next_scroll = (start_scroll + delta_scroll).clamp(0.0, max_scroll);
                self.apply_timeline_horizontal_scroll(next_scroll, cx);
                cx.notify();
            }
            return;
        }
        if let Some(resize) = self.resizing_col() {
            let delta = current_x - resize.start_x;
            let min_w = MIN_COL_WIDTHS[resize.col_index];
            let old_total = self.total_table_columns_width();
            let prev_width = self.col_widths[resize.col_index];
            let sidebar_reserved = if self.sidebar_visible {
                self.sidebar_width
            } else {
                0.0
            };
            let available_max = (viewport_width
                - sidebar_reserved
                - self.inspector_rail_width()
                - MIN_TIMELINE_WIDTH)
                .clamp(MIN_TABLE_PANE_WIDTH, MAX_TABLE_PANE_WIDTH);
            let max_w = self.max_col_width(resize.col_index);
            let new_width = (resize.start_width + delta).clamp(min_w, max_w);
            let frame_delta = new_width - prev_width;
            self.col_widths[resize.col_index] = new_width;
            if self.last_visible_column() == Some(resize.col_index)
                && self.table_pane_width >= old_total - 0.5
            {
                self.table_pane_width = (self.table_pane_width + frame_delta)
                    .clamp(MIN_TABLE_PANE_WIDTH, available_max);
            }
            let new_total = self.total_table_columns_width();
            let max_h = (new_total - self.table_pane_width).max(0.0);
            let cur_x = f32::from(self.table_h_scroll.offset().x);
            let clamped_x = cur_x.clamp(-max_h, 0.0);
            if (clamped_x - cur_x).abs() > f32::EPSILON {
                self.table_h_scroll
                    .set_offset(point(px(clamped_x), px(0.0)));
            }
            cx.notify();
        }
    }

    pub(super) fn on_mouse_up(
        &mut self,
        _event: &MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let mut changed = false;
        let mut layout_changed = false;
        if let Some(drag) = self.take_stage_drag() {
            if drag.current_start != drag.original_start
                && let Some(stage) = self
                    .tasks
                    .iter()
                    .find(|task| task.id == drag.task_id)
                    .and_then(|task| task.stages.iter().find(|s| s.id == drag.stage_id))
                    .cloned()
            {
                let payload = UpdateStage {
                    started_at: Some(noon_timestamp(drag.current_start)),
                    completed_at: None,
                    note: stage.note,
                    assignees: stage.assignees,
                };
                self.update_stage_async(drag.task_id, drag.stage_id, payload, None, cx);
            }
            changed = true;
        }
        if let Some(drag) = self.take_bar_drag() {
            if (drag.current_start != drag.original_start || drag.current_end != drag.original_end)
                && self.tasks.iter().any(|task| task.id == drag.task_id)
            {
                self.queue_task_patch(
                    drag.task_id,
                    TaskPatch {
                        start_date: Some(drag.current_start),
                        end_date: Some(drag.current_end),
                        ..TaskPatch::default()
                    },
                    "拖拽排期",
                    cx,
                );
            }
            changed = true;
        }
        if let Some(drag) = self.take_expected_marker_drag() {
            if drag.current_date != drag.original_date {
                let mut proceed = true;
                if !self.selected_task_ids.contains(&drag.task_id) {
                    if self.flush_inspector_drafts(cx) {
                        self.set_single_selected_task(Some(drag.task_id));
                        self.sync_inspector_inputs(cx);
                    } else {
                        proceed = false;
                    }
                }
                if proceed {
                    self.update_stage_plan_async(
                        drag.task_id,
                        drag.stage_id,
                        Some(drag.current_date),
                        cx,
                    );
                }
            }
            changed = true;
        }
        if self.dragging_transparency_slider() {
            self.set_dragging_transparency_slider(false);
            self.persist_config(cx);
            changed = true;
        }
        if self.take_resizing_sidebar().is_some() {
            changed = true;
            layout_changed = true;
        }
        if self.take_resizing_split().is_some() {
            changed = true;
            layout_changed = true;
        }
        if self.take_resizing_inspector().is_some() {
            changed = true;
            layout_changed = true;
        }
        if self.take_resizing_inspector_desc_height().is_some() {
            changed = true;
            layout_changed = true;
        }
        if self.take_dragging_table_scrollbar().is_some() {
            changed = true;
        }
        if self.take_panning_timeline().is_some() {
            changed = true;
        }
        if self.take_dragging_timeline_scrollbar().is_some() {
            changed = true;
        }
        if self.take_resizing_col().is_some() {
            changed = true;
            layout_changed = true;
        }
        if layout_changed {
            self.persist_ui_state(cx);
        }
        if changed {
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::max_split_pane_width;

    #[test]
    fn split_resize_caps_at_total_columns_width() {
        // Pane cannot grow past the summed column widths.
        assert_eq!(max_split_pane_width(804.0, 256.0, 1600.0), 804.0);
        // Narrower window still caps at the window-derived maximum.
        assert_eq!(max_split_pane_width(804.0, 256.0, 1200.0), 704.0);
    }
}
