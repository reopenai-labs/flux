use crate::Theme;
use crate::workspace::{DraggedGroup, DraggedTask, WorkspaceView};
use flux_core::{
    CivilDate, DayKind, ExpectedDeliveryStatus, Project, ProjectId, StageKey, StageState, Task,
    TaskId, TaskStatus, WorkCalendar, WorkScope, format_assignees, upcoming_release,
};
use gpui::{
    BoxShadow, Context, Div, FontWeight, Hsla, MouseButton, SharedString, Stateful, Window,
    WindowControlArea, canvas, div, img, point, prelude::*, px, rgb, svg,
};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

mod date_picker;
mod dialogs;
mod hover_card;
pub(crate) use hover_card::HoverCardView;
pub(crate) mod layout;
mod menus;
mod pipeline;
mod release_menu;
mod stage_popover;
mod table;
mod timeline;
pub(crate) use dialogs::render_confirm_dialog;
use dialogs::{render_duplicate_task_dialog, render_stage_editor, render_stage_wait_editor};
use layout::{
    CALENDAR_TRACK_HEIGHT, GanttBodyProps, H_SCROLLBAR_HEIGHT, HISTORY_ANCHOR_BAR_HEIGHT,
    HISTORY_RELEASE_HEADER_HEIGHT, PartitionCacheKey, ProjectReleaseMilestone, ROW_HEIGHT,
    TimelineRenderCtx, VisualBlock, blocks_total_height, build_block_prefix_heights,
    build_project_release_summary, build_visual_blocks, compute_visible_block_range_indexed,
    compute_visible_day_range, compute_visible_group_rows, f32_from_usize, find_top_anchor_task,
    header_height_with_track, partition_viewport_blocks,
};
pub(crate) use layout::{
    CachedViewportPartition, INSPECTOR_DRAWER_WIDTH, INSPECTOR_RAIL_WIDTH,
    INSPECTOR_RAIL_WIDTH_LABELED, MIN_TIMELINE_WIDTH, clamp_inspector_width,
    compute_effective_pane_width,
};
pub(crate) use layout::{
    blocks_total_height_for_workspace, build_visual_blocks as build_visual_blocks_for_workspace,
    find_task_y_offset, partition_viewport_blocks as partition_blocks_for_workspace,
};
use menus::{
    render_date_cell_menu, render_filter_popover, render_group_context_menu,
    render_header_context_menu, render_task_context_menu,
};
use table::{
    TableRowLookup, render_backlog_quick_add_row, render_blank_table_row, render_table_group_box,
    render_table_header_row, render_table_horizontal_scrollbar, render_task_table_row,
};
use timeline::{
    render_calendar_track, render_empty_timeline_row, render_timeline_group_box,
    render_timeline_header, render_timeline_horizontal_scrollbar, render_timeline_row,
};

/// Renders the right-hand Excel-like spreadsheet and Gantt chart workspace.
#[allow(clippy::too_many_lines)]
pub(crate) fn render_gantt(
    view: &mut WorkspaceView,
    window: &mut Window,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let theme = *cx.global::<Theme>();

    let Some(project) = view.selected_project().cloned() else {
        return div()
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .bg(theme.background)
            .child(img("app-icon.png").size(px(48.0)).rounded_xl())
            .child(
                div()
                    .text_size(theme.font_px(15.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text_primary)
                    .child("还没有项目"),
            )
            .child(
                div()
                    .text_size(theme.font_px(13.0))
                    .text_color(theme.text_muted)
                    .child("创建一个项目，开始使用甘特图规划任务排期"),
            )
            .child(
                div()
                    .id("empty-create-project-btn")
                    .mt_1()
                    .h(px(32.0))
                    .px_4()
                    .flex()
                    .items_center()
                    .rounded(px(8.0))
                    .bg(theme.accent_fill)
                    .text_size(theme.font_px(13.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.on_accent)
                    .cursor_pointer()
                    .hover(move |s| s.bg(theme.accent_fill_hover))
                    .active(move |s| s.bg(theme.accent_fill_active))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _event, window, cx| {
                            cx.stop_propagation();
                            this.open_create_project_form(window, cx);
                        }),
                    )
                    .child("+ 创建第一个项目"),
            );
    };

    let project_id = project.id;
    let project_scope = WorkScope::project(project_id);
    let today = CivilDate::today();
    view.ensure_gantt_cache(today);
    let (timeline_start, total_days) = match view.derived_gantt_cache.as_ref() {
        Some(cache) => (cache.timeline_start, cache.total_days),
        None => return div(),
    };
    let day_width = view.day_width();
    let cache_matches = view.calendar_render_cache.as_ref().is_some_and(|cache| {
        Arc::ptr_eq(&cache.calendar, &view.calendar)
            && cache.project_id == project_id
            && cache.timeline_start == timeline_start
            && cache.total_days == total_days
    });
    if !cache_matches {
        let day_kinds: Vec<DayKind> = (0..total_days)
            .map(|offset| {
                let date = timeline_start.add_days(i64::try_from(offset).unwrap_or(0));
                view.calendar.day_kind(date, project_scope)
            })
            .collect();
        let last_offset = i64::try_from(total_days.saturating_sub(1)).unwrap_or(0);
        let timeline_end = timeline_start.add_days(last_offset);
        let mut spans = view
            .calendar
            .spans_in(timeline_start, timeline_end, project_scope);
        spans.extend(
            view.calendar
                .event_spans_in(timeline_start, timeline_end, project_scope),
        );
        spans.sort_by_key(|span| (span.start, span.end));
        view.calendar_render_cache = Some(crate::workspace::CalendarRenderCache {
            calendar: Arc::clone(&view.calendar),
            project_id,
            timeline_start,
            total_days,
            day_kinds,
            spans,
        });
    }

    let is_fullscreen = window.is_fullscreen();
    let window_width: f32 = window.viewport_size().width.into();
    let window_height: f32 = window.viewport_size().height.into();
    let reserve_traffic_lights = !view.sidebar_visible && !is_fullscreen;
    let reserved_sidebar = if view.sidebar_visible {
        view.sidebar_width
    } else {
        0.0
    };
    let traffic_lights_pad = if reserve_traffic_lights { 64.0 } else { 0.0 };
    let toolbar_width = (window_width - reserved_sidebar - traffic_lights_pad).max(320.0);
    let rail_width = view.inspector_rail_width();
    let main_area_width = (window_width - reserved_sidebar - rail_width).max(320.0);
    let effective_pane_w = compute_effective_pane_width(view);
    let inspector_width = view.inspector_width;
    let docked_available = main_area_width - effective_pane_w;
    let inspector_mode = if docked_available >= MIN_TIMELINE_WIDTH + inspector_width {
        crate::inspector::InspectorMode::Docked
    } else {
        crate::inspector::InspectorMode::Overlay
    };
    let inspector_open = view.inspector_tab.is_some();
    let body_gantt_width =
        if inspector_open && inspector_mode == crate::inspector::InspectorMode::Docked {
            (main_area_width - inspector_width).max(MIN_TIMELINE_WIDTH)
        } else {
            main_area_width
        };
    let upcoming = upcoming_release(&view.project_releases, today);
    let release_summary = build_project_release_summary(&project, upcoming);
    let inspector_element = if inspector_open {
        Some(crate::inspector::render_inspector(
            view,
            window,
            theme,
            inspector_mode,
            cx,
        ))
    } else {
        None
    };
    let rail_element = crate::inspector::render_tool_rail(view, theme, cx);
    let assignee_picker_element = view
        .assignee_picker
        .as_ref()
        .map(|_| crate::assignee_picker::render_assignee_picker(view, theme, cx));
    let release_picker_element = view
        .release_picker
        .as_ref()
        .map(|_| crate::release_picker::render_release_picker(view, theme, cx));
    let timeline_release_menu_element = release_menu::render_timeline_release_menu(view, theme, cx);
    let timeline_release_editor_element =
        release_menu::render_timeline_release_editor(view, theme, cx);
    let publish_release_dialog_element =
        release_menu::render_publish_release_dialog(view, theme, cx);

    let project_desc: SharedString = view
        .markdown_cache
        .get_or_parse(
            crate::markdown::MarkdownEntityKey::Project(project.id),
            &project.description,
        )
        .first_line
        .clone();

    let (day_kinds, calendar_spans) = match view.calendar_render_cache.as_ref() {
        Some(cache) => (cache.day_kinds.as_slice(), cache.spans.as_slice()),
        None => (&[][..], &[][..]),
    };
    let visible_tasks: Vec<&Task> =
        view.derived_gantt_cache
            .as_ref()
            .map_or_else(Vec::new, |cache| {
                cache
                    .visible_task_indices
                    .iter()
                    .filter_map(|&index| view.tasks.get(index))
                    .collect()
            });
    let visible_count = visible_tasks.len();
    let empty_overrides: HashMap<TaskId, Vec<usize>> = HashMap::new();
    let task_overrides_ref = view
        .derived_gantt_cache
        .as_ref()
        .map_or(&empty_overrides, |cache| &cache.task_override_indices);
    let timeline_viewport_width = (body_gantt_width - effective_pane_w).max(day_width);
    let timeline_ctx = TimelineRenderCtx {
        view,
        timeline_start,
        total_days,
        day_width,
        timeline_viewport_width,
        today,
        theme,
        task_overrides: task_overrides_ref,
        calendar_overrides: &view.calendar_overrides,
    };
    let body_props = GanttBodyProps {
        window_height,
        visible_tasks: &visible_tasks,
        day_kinds,
        calendar_spans,
        gantt_width: body_gantt_width,
    };

    div()
        .flex_1()
        .h_full()
        .min_w_0()
        .flex()
        .flex_col()
        .bg(theme.background)
        .child(render_gantt_toolbar(
            view,
            &project,
            project_desc,
            release_summary,
            toolbar_width,
            reserve_traffic_lights,
            visible_count,
            theme,
            cx,
        ))
        .child(
            div()
                .relative()
                .flex()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .child(render_gantt_body(&timeline_ctx, &body_props, cx)),
                )
                .when_some(inspector_element, |el, inspector| match inspector_mode {
                    crate::inspector::InspectorMode::Docked => el.child(
                        div()
                            .relative()
                            .w(px(inspector_width))
                            .h_full()
                            .flex_shrink_0()
                            .border_l_1()
                            .border_color(theme.border)
                            .bg(theme.background)
                            .child(inspector)
                            .child(crate::inspector::render_inspector_resize_handle(theme, cx)),
                    ),
                    crate::inspector::InspectorMode::Overlay => el.child(
                        div()
                            .absolute()
                            .right(px(rail_width))
                            .top_0()
                            .bottom_0()
                            .w(px(inspector_width))
                            .shadow(vec![BoxShadow {
                                color: gpui::black().opacity(0.18),
                                offset: point(px(-2.0), px(0.0)),
                                blur_radius: px(18.0),
                                spread_radius: px(0.0),
                                inset: false,
                            }])
                            .border_l_1()
                            .border_color(theme.border)
                            .bg(theme.background)
                            .child(inspector)
                            .child(crate::inspector::render_inspector_resize_handle(theme, cx)),
                    ),
                })
                .child(rail_element),
        )
        .when_some(view.context_menu().copied(), |el, menu| {
            el.child(render_task_context_menu(view, menu, theme, cx))
        })
        .when_some(view.group_context_menu().copied(), |el, menu| {
            el.child(render_group_context_menu(view, menu, theme, cx))
        })
        .when_some(view.header_context_menu().copied(), |el, menu| {
            el.child(render_header_context_menu(
                menu,
                view.popover_gen,
                theme,
                cx,
            ))
        })
        .when_some(view.filter_menu_open().copied(), |el, pos| {
            el.child(render_filter_popover(view, pos, theme, cx))
        })
        .when_some(view.duplicate_prompt(), |el, prompt| {
            el.child(render_duplicate_task_dialog(prompt, theme, cx))
        })
        .when_some(view.stage_editor(), |el, editor| {
            let project_id = view.selected_project_id.unwrap_or(ProjectId(0));
            el.child(render_stage_editor(
                editor,
                &view.calendar,
                project_id,
                view.window_height(),
                theme,
                cx,
            ))
        })
        .when_some(view.stage_wait_editor(), |el, editor| {
            el.child(render_stage_wait_editor(editor, theme, cx))
        })
        .when_some(view.date_cell_menu().copied(), |el, menu| {
            el.child(render_date_cell_menu(view, menu, theme, cx))
        })
        .when_some(
            view.task_links_popover()
                .copied()
                .and_then(|popover| table::render_task_links_popover(view, popover, theme, cx)),
            gpui::ParentElement::child,
        )
        .when_some(assignee_picker_element, gpui::ParentElement::child)
        .when_some(release_picker_element, gpui::ParentElement::child)
        .when_some(timeline_release_menu_element, gpui::ParentElement::child)
        .when_some(timeline_release_editor_element, gpui::ParentElement::child)
        .when_some(publish_release_dialog_element, gpui::ParentElement::child)
}

#[allow(clippy::too_many_lines)]
#[allow(clippy::too_many_arguments)]
fn render_gantt_toolbar(
    view: &WorkspaceView,
    project: &Project,
    project_desc: SharedString,
    release_summary: Option<String>,
    toolbar_width: f32,
    reserve_traffic_lights: bool,
    visible_count: usize,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let project_color: Hsla = rgb(project.color_hex).into();
    let project_name: SharedString = project.name.clone().into();
    let total_count = view.tasks.len();
    let count_label = if visible_count == total_count {
        format!("{total_count} 个任务")
    } else {
        format!("{visible_count}/{total_count} 个任务")
    };
    let filters_active = view.filters_active();
    let show_release_summary = toolbar_width >= 700.0;
    let show_task_count = toolbar_width >= 600.0;
    let compact = toolbar_width < 600.0;
    let search_width = if toolbar_width >= 760.0 {
        160.0
    } else if toolbar_width >= 600.0 {
        124.0
    } else {
        96.0
    };

    let left_pad = if reserve_traffic_lights {
        80.0
    } else if compact {
        10.0
    } else {
        16.0
    };
    let right_pad = if compact { 10.0 } else { 18.0 };

    div()
        .h(px(52.0))
        .pl(px(left_pad))
        .pr(px(right_pad))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(if compact { 8.0 } else { 12.0 }))
        .overflow_hidden()
        .bg(theme.surface)
        .border_b_1()
        .border_color(theme.border)
        .window_control_area(WindowControlArea::Drag)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|_this, event: &gpui::MouseDownEvent, window, cx| {
                if event.click_count == 2 {
                    cx.stop_propagation();
                    window.titlebar_double_click();
                }
            }),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_2p5()
                .min_w(px(80.0))
                .flex_1()
                .when(!view.sidebar_visible, |el| {
                    el.child(
                        div()
                            .id("expand-sidebar-btn")
                            .size(px(28.0))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .hover(move |s| s.bg(theme.surface_hover))
                            .active(move |s| s.bg(theme.surface_active))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _event, _window, cx| {
                                    cx.stop_propagation();
                                    this.toggle_sidebar(cx);
                                }),
                            )
                            .child(
                                svg()
                                    .path("sidebar.svg")
                                    .size(px(17.5))
                                    .text_color(theme.text_secondary),
                            ),
                    )
                })
                .child(
                    div()
                        .size(px(12.0))
                        .rounded_full()
                        .flex_shrink_0()
                        .bg(project_color),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .min_w_0()
                                .child(
                                    div()
                                        .min_w_0()
                                        .text_size(theme.font_px(15.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme.text_primary)
                                        .truncate()
                                        .child(project_name),
                                )
                                .when(show_task_count, |row| {
                                    row.child(
                                        div()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded_sm()
                                            .flex_shrink_0()
                                            .bg(theme.sidebar)
                                            .text_size(theme.font_px(11.0))
                                            .text_color(theme.text_muted)
                                            .child(count_label),
                                    )
                                })
                                .when(show_release_summary, |row| {
                                    row.when_some(release_summary, |r, summary| {
                                        r.child(
                                            div()
                                                .id("toolbar-release-summary")
                                                .px_2()
                                                .py_0p5()
                                                .rounded(px(5.0))
                                                .flex_shrink_0()
                                                .bg(theme.surface_selected)
                                                .cursor_pointer()
                                                .hover(move |s| s.bg(theme.accent.opacity(0.18)))
                                                .text_size(theme.font_px(11.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(theme.accent_text)
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|this, _ev, _window, cx| {
                                                        cx.stop_propagation();
                                                        this.open_releases_drawer(None, cx);
                                                    }),
                                                )
                                                .child(summary),
                                        )
                                    })
                                }),
                        )
                        .when(!project.description.is_empty(), |el| {
                            el.child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .text_size(theme.font_px(12.0))
                                    .text_color(theme.text_muted)
                                    .truncate()
                                    .child(project_desc),
                            )
                        }),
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
                        .w(px(search_width))
                        .flex_shrink_0()
                        .child(view.search_input.clone()),
                )
                .child(
                    div()
                        .id("filter-menu-btn")
                        .h(px(28.0))
                        .px(px(if compact { 8.0 } else { 10.0 }))
                        .flex()
                        .items_center()
                        .gap_1()
                        .rounded(px(7.0))
                        .border_1()
                        .border_color(if filters_active || view.filter_menu_open().is_some() {
                            theme.accent
                        } else {
                            theme.border
                        })
                        .bg(if filters_active {
                            theme.surface_selected
                        } else {
                            theme.surface
                        })
                        .text_size(theme.font_px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if filters_active {
                            theme.accent_text
                        } else {
                            theme.text_secondary
                        })
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.surface_hover))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                let pos =
                                    point(event.position.x - px(36.0), event.position.y + px(16.0));
                                let opening = this.filter_menu_open().is_none();
                                this.toggle_filter_menu(pos, cx);
                                if opening {
                                    window.focus(&this.focus_handle, cx);
                                }
                            }),
                        )
                        .child({
                            let active_count = view.active_filter_menu_count();
                            if active_count > 0 {
                                format!("筛选 · {active_count} ▾")
                            } else {
                                "筛选 ▾".to_string()
                            }
                        }),
                ),
        )
}

#[allow(clippy::too_many_lines)]
fn render_gantt_body(
    ctx: &TimelineRenderCtx<'_>,
    props: &GanttBodyProps<'_>,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let TimelineRenderCtx {
        view,
        total_days,
        day_width,
        theme,
        ..
    } = *ctx;
    let GanttBodyProps {
        window_height,
        visible_tasks,
        day_kinds,
        calendar_spans,
        gantt_width,
    } = *props;
    let total_timeline_width = f32_from_usize(total_days) * day_width;
    let widths = view.col_widths;
    let visible = view.col_visible;
    let total_cols_width = view.total_table_columns_width();
    let pane_width = view.table_pane_width.min(total_cols_width);
    let timeline_viewport_width =
        (gantt_width - if view.calendar_only { 0.0 } else { pane_width }).max(day_width);
    let computed_max_scroll = (total_timeline_width - timeline_viewport_width).max(0.0);
    let handle_max_scroll = f32::from(view.timeline_h_scroll.max_offset().x).max(0.0);
    if handle_max_scroll > 0.0 && view.pending_default_scroll.get() {
        view.pending_default_scroll.set(false);
        if f32::from(view.timeline_h_scroll.offset().x) >= 0.0 {
            view.scroll_timeline_to_default();
        }
    }
    let max_timeline_scroll = if handle_max_scroll > 0.0 {
        handle_max_scroll
    } else {
        computed_max_scroll
    };
    let timeline_scroll_left =
        f32::from(view.timeline_h_scroll.offset().x).clamp(-max_timeline_scroll, 0.0);
    #[allow(clippy::cast_possible_truncation)]
    let view_start_offset = ((-timeline_scroll_left).max(0.0) / day_width).floor() as i64;
    #[allow(clippy::cast_possible_truncation)]
    let view_span_days = (timeline_viewport_width / day_width).ceil().max(1.0) as i64;
    let raw_view_start = ctx.timeline_start.add_days(view_start_offset);
    let view_start = view
        .history_zoom_lock
        .map_or(raw_view_start, |(floor, _)| raw_view_start.max(floor));
    let view_end = raw_view_start.add_days(view_span_days);
    let dragged_task_id = match view.active_drag {
        Some(crate::workspace::ActiveDrag::TaskBar(bar)) => Some(bar.task_id),
        Some(crate::workspace::ActiveDrag::StageSegment(stage)) => Some(stage.task_id),
        Some(crate::workspace::ActiveDrag::ExpectedMarker(marker)) => Some(marker.task_id),
        _ => None,
    };
    let filters_active = view.filters_active();
    let (visual_blocks, prefix_heights, collapse_active_to_sticky_bar, active_task_count) =
        if filters_active {
            // When the user explicitly searches or filters (e.g. by a released version),
            // display all matching tasks directly without hiding historical rows off-viewport.
            let raw_blocks = build_visual_blocks(visible_tasks, &view.task_groups);
            let prefix = build_block_prefix_heights(&raw_blocks);
            let count = visible_tasks.len();
            (raw_blocks, prefix, false, count)
        } else {
            let cache_key = PartitionCacheKey {
                view_start,
                view_end,
                today: ctx.today,
                tasks_version: view.tasks_version,
                filter_version: view.filter_version,
                releases_hash: view.project_meta_version,
                filters_active,
                dragged_task_id,
                retained_revision: view.retained_history_revision,
            };
            let cache_hit = view
                .history_partition_cache
                .borrow()
                .as_ref()
                .filter(|cached| cached.key == cache_key)
                .map(|cached| {
                    (
                        cached.materialize(visible_tasks, &view.task_groups),
                        cached.prefix_heights.clone(),
                        cached.collapse_active_to_sticky_bar,
                        cached.active_task_count,
                    )
                });
            if let Some(hit) = cache_hit {
                hit
            } else {
                let raw_blocks = build_visual_blocks(visible_tasks, &view.task_groups);
                let partition = partition_viewport_blocks(
                    raw_blocks,
                    &view.project_releases,
                    ctx.today,
                    view_start,
                    view_end,
                    &view.retained_history_tasks,
                    dragged_task_id,
                );
                let cached = CachedViewportPartition::from_partition(
                    cache_key,
                    &partition,
                    visible_tasks,
                    &view.task_groups,
                );
                let prefix = cached.prefix_heights.clone();
                *view.history_partition_cache.borrow_mut() = Some(cached);
                (
                    partition.blocks,
                    prefix,
                    partition.collapse_active_to_sticky_bar,
                    partition.active_task_count,
                )
            }
        };
    view.history_mode_active.set(collapse_active_to_sticky_bar);
    let selected_ids: HashSet<TaskId> = view.selected_task_ids.iter().copied().collect();
    let multi_drag_payload = if view.selected_task_ids.len() > 1 {
        let task_ids: Vec<TaskId> = view
            .tasks
            .iter()
            .filter(|task| selected_ids.contains(&task.id))
            .map(|task| task.id)
            .collect();
        if task_ids.len() > 1 {
            let count = task_ids.len();
            Some(DraggedTask {
                task_ids: Arc::from(task_ids),
                title: format!("拖动 {count} 个任务").into(),
            })
        } else {
            None
        }
    } else {
        None
    };
    let release_milestones: Vec<ProjectReleaseMilestone> = view
        .project_releases
        .iter()
        .filter_map(|release| {
            release.release_date.map(|date| ProjectReleaseMilestone {
                id: release.id,
                date,
                label: release.version.clone().into(),
                released: release.released,
            })
        })
        .collect();
    let has_release_track = !release_milestones.is_empty();
    let header_h = header_height_with_track(has_release_track);
    let content_height = blocks_total_height(&visual_blocks, 0);
    let sticky_bar_h = if collapse_active_to_sticky_bar {
        HISTORY_ANCHOR_BAR_HEIGHT
    } else {
        0.0
    };
    let bottom_chrome_h = H_SCROLLBAR_HEIGHT + CALENDAR_TRACK_HEIGHT;
    let available_body_h =
        (window_height - 52.0 - header_h - sticky_bar_h - bottom_chrome_h).max(0.0);
    let backlog_max_body_h = (available_body_h * 0.42).clamp(80.0, 260.0);
    let backlog_count = view.tasks.iter().filter(|t| t.is_backlog()).count();
    let backlog_reserved_h = if view.calendar_only {
        0.0
    } else if view.backlog_expanded {
        #[allow(clippy::cast_precision_loss)]
        let est_rows_h = ((backlog_count + 2) as f32) * ROW_HEIGHT;
        HISTORY_RELEASE_HEADER_HEIGHT + 1.0 + est_rows_h.min(backlog_max_body_h)
    } else {
        HISTORY_RELEASE_HEADER_HEIGHT + 1.0
    };
    let (blank_rows, base_rows_height) = vertical_scroll_metrics(
        content_height,
        available_body_h,
        filters_active || collapse_active_to_sticky_bar,
    );
    let rows_height = if content_height + backlog_reserved_h > available_body_h {
        (content_height + backlog_reserved_h).max(base_rows_height)
    } else {
        base_rows_height
    };
    view.last_rendered_blank_rows.set(blank_rows);

    let summary_available_width = (pane_width - BOTTOM_SUMMARY_HORIZONTAL_INSET).max(0.0);
    let max_table_h_scroll = (total_cols_width - pane_width).max(0.0);
    let has_table_h_overflow = max_table_h_scroll > 1.0;
    let table_header_scroll_left =
        f32::from(view.table_h_scroll.offset().x).clamp(-max_table_h_scroll, 0.0);

    let visible_days = compute_visible_day_range(
        total_days,
        day_width,
        timeline_scroll_left,
        timeline_viewport_width,
    );
    let timeline_left_offset = if view.calendar_only { 0.0 } else { pane_width };
    let scroll_y = (-f32::from(view.task_v_scroll.offset().y)).max(0.0);
    view.history_anchor_row
        .set(find_top_anchor_task(&visual_blocks, scroll_y));
    let visible_blocks = compute_visible_block_range_indexed(
        &prefix_heights,
        scroll_y,
        available_body_h.max(ROW_HEIGHT),
    );
    let visible_block_slice = &visual_blocks[visible_blocks.start..visible_blocks.end];
    let table_lookup = TableRowLookup::new(view);

    div()
        .relative()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .overflow_hidden()
        .bg(theme.background)
        .child(
            // Sticky header row shared across the data table and calendar timeline.
            div()
                .h(px(header_h))
                .w_full()
                .flex_shrink_0()
                .flex()
                .when(!view.calendar_only, |el| {
                    el.child(
                        div()
                            .relative()
                            .w(px(pane_width))
                            .h_full()
                            .flex_shrink_0()
                            .overflow_hidden()
                            .bg(theme.surface)
                            .border_r_1()
                            .border_b_1()
                            .border_color(theme.border)
                            .child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .left(px(table_header_scroll_left))
                                    .w(px(total_cols_width))
                                    .h(px(header_h))
                                    .child(render_table_header_row(
                                        widths,
                                        visible,
                                        view.col_order,
                                        header_h,
                                        theme,
                                        cx,
                                    )),
                            ),
                    )
                })
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .overflow_hidden()
                        .bg(theme.sidebar)
                        .border_b_1()
                        .border_color(theme.border)
                        .child(
                            div()
                                .absolute()
                                .top_0()
                                .left(px(timeline_scroll_left))
                                .w(px(total_timeline_width))
                                .h(px(header_h))
                                .child(render_timeline_header(
                                    ctx,
                                    timeline_scroll_left,
                                    timeline_viewport_width,
                                    visible_days,
                                    &release_milestones,
                                    day_kinds,
                                    cx,
                                )),
                        ),
                ),
        )
        .child(
            // Unified vertical scroll viewport so table rows and timeline rows always move together.
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(
                    // Full-height static column backdrop (weekends, week dividers, today & release guides)
                    // rendered once behind the scrollable timeline so semi-transparent tints never stack.
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .when(!view.calendar_only, |el| {
                            el.child(
                                div()
                                    .w(px(pane_width))
                                    .h_full()
                                    .flex_shrink_0()
                                    .bg(theme.surface)
                                    .border_r_1()
                                    .border_color(theme.border),
                            )
                        })
                        .child(
                            div()
                                .relative()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .overflow_hidden()
                                .bg(theme.background)
                                .child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .bottom_0()
                                        .left(px(timeline_scroll_left))
                                        .w(px(total_timeline_width))
                                        .child(render_empty_timeline_row(
                                            ctx,
                                            visible_days,
                                            &release_milestones,
                                            day_kinds,
                                        )),
                                ),
                        ),
                )
                .when(collapse_active_to_sticky_bar, |el| {
                    el.child(
                        div()
                            .id("history-sticky-active-bar")
                            .h(px(HISTORY_ANCHOR_BAR_HEIGHT))
                            .w_full()
                            .flex_shrink_0()
                            .px_3()
                            .bg(theme.surface_elevated)
                            .border_b_1()
                            .border_color(theme.border)
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .size(px(7.0))
                                            .rounded_full()
                                            .bg(theme.accent),
                                    )
                                    .child(
                                        div()
                                            .text_size(theme.font_px(12.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme.text_primary)
                                            .child(format!(
                                                "进行中 · {active_task_count} 项（均在右侧）"
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .id("history-back-to-today")
                                    .px_2p5()
                                    .py_0p5()
                                    .rounded_full()
                                    .flex_shrink_0()
                                    .bg(theme.accent.opacity(0.12))
                                    .border_1()
                                    .border_color(theme.accent.opacity(0.28))
                                    .cursor_pointer()
                                    .text_size(theme.font_px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.accent_text)
                                    .hover(move |s| s.bg(theme.accent.opacity(0.22)))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _ev, _window, cx| {
                                            cx.stop_propagation();
                                            this.jump_timeline_to_today(cx);
                                        }),
                                    )
                                    .child("回到今天 →"),
                            ),
                    )
                })
                .child(
                    div()
                        .id("gantt-body-v-scroll")
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_y_scroll()
                        .restrict_scroll_to_axis()
                        .track_scroll(&view.task_v_scroll)
                        .on_scroll(cx.listener(|this, _event, _window, cx| {
                            let cur_y = f32::from(this.task_v_scroll.offset().y);
                            if (this.last_body_scroll_y.get() - cur_y).abs() > 0.5 {
                                this.last_body_scroll_y.set(cur_y);
                                if this.dismiss_hover_card_on_scroll() {
                                    cx.notify();
                                }
                            }
                        }))
                        .child(
                            div()
                                .w_full()
                                .h(px(rows_height))
                                .min_h_full()
                                .flex()
                                .when(!view.calendar_only, |el| {
                                    el.child(
                                        div()
                                            .id("gantt-table-h-scroll")
                                            .w(px(pane_width))
                                            .h_full()
                                            .flex_shrink_0()
                                            .overflow_x_scroll()
                                            .restrict_scroll_to_axis()
                                            .track_scroll(&view.table_h_scroll)
                                            .bg(theme.surface)
                                            .border_r_1()
                                            .border_color(theme.border)
                                            .on_scroll(cx.listener(|this, _event, _window, cx| {
                                                this.on_task_table_scroll(cx);
                                            }))
                                            .child(
                                                div()
                                                    .w(px(total_cols_width))
                                                    .h(px(rows_height))
                                                    .flex()
                                                    .flex_col()
                                                    .when(visible_blocks.top_spacer > 0.0, |el| {
                                                        el.child(
                                                            div()
                                                                .w_full()
                                                                .h(px(visible_blocks.top_spacer))
                                                                .flex_shrink_0(),
                                                        )
                                                    })
                                                    .children(visible_block_slice.iter().enumerate().map(|(rel_idx, block)| {
                                                        let block_top_y = prefix_heights
                                                            .get(visible_blocks.start + rel_idx)
                                                            .copied()
                                                            .unwrap_or(0.0);
                                                        match block {
                                                            VisualBlock::Solo(task) => {
                                                                render_task_table_row(
                                                                    view,
                                                                    &table_lookup,
                                                                    task,
                                                                    widths,
                                                                    visible,
                                                                    false,
                                                                    multi_drag_payload.as_ref(),
                                                                    theme,
                                                                    cx,
                                                                )
                                                                .into_any_element()
                                                            }
                                                            VisualBlock::Group { group, tasks } => {
                                                                let group_rows = compute_visible_group_rows(
                                                                    tasks.len(),
                                                                    block_top_y,
                                                                    scroll_y,
                                                                    available_body_h.max(ROW_HEIGHT),
                                                                );
                                                                render_table_group_box(
                                                                    view,
                                                                    &table_lookup,
                                                                    group,
                                                                    tasks,
                                                                    group_rows,
                                                                    widths,
                                                                    visible,
                                                                    multi_drag_payload.as_ref(),
                                                                    theme,
                                                                    cx,
                                                                )
                                                                .into_any_element()
                                                            }
                                                            VisualBlock::HistoryReleaseHeader {
                                                                release_id,
                                                                version,
                                                                release_date,
                                                                count,
                                                            } => {
                                                                let rid = *release_id;
                                                                let rdate = *release_date;
                                                                let is_hovered = rid.is_some_and(|id| {
                                                                    view.hovered_release_ids
                                                                        .contains(&id)
                                                                });
                                                                let header_key = rid.map_or(0_u64, |id| {
                                                                    u64::try_from(id.as_i64())
                                                                        .unwrap_or(0)
                                                                });
                                                                let rel_tokens =
                                                                    theme.release_flag_released;
                                                                div()
                                                                    .id((
                                                                        "history-release-header",
                                                                        header_key,
                                                                    ))
                                                                    .w_full()
                                                                    .h(px(HISTORY_RELEASE_HEADER_HEIGHT))
                                                                    .px_3()
                                                                    .flex_shrink_0()
                                                                    .bg(if is_hovered {
                                                                        theme.surface_hover
                                                                            .opacity(0.75)
                                                                    } else {
                                                                        theme.sidebar.opacity(0.45)
                                                                    })
                                                                    .hover(move |s| {
                                                                        s.bg(theme.surface_hover
                                                                            .opacity(0.65))
                                                                    })
                                                                    .border_y_1()
                                                                    .border_color(theme.grid_line)
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap_2()
                                                                    .when(rid.is_some(), |el| {
                                                                        el.cursor_pointer()
                                                                            .on_mouse_down(
                                                                                MouseButton::Left,
                                                                                cx.listener(
                                                                                    move |this,
                                                                                          _ev,
                                                                                          _window,
                                                                                          cx| {
                                                                                        cx.stop_propagation();
                                                                                        this.open_releases_drawer(
                                                                                            rid,
                                                                                            cx,
                                                                                        );
                                                                                    },
                                                                                ),
                                                                            )
                                                                    })
                                                                    .child(
                                                                        div()
                                                                            .h(px(17.0))
                                                                            .px_1p5()
                                                                            .rounded(px(4.0))
                                                                            .bg(if rid.is_some() {
                                                                                rel_tokens.bg
                                                                            } else if theme.is_dark {
                                                                                theme.surface_hover
                                                                                    .opacity(0.6)
                                                                            } else {
                                                                                theme.surface
                                                                            })
                                                                            .flex()
                                                                            .items_center()
                                                                            .gap_1()
                                                                            .text_size(theme.font_px(10.5))
                                                                            .font_weight(FontWeight::MEDIUM)
                                                                            .text_color(if rid.is_some() {
                                                                                rel_tokens.text
                                                                            } else {
                                                                                theme.text_secondary
                                                                            })
                                                                            .when(rid.is_some(), |el| {
                                                                                el.child(
                                                                                    div()
                                                                                        .text_size(theme.font_px(10.0))
                                                                                        .child("✓"),
                                                                                )
                                                                            })
                                                                            .child(version.clone()),
                                                                    )
                                                                    .when_some(rdate, |el, d| {
                                                                        el.child(
                                                                            div()
                                                                                .text_size(
                                                                                    theme.font_px(10.5),
                                                                                )
                                                                                .text_color(
                                                                                    theme.text_muted,
                                                                                )
                                                                                .child(d.format_iso()),
                                                                        )
                                                                    })
                                                                    .child(
                                                                        div()
                                                                            .text_size(
                                                                                theme.font_px(10.5),
                                                                            )
                                                                            .text_color(
                                                                                theme.text_muted,
                                                                            )
                                                                            .child(format!(
                                                                                "· {count} 项"
                                                                            )),
                                                                    )
                                                                    .into_any_element()
                                                            }
                                                            VisualBlock::ActiveQuickAddRow(
                                                                row_idx,
                                                            ) => {
                                                                table::render_active_quick_add_row(
                                                                    view, *row_idx, widths,
                                                                    visible, theme, cx,
                                                                )
                                                                .into_any_element()
                                                            }
                                                        }
                                                    }))
                                                    .when(visible_blocks.bottom_spacer > 0.0, |el| {
                                                        el.child(
                                                            div()
                                                                .w_full()
                                                                .h(px(visible_blocks.bottom_spacer))
                                                                .flex_shrink_0(),
                                                        )
                                                    })
                                                    .children((0..blank_rows).map(|blank_idx| {
                                                        render_blank_table_row(
                                                            view,
                                                            blank_idx,
                                                            widths,
                                                            visible,
                                                            theme,
                                                            cx,
                                                        )
                                                    })),
                                            ),
                                    )
                                })
                                .child(
                                    div()
                                        .id("gantt-timeline-scroll")
                                        .relative()
                                        .flex_1()
                                        .min_w_0()
                                        .h_full()
                                        .overflow_x_scroll()
                                        .restrict_scroll_to_axis()
                                        .track_scroll(&view.timeline_h_scroll)
                                        .cursor_grab()
                                        .on_hover(cx.listener(
                                            |this, hovered: &bool, _window, cx| {
                                                if !*hovered && this.clear_timeline_hover() {
                                                    cx.notify();
                                                }
                                            },
                                        ))
                                        .on_scroll(cx.listener(|this, _event, _window, cx| {
                                            this.on_timeline_scroll(cx);
                                        }))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(
                                                |this, event: &gpui::MouseDownEvent, _window, cx| {
                                                    this.dismiss_overlays(cx);
                                                    cx.stop_propagation();
                                                    let start_x: f32 = event.position.x.into();
                                                    this.start_timeline_pan(start_x, cx);
                                                },
                                            ),
                                        )
                                        .child(
                                            div()
                                                .relative()
                                                .w(px(total_timeline_width))
                                                .h(px(rows_height))
                                                .flex()
                                                .flex_col()
                                                .child({
                                                    let origin_cell =
                                                        Rc::clone(&view.timeline_origin_x);
                                                    canvas(
                                                        |_, _, _| (),
                                                        move |bounds, (), _window, _cx| {
                                                            if bounds.size.width > px(0.0) {
                                                                origin_cell.set(f32::from(
                                                                    bounds.origin.x,
                                                                ));
                                                            }
                                                        },
                                                    )
                                                    .absolute()
                                                    .top_0()
                                                    .left_0()
                                                    .w(px(total_timeline_width))
                                                    .h(px(rows_height))
                                                })
                                                .when(visible_blocks.top_spacer > 0.0, |el| {
                                                    el.child(
                                                        div()
                                                            .w_full()
                                                            .h(px(visible_blocks.top_spacer))
                                                            .flex_shrink_0(),
                                                    )
                                                })
                                                .children(visible_block_slice.iter().enumerate().map(|(rel_idx, block)| {
                                                    let block_top_y = prefix_heights
                                                        .get(visible_blocks.start + rel_idx)
                                                        .copied()
                                                        .unwrap_or(0.0);
                                                    match block {
                                                        VisualBlock::Solo(task) => {
                                                            render_timeline_row(ctx, task, cx)
                                                                .into_any_element()
                                                        }
                                                        VisualBlock::Group { group, tasks } => {
                                                            let group_rows = compute_visible_group_rows(
                                                                tasks.len(),
                                                                block_top_y,
                                                                scroll_y,
                                                                available_body_h.max(ROW_HEIGHT),
                                                            );
                                                            render_timeline_group_box(
                                                                ctx, group, tasks, group_rows, cx,
                                                            )
                                                            .into_any_element()
                                                        }
                                                        VisualBlock::HistoryReleaseHeader {
                                                            release_id,
                                                            ..
                                                        } => {
                                                            let is_hovered =
                                                                release_id.is_some_and(|id| {
                                                                    view.hovered_release_ids
                                                                        .contains(&id)
                                                                });
                                                            div()
                                                                .w(px(total_timeline_width))
                                                                .h(px(HISTORY_RELEASE_HEADER_HEIGHT))
                                                                .flex_shrink_0()
                                                                .bg(if is_hovered {
                                                                    theme.release_flag_released.bg
                                                                } else {
                                                                    theme.sidebar.opacity(0.22)
                                                                })
                                                                .border_b_1()
                                                                .border_color(theme.grid_line)
                                                                .into_any_element()
                                                        }
                                                        VisualBlock::ActiveQuickAddRow(_) => div()
                                                            .w(px(total_timeline_width))
                                                            .h(px(ROW_HEIGHT))
                                                            .flex_shrink_0()
                                                            .border_b_1()
                                                            .border_color(theme.grid_line)
                                                            .into_any_element(),
                                                    }
                                                }))
                                                .when(visible_blocks.bottom_spacer > 0.0, |el| {
                                                    el.child(
                                                        div()
                                                            .w_full()
                                                            .h(px(visible_blocks.bottom_spacer))
                                                            .flex_shrink_0(),
                                                    )
                                                })
                                                .when(cx.has_active_drag() && blank_rows > 0, |el| {
                                                    el.child(
                                                        div()
                                                            .id("timeline-blank-drop")
                                                            .w(px(total_timeline_width))
                                                            .h(px(f32_from_usize(blank_rows)
                                                                * ROW_HEIGHT))
                                                            .flex_shrink_0()
                                                            .drag_over::<DraggedGroup>(
                                                                move |style, _, _, _| {
                                                                    style
                                                                        .border_t_2()
                                                                        .border_color(theme.accent)
                                                                },
                                                            )
                                                            .drag_over::<DraggedTask>(
                                                                move |style, _, _, _| {
                                                                    style
                                                                        .border_t_2()
                                                                        .border_color(theme.accent)
                                                                },
                                                            )
                                                            .on_drop(cx.listener(
                                                                |this,
                                                                 dragged: &DraggedGroup,
                                                                 _window,
                                                                 cx| {
                                                                    this.move_group_to_end(
                                                                        dragged.group_id,
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                            .on_drop(cx.listener(
                                                                |this,
                                                                 dragged: &DraggedTask,
                                                                 _window,
                                                                 cx| {
                                                                    this.move_tasks_out_to_end(
                                                                        &dragged.task_ids,
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                    )
                                                }),
                                        ),
                                ),
                        ),
                )
                .when(filters_active && visible_tasks.is_empty(), |el| {
                    el.child(
                        div()
                            .absolute()
                            .top(px(40.0))
                            .left(px(timeline_left_offset))
                            .right_0()
                            .flex()
                            .justify_center()
                            .text_size(theme.font_px(13.0))
                            .text_color(theme.text_muted)
                            .child("没有匹配当前筛选条件的任务"),
                    )
                }),
        )
        .child(
            // Unified bottom container: left delivery summary, right holiday track + timeline scrollbar.
            div()
                .h(px(CALENDAR_TRACK_HEIGHT + H_SCROLLBAR_HEIGHT))
                .w_full()
                .flex_shrink_0()
                .flex()
                .border_t_1()
                .border_color(theme.grid_line)
                .when(!view.calendar_only, |el| {
                    let left = div()
                        .w(px(pane_width))
                        .h_full()
                        .flex_shrink_0()
                        .border_r_1()
                        .border_color(theme.border)
                        .bg(theme.sidebar)
                        .flex()
                        .flex_col();
                    let left = if has_table_h_overflow {
                        left.child(
                            div()
                                .h(px(CALENDAR_TRACK_HEIGHT))
                                .w_full()
                                .flex_shrink_0()
                                .px_3()
                                .flex()
                                .items_center()
                                .overflow_hidden()
                                .child(render_bottom_track_summary(
                                    view,
                                    summary_available_width,
                                    theme,
                                    cx,
                                )),
                        )
                        .child(render_table_horizontal_scrollbar(
                            view,
                            pane_width,
                            total_cols_width,
                            theme,
                            cx,
                        ))
                    } else {
                        left.child(
                            div()
                                .flex_1()
                                .w_full()
                                .px_3()
                                .flex()
                                .items_center()
                                .overflow_hidden()
                                .child(render_bottom_track_summary(
                                    view,
                                    summary_available_width,
                                    theme,
                                    cx,
                                )),
                        )
                    };
                    el.child(left)
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .h(px(CALENDAR_TRACK_HEIGHT))
                                .w_full()
                                .flex_shrink_0()
                                .child(render_calendar_track(
                                    ctx,
                                    timeline_scroll_left,
                                    visible_days,
                                    calendar_spans,
                                )),
                        )
                        .child(render_timeline_horizontal_scrollbar(
                            view,
                            total_timeline_width,
                            theme,
                            cx,
                        )),
                ),
        )
        .when(!view.calendar_only, |el| {
            let expanded = view.backlog_expanded;
            let arrow = if expanded { "▾" } else { "▸" };
            let backlog_tasks = if expanded {
                view.backlog_tasks()
            } else {
                Vec::new()
            };
            let backlog_drawer = div()
                .id("pinned-backlog-drawer")
                .absolute()
                .left_0()
                .bottom(px(bottom_chrome_h))
                .w(px(pane_width))
                .bg(theme.backlog_surface)
                .border_t_1()
                .border_r_1()
                .border_color(theme.border)
                .shadow(vec![BoxShadow {
                    color: gpui::black().opacity(if theme.is_dark { 0.24 } else { 0.06 }),
                    offset: point(px(0.0), px(-2.0)),
                    blur_radius: px(6.0),
                    spread_radius: px(0.0),
                    inset: false,
                }])
                .drag_over::<DraggedTask>(move |style, _, _, _| {
                    style.border_t_2().border_color(theme.accent)
                })
                .on_drop(cx.listener(|this, dragged: &DraggedTask, _window, cx| {
                    for &tid in dragged.task_ids.iter() {
                        this.move_task_to_backlog(tid, cx);
                    }
                }))
                .flex()
                .flex_col()
                .child(
                    div()
                        .id("backlog-section-header")
                        .w_full()
                        .h(px(HISTORY_RELEASE_HEADER_HEIGHT))
                        .px_3()
                        .flex_shrink_0()
                        .bg(theme.sidebar)
                        .hover(move |s| s.bg(theme.surface_hover))
                        .when(expanded, |el| {
                            el.border_b_1().border_color(theme.grid_line)
                        })
                        .flex()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _ev, _window, cx| {
                                cx.stop_propagation();
                                this.toggle_backlog_expanded(cx);
                            }),
                        )
                        .child(
                            div()
                                .text_size(theme.font_px(11.0))
                                .text_color(theme.text_muted)
                                .child(arrow),
                        )
                        .child(
                            div()
                                .text_size(theme.font_px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text_secondary)
                                .child("规划事项"),
                        )
                        .child(
                            div()
                                .px_1p5()
                                .rounded_full()
                                .bg(theme.surface_hover)
                                .text_size(theme.font_px(10.5))
                                .text_color(theme.text_muted)
                                .child(format!("{backlog_count}")),
                        ),
                )
                .when(expanded, |el| {
                    el.child(
                        div()
                            .id("pinned-backlog-scroll")
                            .w_full()
                            .max_h(px(backlog_max_body_h))
                            .overflow_y_scroll()
                            .overflow_x_hidden()
                            .bg(theme.backlog_surface)
                            .child(
                                div()
                                    .relative()
                                    .left(px(table_header_scroll_left))
                                    .w(px(total_cols_width))
                                    .flex()
                                    .flex_col()
                                    .children(backlog_tasks.iter().map(|task| {
                                        render_task_table_row(
                                            view,
                                            &table_lookup,
                                            task,
                                            widths,
                                            visible,
                                            false,
                                            multi_drag_payload.as_ref(),
                                            theme,
                                            cx,
                                        )
                                    }))
                                    .child(render_backlog_quick_add_row(
                                        view, 0, widths, visible, theme, cx,
                                    ))
                                    .child(render_backlog_quick_add_row(
                                        view, 1, widths, visible, theme, cx,
                                    )),
                            ),
                    )
                });
            el.child(backlog_drawer)
                .child(
                    // Soft left-edge shadow cast from the data table onto the calendar pane.
                    div()
                    .absolute()
                    .top_0()
                    .left(px(pane_width - 1.0))
                    .w(px(1.0))
                    .h_full()
                    .shadow(vec![
                        BoxShadow {
                            color: gpui::black().opacity(0.10),
                            offset: point(px(3.0), px(0.0)),
                            blur_radius: px(10.0),
                            spread_radius: px(0.0),
                            inset: false,
                        },
                        BoxShadow {
                            color: gpui::black().opacity(0.05),
                            offset: point(px(1.0), px(0.0)),
                            blur_radius: px(3.0),
                            spread_radius: px(0.0),
                            inset: false,
                        },
                    ]),
            )
            .child(
                // Invisible draggable split resize handle along the seam.
                div()
                    .id("gantt-split-divider")
                    .absolute()
                    .top(px(header_h + sticky_bar_h))
                    .bottom_0()
                    .left(px(pane_width - 3.0))
                    .w(px(6.0))
                    .cursor_col_resize()
                    .hover(move |s| s.bg(theme.accent.opacity(0.45)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &gpui::MouseDownEvent, _window, cx| {
                            cx.stop_propagation();
                            let start_x: f32 = event.position.x.into();
                            this.start_split_resize(start_x, cx);
                        }),
                    ),
            )
        })
        .when_some(
            date_picker::render_active_task_date_picker(view, theme, cx),
            gpui::ParentElement::child,
        )
}

/// Computes the blank filler rows and scrollable content height for the Gantt body.
///
/// When real content already fits inside the viewport, the blank filler rows must not
/// extend the scrollable height, otherwise a wheel/trackpad gesture produces a slight
/// bounce with no additional content to reveal. Only overflowing content (a used last
/// row obscured below the viewport) keeps its scroll range and trailing drop rows.
fn vertical_scroll_metrics(
    content_height: f32,
    available_body_h: f32,
    filters_active: bool,
) -> (usize, f32) {
    if content_height - available_body_h > 0.5 {
        return (0, content_height);
    }
    if filters_active {
        return (0, available_body_h);
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let blank_rows = ((available_body_h - content_height).max(0.0) / ROW_HEIGHT).ceil() as usize;
    (blank_rows, available_body_h)
}

fn tabular_nums_features() -> gpui::FontFeatures {
    static TNUM: std::sync::LazyLock<gpui::FontFeatures> =
        std::sync::LazyLock::new(|| gpui::FontFeatures(Arc::new(vec![("tnum".to_string(), 1)])));
    TNUM.clone()
}

pub(crate) fn format_bar_label(task: &Task) -> SharedString {
    if task.assignees.is_empty() {
        format!("[{}] {}", task.priority.as_str(), task.title).into()
    } else {
        format!(
            "[{}] {} · {}",
            task.priority.as_str(),
            task.title,
            format_assignees(&task.assignees)
        )
        .into()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProgressBucket {
    Design,
    Dev,
    Integration,
    Test,
    Uat,
    Release,
    Waiting,
    NotStarted,
    Delayed,
    DoneReleased,
}

const PROGRESS_BUCKET_COUNT: usize = 10;

impl ProgressBucket {
    /// Bucket used by the bottom status bar for a single task.
    pub(crate) fn for_task(task: &Task) -> Self {
        task_progress_bucket(task)
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Design => "设计",
            Self::Dev => "开发",
            Self::Integration => "联调",
            Self::Test => "测试",
            Self::Uat => "UAT",
            Self::Release => "上线",
            Self::Waiting => "等待",
            Self::NotStarted => "未开始",
            Self::Delayed => "延期",
            Self::DoneReleased => "已上线",
        }
    }

    const fn compact_label(self) -> &'static str {
        match self {
            Self::NotStarted => "未",
            Self::Design => "设",
            Self::Dev => "开",
            Self::Integration => "联",
            Self::Test => "测",
            Self::Uat => "UAT",
            Self::Waiting => "等",
            Self::Delayed => "延",
            Self::Release => "上",
            Self::DoneReleased => "完",
        }
    }

    pub(crate) const fn index(self) -> usize {
        match self {
            Self::NotStarted => 0,
            Self::Design => 1,
            Self::Dev => 2,
            Self::Integration => 3,
            Self::Test => 4,
            Self::Uat => 5,
            Self::Waiting => 6,
            Self::Release => 7,
            Self::Delayed => 8,
            Self::DoneReleased => 9,
        }
    }

    /// Whether a task matches the bucket when used as a bottom-bar filter.
    pub(crate) fn matches_task(self, task: &Task) -> bool {
        match self {
            Self::Waiting => task.current_stage().is_some_and(|stage| {
                stage.stage_key != StageKey::Release && stage.state() == StageState::Waiting
            }),
            Self::Delayed => false,
            _ => Self::for_task(task) == self,
        }
    }

    fn color(self, theme: &Theme) -> Hsla {
        match self {
            Self::Design => theme.stage_pair(StageKey::Design).fill,
            Self::Dev => theme.stage_pair(StageKey::Dev).fill,
            Self::Integration => theme.stage_pair(StageKey::Integration).fill,
            Self::Test => theme.stage_pair(StageKey::Test).fill,
            Self::Uat => theme.stage_pair(StageKey::Uat).fill,
            Self::Release => theme.stage_pair(StageKey::Release).fill,
            Self::Waiting => theme.warning.text,
            Self::NotStarted => theme.stage_pair(StageKey::Design).fill.opacity(0.35),
            Self::Delayed => theme.danger,
            Self::DoneReleased => theme.success,
        }
    }

    /// Accent used for the block's soft tint and border.
    fn block_tint(self, theme: &Theme) -> Hsla {
        match self {
            Self::Waiting => theme.warning.fill,
            Self::NotStarted => theme.priority_p2.fill,
            Self::Delayed => theme.danger,
            other => other.color(theme),
        }
    }
}

fn task_progress_bucket(task: &Task) -> ProgressBucket {
    if task.stages.is_empty() {
        return match task.status {
            TaskStatus::Done => ProgressBucket::DoneReleased,
            TaskStatus::Uat => ProgressBucket::Uat,
            TaskStatus::Testing => ProgressBucket::Test,
            TaskStatus::InProgress => ProgressBucket::Dev,
            TaskStatus::Pending => ProgressBucket::NotStarted,
        };
    }
    if matches!(task.status, TaskStatus::Done) || task.current_stage().is_none() {
        return ProgressBucket::DoneReleased;
    }
    if matches!(task.status, TaskStatus::Pending) {
        return ProgressBucket::NotStarted;
    }
    let Some(stage) = task.current_stage() else {
        return ProgressBucket::DoneReleased;
    };
    match stage.stage_key {
        StageKey::Release => ProgressBucket::Release,
        StageKey::Uat => ProgressBucket::Uat,
        StageKey::Test => ProgressBucket::Test,
        StageKey::Integration => ProgressBucket::Integration,
        StageKey::Dev => ProgressBucket::Dev,
        StageKey::Design => ProgressBucket::Design,
    }
}

/// Single source of truth describing why an unfinished task is delayed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TaskDelayInfo {
    /// Calendar days elapsed past `task.end_date` when `task.end_date < today`.
    pub(crate) past_end_days: Option<i64>,
    /// Whether the task's bound unreleased milestone is at risk or already overdue.
    pub(crate) launch_at_risk: bool,
    /// Calendar days by which the task or its unreleased milestone is past `release_date`.
    pub(crate) release_overdue_days: Option<i64>,
    /// True when the task is `ReadyToShip` (all pre-release stages delivered) and its
    /// bound unreleased milestone has passed its planned release date.
    pub(crate) ready_to_ship_milestone_overdue: bool,
    /// Non-skipped incomplete pre-release stages whose expected delivery date is overdue,
    /// paired with their overdue workday count.
    pub(crate) overdue_stages: Vec<(flux_core::StageId, StageKey, i64)>,
}

impl TaskDelayInfo {
    /// Compact primary delay figure for inline badges: prefers `past_end_days`,
    /// then the maximum overdue workday count across overdue stages, then
    /// `release_overdue_days`.
    pub(crate) fn headline_days(&self) -> Option<i64> {
        self.past_end_days
            .or_else(|| self.overdue_stages.iter().map(|&(_, _, days)| days).max())
            .or(self.release_overdue_days)
    }

    /// Multi-reason tooltip copy explaining every active delay cause.
    pub(crate) fn tooltip_summary(&self) -> String {
        if self.ready_to_ship_milestone_overdue {
            return self.release_overdue_days.map_or_else(
                || "所属里程碑已逾期尚未发布".to_string(),
                |days| format!("所属里程碑已逾期 {days} 天尚未发布"),
            );
        }
        let mut parts: Vec<String> = Vec::new();
        if let Some(days) = self.past_end_days {
            parts.push(format!("已过计划结束日 {days} 天"));
        }
        if let Some(days) = self.release_overdue_days {
            parts.push(format!("超出所属里程碑计划日 {days} 天"));
        } else if self.launch_at_risk {
            parts.push("超出所属里程碑计划日".to_string());
        }
        for &(_, key, days) in &self.overdue_stages {
            parts.push(format!("{}期望交付逾期 {days} 个工作日", key.label()));
        }
        parts.join(" · ")
    }
}

/// Computes the structured delay breakdown for a task according to its
/// [`flux_core::TaskLifecycle`], returning `None` for backlog, shipped/done,
/// or on-track tasks.
pub(crate) fn task_delay_info(
    task: &Task,
    releases: &[flux_core::ProjectRelease],
    today: CivilDate,
    calendar: &WorkCalendar,
) -> Option<TaskDelayInfo> {
    let lifecycle = task.lifecycle();
    if task.is_in_backlog()
        || matches!(task.status, TaskStatus::Done)
        || matches!(lifecycle, flux_core::TaskLifecycle::Shipped { .. })
    {
        return None;
    }

    let bound_release = task
        .release_id
        .and_then(|rid| releases.iter().find(|r| r.id == rid));

    if matches!(lifecycle, flux_core::TaskLifecycle::ReadyToShip) {
        let overdue_days = bound_release
            .filter(|rel| !rel.released)
            .and_then(|rel| rel.release_date)
            .filter(|&release_date| release_date < today)
            .map(|release_date| release_date.days_between(today))?;
        return Some(TaskDelayInfo {
            past_end_days: None,
            launch_at_risk: true,
            release_overdue_days: Some(overdue_days),
            ready_to_ship_milestone_overdue: true,
            overdue_stages: Vec::new(),
        });
    }

    let past_end_days = task
        .end_date()
        .filter(|&end| end < today)
        .map(|end| end.days_between(today));
    let mut overdue_stage_refs: Vec<&flux_core::TaskStage> = task
        .stages
        .iter()
        .filter(|stage| {
            stage.stage_key != StageKey::Release
                && !stage.skipped
                && stage.expected_delivery_status(today, 0, calendar, task.project_id)
                    == ExpectedDeliveryStatus::Overdue
        })
        .collect();
    overdue_stage_refs.sort_by_key(|stage| stage.order_key());
    let overdue_stages: Vec<(flux_core::StageId, StageKey, i64)> = overdue_stage_refs
        .into_iter()
        .map(|stage| {
            let days = stage.delivery_overdue_workdays(today, calendar, task.project_id);
            (stage.id, stage.stage_key, days)
        })
        .collect();

    let release_overdue_days = bound_release
        .filter(|rel| !rel.released)
        .and_then(|rel| rel.release_date)
        .and_then(|release_date| {
            let effective_end = task.end_date().map_or(today, |end| end.max(today));
            (effective_end > release_date).then(|| release_date.days_between(effective_end))
        });
    let launch_at_risk = release_overdue_days.is_some();

    if past_end_days.is_none() && !launch_at_risk && overdue_stages.is_empty() {
        return None;
    }
    Some(TaskDelayInfo {
        past_end_days,
        launch_at_risk,
        release_overdue_days,
        ready_to_ship_milestone_overdue: false,
        overdue_stages,
    })
}

/// Whether a task is delayed: its schedule runs past its assigned release date,
/// its end date is in the past while unfinished, or one of its stages has an
/// overdue expected delivery date.
pub(crate) fn task_is_delayed(
    task: &Task,
    releases: &[flux_core::ProjectRelease],
    today: CivilDate,
    calendar: &WorkCalendar,
) -> bool {
    task_delay_info(task, releases, today, calendar).is_some()
}

#[derive(Clone, Copy)]
pub(crate) struct StatusBarStats {
    pub(crate) bucket_counts: [usize; PROGRESS_BUCKET_COUNT],
}

impl StatusBarStats {
    pub(crate) fn compute(
        tasks: &[Task],
        releases: &[flux_core::ProjectRelease],
        today: CivilDate,
        calendar: &WorkCalendar,
    ) -> Self {
        let mut bucket_counts = [0_usize; PROGRESS_BUCKET_COUNT];
        let mut waiting = 0_usize;
        let mut delayed = 0_usize;
        for task in tasks {
            if task.is_in_backlog() {
                continue;
            }
            bucket_counts[task_progress_bucket(task).index()] += 1;
            if task.current_stage().is_some_and(|stage| {
                stage.stage_key != StageKey::Release && stage.state() == StageState::Waiting
            }) {
                waiting += 1;
            }
            if task_is_delayed(task, releases, today, calendar) {
                delayed += 1;
            }
        }
        bucket_counts[ProgressBucket::Waiting.index()] = waiting;
        bucket_counts[ProgressBucket::Delayed.index()] = delayed;
        Self { bucket_counts }
    }
}

#[allow(clippy::too_many_arguments)]
fn footer_text_button(
    id: &'static str,
    label: &'static str,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
    on_click: impl Fn(&mut WorkspaceView, &mut Window, &mut Context<'_, WorkspaceView>) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(20.0))
        .px_1p5()
        .rounded(px(4.0))
        .flex()
        .items_center()
        .whitespace_nowrap()
        .text_size(theme.font_px(10.5))
        .line_height(theme.font_px(10.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.accent_text)
        .cursor_pointer()
        .hover(move |s| s.bg(theme.surface_hover))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _event, window, cx| {
                cx.stop_propagation();
                on_click(this, window, cx);
            }),
        )
        .child(label)
}

const PROGRESS_BLOCK_PADDING_X: f32 = 6.0;
const PROGRESS_BLOCK_COMPACT_PADDING_X: f32 = 3.0;
const PROGRESS_BLOCK_CONTENT_GAP: f32 = 5.0;
const PROGRESS_BLOCK_COMPACT_GAP: f32 = 3.0;
const PROGRESS_BAR_OUTER_GAP: f32 = 4.0;
const PROGRESS_BLOCK_BORDER_X: f32 = 2.0;
const PROGRESS_BLOCK_MIN_DIGITS: usize = 2;
const PROGRESS_BLOCK_COMPACT_MIN_DIGITS: usize = 1;
const PROGRESS_SEPARATOR_WIDTH: f32 = 1.0;
const PROGRESS_SEPARATOR_MARGIN_X: f32 = 2.0;
const BOTTOM_SUMMARY_HORIZONTAL_INSET: f32 = 26.0;

const VISIBLE_PROGRESS_BUCKETS: [ProgressBucket; 8] = [
    ProgressBucket::NotStarted,
    ProgressBucket::Design,
    ProgressBucket::Dev,
    ProgressBucket::Integration,
    ProgressBucket::Test,
    ProgressBucket::Uat,
    ProgressBucket::Waiting,
    ProgressBucket::Delayed,
];

fn visible_progress_buckets() -> [ProgressBucket; 8] {
    VISIBLE_PROGRESS_BUCKETS
}

/// How much text the bottom progress bar can show for the available width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProgressBarDensity {
    /// Full stage names plus counts.
    Full,
    /// Single-character compact stage labels plus counts.
    Compact,
    /// Counts only: shown when even compact labels would be clipped.
    NumbersOnly,
}

fn progress_block_text_width(label: &str, font_px: f32) -> f32 {
    label
        .chars()
        .map(|ch| {
            if ch.is_ascii() {
                font_px * 0.65
            } else {
                font_px * 1.08
            }
        })
        .sum()
}

fn digit_count(value: usize) -> usize {
    value
        .checked_ilog10()
        .map_or(1, |digits| digits as usize + 1)
}

fn progress_block_number_width(
    counts: &[usize; PROGRESS_BUCKET_COUNT],
    theme: &Theme,
    min_digits: usize,
) -> f32 {
    let max_count = visible_progress_buckets()
        .iter()
        .map(|bucket| counts[bucket.index()])
        .max()
        .unwrap_or(0);
    let digits = digit_count(max_count).max(min_digits);
    f32_from_usize(digits) * f32::from(theme.font_px(10.5)) * 0.62
}

fn progress_block_basis(
    bucket: ProgressBucket,
    theme: &Theme,
    compact: bool,
    number_width: f32,
) -> f32 {
    let (label, padding, gap) = if compact {
        (
            bucket.compact_label(),
            PROGRESS_BLOCK_COMPACT_PADDING_X,
            PROGRESS_BLOCK_COMPACT_GAP,
        )
    } else {
        (
            bucket.label(),
            PROGRESS_BLOCK_PADDING_X,
            PROGRESS_BLOCK_CONTENT_GAP,
        )
    };
    let label_font = f32::from(theme.font_px(10.0));
    progress_block_text_width(label, label_font)
        + gap
        + number_width
        + padding * 2.0
        + PROGRESS_BLOCK_BORDER_X
}

fn progress_block_number_only_basis(number_width: f32) -> f32 {
    number_width + PROGRESS_BLOCK_COMPACT_PADDING_X * 2.0 + PROGRESS_BLOCK_BORDER_X
}

fn progress_bar_separator_width(compact: bool) -> f32 {
    if compact {
        PROGRESS_SEPARATOR_WIDTH
    } else {
        PROGRESS_SEPARATOR_WIDTH + PROGRESS_SEPARATOR_MARGIN_X * 2.0
    }
}

fn progress_bar_total_width(
    counts: &[usize; PROGRESS_BUCKET_COUNT],
    theme: &Theme,
    compact: bool,
) -> f32 {
    let outer_gap = if compact {
        PROGRESS_BAR_OUTER_GAP
    } else {
        PROGRESS_BLOCK_CONTENT_GAP
    };
    let min_digits = if compact {
        PROGRESS_BLOCK_COMPACT_MIN_DIGITS
    } else {
        PROGRESS_BLOCK_MIN_DIGITS
    };
    let number_width = progress_block_number_width(counts, theme, min_digits);
    let blocks_width: f32 = visible_progress_buckets()
        .iter()
        .map(|bucket| progress_block_basis(*bucket, theme, compact, number_width))
        .sum();
    let separator_width = progress_bar_separator_width(compact);
    // Eight blocks plus one separator produce eight flex gaps.
    blocks_width + separator_width + outer_gap * f32_from_usize(VISIBLE_PROGRESS_BUCKETS.len())
}

fn progress_bar_density(
    counts: &[usize; PROGRESS_BUCKET_COUNT],
    theme: &Theme,
    available_width: f32,
) -> ProgressBarDensity {
    if progress_bar_total_width(counts, theme, false) <= available_width + 0.5 {
        ProgressBarDensity::Full
    } else if progress_bar_total_width(counts, theme, true) <= available_width + 0.5 {
        ProgressBarDensity::Compact
    } else {
        ProgressBarDensity::NumbersOnly
    }
}

#[allow(clippy::too_many_lines)]
fn render_stage_progress_bar(
    view: &WorkspaceView,
    counts: &[usize; PROGRESS_BUCKET_COUNT],
    available_width: f32,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let active_bucket = view.filter_progress;
    let delayed_selected = view.filter_risky_only;
    let any_block_selected = active_bucket.is_some() || delayed_selected;
    let density = progress_bar_density(counts, &theme, available_width);
    let compact = density != ProgressBarDensity::Full;
    let show_labels = density != ProgressBarDensity::NumbersOnly;
    let gap = if compact {
        PROGRESS_BLOCK_COMPACT_GAP
    } else {
        PROGRESS_BLOCK_CONTENT_GAP
    };
    let padding = if compact {
        PROGRESS_BLOCK_COMPACT_PADDING_X
    } else {
        PROGRESS_BLOCK_PADDING_X
    };
    let min_digits = if compact {
        PROGRESS_BLOCK_COMPACT_MIN_DIGITS
    } else {
        PROGRESS_BLOCK_MIN_DIGITS
    };
    let outer_gap = if compact {
        PROGRESS_BAR_OUTER_GAP
    } else {
        PROGRESS_BLOCK_CONTENT_GAP
    };
    let number_width = progress_block_number_width(counts, &theme, min_digits);
    let background_alpha = if theme.is_dark { 0.18 } else { 0.10 };
    let selected_alpha = if theme.is_dark { 0.34 } else { 0.24 };
    let border_alpha = if theme.is_dark { 0.36 } else { 0.24 };
    div()
        .w_full()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(outer_gap))
        .h(px(20.0))
        .flex_shrink_0()
        .children(visible_progress_buckets().into_iter().flat_map(|bucket| {
            let separator = (bucket == ProgressBucket::Waiting).then(|| {
                div()
                    .w(px(PROGRESS_SEPARATOR_WIDTH))
                    .h(px(12.0))
                    .flex_shrink_0()
                    .bg(theme.border)
                    .when(!compact, |el| el.mx(px(PROGRESS_SEPARATOR_MARGIN_X)))
                    .into_any_element()
            });
            let count = counts[bucket.index()];
            let tint = bucket.block_tint(&theme);
            let is_selected = if bucket == ProgressBucket::Delayed {
                delayed_selected
            } else {
                active_bucket == Some(bucket)
            };
            let dimmed = any_block_selected && !is_selected;
            let zero_muted = count == 0 && !is_selected && !any_block_selected;
            let label = if compact {
                bucket.compact_label()
            } else {
                bucket.label()
            };
            let basis = if show_labels {
                progress_block_basis(bucket, &theme, compact, number_width)
            } else {
                progress_block_number_only_basis(number_width)
            };
            let pill_text_color = if dimmed || zero_muted {
                theme.text_muted
            } else {
                theme.text_primary
            };
            let number_text = div()
                .text_size(theme.font_px(10.5))
                .line_height(theme.font_px(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .font_features(tabular_nums_features())
                .text_color(pill_text_color)
                .child(count.to_string());
            let content = if show_labels {
                div()
                    .w_full()
                    .h_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(gap))
                    .px(px(padding))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(theme.font_px(10.0))
                            .line_height(theme.font_px(10.0))
                            .font_weight(if is_selected {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(pill_text_color)
                            .child(label),
                    )
                    .child(
                        div()
                            .w(px(number_width))
                            .flex_shrink_0()
                            .flex()
                            .justify_end()
                            .child(number_text),
                    )
            } else {
                div()
                    .w_full()
                    .h_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(number_text)
            };
            let block = div()
                .id(("footer-progress-block", bucket.index()))
                .flex_basis(px(basis))
                .flex_grow(1.0)
                .flex_shrink(1.0)
                .min_w_0()
                .overflow_hidden()
                .h_full()
                .rounded(px(6.0))
                .border_1()
                .border_color(if is_selected {
                    theme.accent
                } else if dimmed || zero_muted {
                    theme.border
                } else {
                    tint.opacity(border_alpha)
                })
                .hover(move |s| s.bg(theme.surface_hover))
                .bg(if (zero_muted || dimmed) && !is_selected {
                    theme.surface
                } else {
                    tint.opacity(if is_selected {
                        selected_alpha
                    } else {
                        background_alpha
                    })
                })
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _event, _window, cx| {
                        cx.stop_propagation();
                        if bucket == ProgressBucket::Delayed {
                            this.toggle_delayed_filter(cx);
                        } else {
                            this.toggle_progress_filter(bucket, cx);
                        }
                    }),
                )
                .child(content)
                .into_any_element();
            separator.into_iter().chain(std::iter::once(block))
        }))
}

fn render_selected_status(
    selected_count: usize,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap_3()
        .whitespace_nowrap()
        .child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .font_features(tabular_nums_features())
                .text_color(theme.text_secondary)
                .child(format!("已选 {selected_count} 项")),
        )
        .child(footer_text_button(
            "footer-group-selected",
            "编组",
            theme,
            cx,
            WorkspaceView::group_selected_tasks,
        ))
        .child(footer_text_button(
            "footer-clear-selection",
            "取消选择",
            theme,
            cx,
            |this, _window, cx| {
                this.clear_task_selection(cx);
                cx.notify();
            },
        ))
}

fn render_bottom_track_summary(
    view: &WorkspaceView,
    available_width: f32,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let stats = view.derived_gantt_cache.as_ref().map_or_else(
        || {
            StatusBarStats::compute(
                &view.tasks,
                &view.project_releases,
                CivilDate::today(),
                &view.calendar,
            )
        },
        |cache| cache.status_bar_stats,
    );
    let selected_count = view.selected_task_ids.len();
    let content = if selected_count >= 2 {
        render_selected_status(selected_count, theme, cx)
    } else {
        div()
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap_3()
            .whitespace_nowrap()
            .child(render_stage_progress_bar(
                view,
                &stats.bucket_counts,
                available_width,
                theme,
                cx,
            ))
    };
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap_3()
        .whitespace_nowrap()
        .text_size(theme.font_px(10.5))
        .line_height(theme.font_px(10.5))
        .child(content)
}

#[cfg(test)]
mod tests {
    use flux_core::{
        CivilDate, ProjectId, StageId, StageKey, Task, TaskId, TaskPriority, TaskStage, TaskStatus,
        unix_day_start,
    };

    use super::pipeline::stage_active_spans;

    const BASE_DAY: i64 = 20_000;

    fn day(offset: i64) -> CivilDate {
        CivilDate::from_epoch_days(BASE_DAY + offset)
    }

    fn stage(
        id: i64,
        key: StageKey,
        sort_order: i64,
        started: Option<i64>,
        completed: Option<i64>,
    ) -> TaskStage {
        TaskStage {
            id: StageId(id),
            task_id: TaskId(1),
            stage_key: key,
            sort_order,
            planned_end: None,
            ready_at: None,
            started_at: started.map(|offset| unix_day_start(day(offset))),
            completed_at: completed.map(|offset| unix_day_start(day(offset))),
            skipped: false,
            blocked: false,
            wait_reason: None,
            note: None,
            assignees: Vec::new(),
        }
    }

    fn task(stages: Vec<TaskStage>) -> Task {
        Task {
            id: TaskId(1),
            project_id: ProjectId(1),
            title: "Task".into(),
            priority: TaskPriority::P1,
            assignees: Vec::new(),
            release_id: None,
            completed_at: None,
            schedule: flux_core::TaskSchedule::Scheduled {
                start_date: day(0),
                end_date: day(10),
            },
            status: TaskStatus::InProgress,
            sort_order: 0,
            group_id: None,
            stages,
            milestones: Vec::new(),
            description: String::new(),
            links: Vec::new(),
            links_raw_corrupted: None,
        }
    }

    fn assert_span(span: Option<super::pipeline::StageActiveSpan>, start: f32, end: f32) -> bool {
        span.is_some_and(|span| {
            (span.start_day - start).abs() < 1e-4 && (span.end_day_exclusive - end).abs() < 1e-4
        })
    }

    #[test]
    fn same_day_handoff_splits_shared_day_between_stages() {
        let task = task(vec![
            stage(1, StageKey::Design, 0, Some(0), Some(2)),
            stage(2, StageKey::Dev, 1, Some(2), Some(4)),
        ]);
        let spans = stage_active_spans(&task, day(0), day(10));
        assert!(assert_span(spans[0], 0.0, 2.5));
        assert!(assert_span(spans[1], 2.5, 5.0));
    }

    #[test]
    fn next_day_handoff_keeps_whole_day_spans() {
        let task = task(vec![
            stage(1, StageKey::Design, 0, Some(0), Some(1)),
            stage(2, StageKey::Dev, 1, Some(2), Some(3)),
        ]);
        let spans = stage_active_spans(&task, day(0), day(10));
        assert!(assert_span(spans[0], 0.0, 2.0));
        assert!(assert_span(spans[1], 2.0, 4.0));
    }

    #[test]
    fn weekend_span_keeps_calendar_width_in_gantt_blocks() {
        // day(0) is Friday and day(3) is Monday: the statistic counts 2
        // workdays, while the Gantt block still covers all 4 calendar days.
        let task = task(vec![stage(1, StageKey::Design, 0, Some(0), Some(3))]);
        let spans = stage_active_spans(&task, day(0), day(3));
        assert!(assert_span(spans[0], 0.0, 4.0));
        assert_eq!(
            task.stages[0].active_workdays(
                day(3),
                &flux_core::WorkCalendar::weekday_only(),
                ProjectId(1),
            ),
            2
        );
    }

    #[test]
    fn multiple_handoffs_on_one_day_partition_the_day_evenly() {
        let task = task(vec![
            stage(1, StageKey::Design, 0, Some(0), Some(1)),
            stage(2, StageKey::Dev, 1, Some(1), Some(1)),
            stage(3, StageKey::Integration, 2, Some(1), Some(2)),
        ]);
        let spans = stage_active_spans(&task, day(0), day(10));
        assert!(assert_span(spans[0], 0.0, 4.0 / 3.0));
        assert!(assert_span(spans[1], 4.0 / 3.0, 5.0 / 3.0));
        assert!(assert_span(spans[2], 5.0 / 3.0, 3.0));
    }

    fn completed_through_uat() -> Vec<TaskStage> {
        vec![
            stage(1, StageKey::Design, 0, Some(0), Some(1)),
            stage(2, StageKey::Dev, 1, Some(1), Some(2)),
            stage(3, StageKey::Integration, 2, Some(2), Some(3)),
            stage(4, StageKey::Test, 3, Some(3), Some(4)),
            stage(5, StageKey::Uat, 4, Some(4), Some(5)),
            stage(6, StageKey::Release, 5, None, None),
        ]
    }

    #[test]
    fn release_stage_in_progress_or_waiting_is_not_counted_as_released() {
        use super::{ProgressBucket, StatusBarStats, task_progress_bucket};

        let mut waiting_stages = completed_through_uat();
        waiting_stages[5].ready_at = Some(unix_day_start(day(5)));
        let mut waiting = task(waiting_stages);
        waiting.status = TaskStatus::Uat;
        assert_eq!(task_progress_bucket(&waiting), ProgressBucket::Release);
        assert!(!ProgressBucket::Waiting.matches_task(&waiting));
        let stats = StatusBarStats::compute(
            std::slice::from_ref(&waiting),
            &[],
            day(8),
            &flux_core::WorkCalendar::weekday_only(),
        );
        assert_eq!(stats.bucket_counts[ProgressBucket::Waiting.index()], 0);

        let mut started_stages = completed_through_uat();
        started_stages[5].started_at = Some(unix_day_start(day(6)));
        let mut started = task(started_stages);
        started.status = TaskStatus::Uat;
        assert_eq!(task_progress_bucket(&started), ProgressBucket::Release);

        let mut done_stages = completed_through_uat();
        done_stages[5] = stage(6, StageKey::Release, 5, Some(6), Some(7));
        let mut done = task(done_stages);
        done.status = TaskStatus::Done;
        assert_eq!(task_progress_bucket(&done), ProgressBucket::DoneReleased);
    }

    #[test]
    fn vertical_scroll_metrics_disable_scroll_when_blank_rows_fill_viewport() {
        use super::vertical_scroll_metrics;

        // Content fits: filler rows fill the viewport, but the content height is
        // clamped to the viewport so scrolling cannot move anywhere.
        assert_eq!(vertical_scroll_metrics(160.0, 400.0, false), (6, 400.0));
        assert_eq!(vertical_scroll_metrics(400.0, 400.0, false), (0, 400.0));
        assert_eq!(vertical_scroll_metrics(160.0, 400.0, true), (0, 400.0));

        // Overflowing content keeps scrolling without extra trailing blank rows (UX-5).
        assert_eq!(vertical_scroll_metrics(440.0, 400.0, false), (0, 440.0));
        assert_eq!(vertical_scroll_metrics(440.0, 400.0, true), (0, 440.0));
    }

    #[test]
    fn progress_bar_switches_to_compact_layout_when_narrow() {
        use super::{
            PROGRESS_BUCKET_COUNT, ProgressBarDensity, ProgressBucket, progress_bar_density,
            progress_bar_total_width, visible_progress_buckets,
        };

        let theme = crate::Theme::light();
        let visible = visible_progress_buckets();
        assert!(visible.contains(&ProgressBucket::Design));
        assert!(visible.contains(&ProgressBucket::Dev));
        assert!(!visible.contains(&ProgressBucket::DoneReleased));
        let mut counts = [0_usize; PROGRESS_BUCKET_COUNT];
        counts[ProgressBucket::Dev.index()] = 2;
        counts[ProgressBucket::Design.index()] = 12;
        let full = progress_bar_total_width(&counts, &theme, false);
        let compact = progress_bar_total_width(&counts, &theme, true);
        assert!(full > compact);
        assert_eq!(
            progress_bar_density(&counts, &theme, full + 1.0),
            ProgressBarDensity::Full
        );
        assert_eq!(
            progress_bar_density(&counts, &theme, full - 1.0),
            ProgressBarDensity::Compact
        );
        assert_eq!(
            progress_bar_density(&counts, &theme, compact - 1.0),
            ProgressBarDensity::NumbersOnly
        );
        assert!(compact < full && compact <= 340.0);
        counts[ProgressBucket::Dev.index()] = 123;
        assert!(progress_bar_total_width(&counts, &theme, false) > full);
    }

    #[test]
    fn digit_count_handles_zero_and_powers_of_ten() {
        use super::digit_count;

        assert_eq!(digit_count(0), 1);
        assert_eq!(digit_count(9), 1);
        assert_eq!(digit_count(10), 2);
        assert_eq!(digit_count(999), 3);
        assert_eq!(digit_count(1000), 4);
    }

    #[test]
    fn progress_blocks_follow_requested_order() {
        use super::{ProgressBucket, visible_progress_buckets};

        let labels: Vec<&str> = visible_progress_buckets()
            .iter()
            .map(|bucket| bucket.label())
            .collect();
        assert_eq!(
            labels,
            vec![
                "未开始",
                "设计",
                "开发",
                "联调",
                "测试",
                "UAT",
                "等待",
                "延期"
            ]
        );
        assert!(!visible_progress_buckets().contains(&ProgressBucket::DoneReleased));
    }

    #[test]
    fn status_bar_stats_adds_delayed_overlay_bucket() {
        use super::{PROGRESS_BUCKET_COUNT, ProgressBucket, StatusBarStats};

        let mut delayed = task(Vec::new());
        delayed.status = TaskStatus::InProgress;
        delayed.schedule = flux_core::TaskSchedule::Scheduled {
            start_date: day(0),
            end_date: day(10),
        };
        delayed.release_id = Some(flux_core::ProjectReleaseId(1));
        let releases = vec![flux_core::ProjectRelease {
            id: flux_core::ProjectReleaseId(1),
            project_id: ProjectId(1),
            version: "v1.0".into(),
            release_date: Some(day(5)),
            released: false,
            notes: String::new(),
            links: Vec::new(),
            links_raw_corrupted: None,
        }];
        let stats = StatusBarStats::compute(
            &[delayed],
            &releases,
            day(0),
            &flux_core::WorkCalendar::weekday_only(),
        );
        assert_eq!(stats.bucket_counts.len(), PROGRESS_BUCKET_COUNT);
        assert_eq!(stats.bucket_counts[ProgressBucket::Delayed.index()], 1);
        assert_eq!(stats.bucket_counts[ProgressBucket::Dev.index()], 1);
    }

    #[test]
    fn delayed_covers_overdue_stage_and_past_end_date() -> Result<(), &'static str> {
        use super::{task_delay_info, task_is_delayed};

        let calendar = flux_core::WorkCalendar::weekday_only();
        let today = day(5);

        let mut past_end = task(Vec::new());
        past_end.status = TaskStatus::InProgress;
        past_end.schedule = flux_core::TaskSchedule::Scheduled {
            start_date: day(0),
            end_date: day(4),
        };
        assert!(task_is_delayed(&past_end, &[], today, &calendar));
        let info = task_delay_info(&past_end, &[], today, &calendar).ok_or("past_end delayed")?;
        assert_eq!(info.past_end_days, Some(1));
        assert!(!info.launch_at_risk);
        assert_eq!(info.overdue_stages.len(), 0);
        assert_eq!(info.headline_days(), Some(1));
        assert_eq!(info.tooltip_summary(), "已过计划结束日 1 天");

        let mut done_past_end = past_end.clone();
        done_past_end.status = TaskStatus::Done;
        assert!(task_delay_info(&done_past_end, &[], today, &calendar).is_none());

        let mut overdue_stage = stage(1, StageKey::Design, 0, None, None);
        overdue_stage.planned_end = Some(day(1));
        let mut stage_task = task(vec![overdue_stage]);
        stage_task.schedule = flux_core::TaskSchedule::Scheduled {
            start_date: day(0),
            end_date: day(20),
        };
        assert!(task_is_delayed(&stage_task, &[], today, &calendar));
        let stage_info =
            task_delay_info(&stage_task, &[], today, &calendar).ok_or("overdue stage delayed")?;
        assert_eq!(stage_info.past_end_days, None);
        assert_eq!(stage_info.overdue_stages.len(), 1);
        assert_eq!(stage_info.overdue_stages[0].1, StageKey::Design);
        assert!(stage_info.headline_days().is_some_and(|d| d > 0));

        let mut healthy = task(Vec::new());
        healthy.status = TaskStatus::InProgress;
        healthy.schedule = flux_core::TaskSchedule::Scheduled {
            start_date: day(0),
            end_date: day(20),
        };
        assert!(!task_is_delayed(&healthy, &[], today, &calendar));
        assert!(task_delay_info(&healthy, &[], today, &calendar).is_none());
        Ok(())
    }

    #[test]
    fn status_bar_stats_keeps_waiting_tasks_in_their_stage_bucket() {
        use super::{PROGRESS_BUCKET_COUNT, ProgressBucket, StatusBarStats};

        let mut design = stage(1, StageKey::Design, 0, Some(0), Some(1));
        design.task_id = TaskId(1);
        let mut dev = stage(2, StageKey::Dev, 1, None, None);
        dev.task_id = TaskId(1);
        dev.ready_at = Some(unix_day_start(day(1)));
        let mut task = task(vec![design, dev]);
        task.status = TaskStatus::InProgress;
        task.release_id = Some(flux_core::ProjectReleaseId(1));
        task.schedule = flux_core::TaskSchedule::Scheduled {
            start_date: day(0),
            end_date: day(20),
        };
        let stats = StatusBarStats::compute(
            &[task],
            &[],
            day(2),
            &flux_core::WorkCalendar::weekday_only(),
        );
        assert_eq!(stats.bucket_counts.len(), PROGRESS_BUCKET_COUNT);
        assert_eq!(stats.bucket_counts[ProgressBucket::Dev.index()], 1);
        assert_eq!(stats.bucket_counts[ProgressBucket::Waiting.index()], 1);
    }

    fn make_release(
        id: i64,
        version: &str,
        release_date: Option<CivilDate>,
        released: bool,
    ) -> flux_core::ProjectRelease {
        flux_core::ProjectRelease {
            id: flux_core::ProjectReleaseId(id),
            project_id: flux_core::ProjectId(1),
            version: version.into(),
            release_date,
            released,
            notes: String::new(),
            links: Vec::new(),
            links_raw_corrupted: None,
        }
    }

    #[test]
    fn ready_to_ship_with_future_milestone_is_not_delayed() {
        use super::{PROGRESS_BUCKET_COUNT, ProgressBucket, StatusBarStats, task_delay_info};

        let calendar = flux_core::WorkCalendar::weekday_only();
        let uat_done_day = day(5);
        let today = day(6);
        let future_release = make_release(1, "1.0.4", Some(day(13)), false);

        let mut stages = completed_through_uat();
        stages[5].ready_at = Some(unix_day_start(uat_done_day));
        let mut ready_task = task(stages);
        ready_task.status = TaskStatus::Uat;
        ready_task.release_id = Some(future_release.id);
        ready_task.schedule = flux_core::TaskSchedule::Scheduled {
            start_date: day(0),
            end_date: uat_done_day,
        };

        assert_eq!(
            ready_task.lifecycle(),
            flux_core::TaskLifecycle::ReadyToShip
        );
        assert!(
            task_delay_info(
                &ready_task,
                std::slice::from_ref(&future_release),
                today,
                &calendar,
            )
            .is_none()
        );
        let stats = StatusBarStats::compute(
            std::slice::from_ref(&ready_task),
            std::slice::from_ref(&future_release),
            today,
            &calendar,
        );
        assert_eq!(stats.bucket_counts.len(), PROGRESS_BUCKET_COUNT);
        assert_eq!(stats.bucket_counts[ProgressBucket::Delayed.index()], 0);
    }

    #[test]
    fn ready_to_ship_with_past_unreleased_milestone_is_delayed() -> Result<(), &'static str> {
        use super::task_delay_info;

        let calendar = flux_core::WorkCalendar::weekday_only();
        let uat_done_day = day(5);
        let today = day(6);
        let past_release = make_release(2, "1.0.3", Some(day(4)), false);

        let mut stages = completed_through_uat();
        stages[5].ready_at = Some(unix_day_start(uat_done_day));
        let mut ready_task = task(stages);
        ready_task.status = TaskStatus::Uat;
        ready_task.release_id = Some(past_release.id);
        ready_task.schedule = flux_core::TaskSchedule::Scheduled {
            start_date: day(0),
            end_date: uat_done_day,
        };

        let info = task_delay_info(
            &ready_task,
            std::slice::from_ref(&past_release),
            today,
            &calendar,
        )
        .ok_or("expected overdue unreleased milestone delay")?;
        assert_eq!(info.past_end_days, None);
        assert!(info.launch_at_risk);
        assert!(info.ready_to_ship_milestone_overdue);
        assert_eq!(info.release_overdue_days, Some(2));
        assert_eq!(info.overdue_stages.len(), 0);
        assert_eq!(info.headline_days(), Some(2));
        assert_eq!(info.tooltip_summary(), "所属里程碑已逾期 2 天尚未发布");
        Ok(())
    }

    #[test]
    fn ready_to_ship_without_milestone_is_not_delayed() {
        use super::task_delay_info;

        let calendar = flux_core::WorkCalendar::weekday_only();
        let uat_done_day = day(5);
        let today = day(10);

        let mut stages = completed_through_uat();
        stages[5].ready_at = Some(unix_day_start(uat_done_day));
        let mut ready_task = task(stages);
        ready_task.status = TaskStatus::Uat;
        ready_task.release_id = None;
        ready_task.schedule = flux_core::TaskSchedule::Scheduled {
            start_date: day(0),
            end_date: uat_done_day,
        };

        assert_eq!(
            ready_task.lifecycle(),
            flux_core::TaskLifecycle::ReadyToShip
        );
        assert!(task_delay_info(&ready_task, &[], today, &calendar).is_none());
    }
}
