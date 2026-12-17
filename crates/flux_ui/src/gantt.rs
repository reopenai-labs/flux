use crate::Theme;
use crate::workspace::{DraggedGroup, DraggedTask, WorkspaceView};
use flux_core::{
    CivilDate, DayKind, Project, ProjectId, StageKey, StageState, Task, TaskId, TaskStatus,
    WorkScope,
};
use gpui::{
    BoxShadow, Context, Div, FontWeight, Hsla, MouseButton, SharedString, Stateful, Window,
    WindowControlArea, canvas, div, img, point, prelude::*, px, rgb, svg,
};
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

mod date_picker;
mod dialogs;
mod hover_card;
pub(crate) use hover_card::HoverCardView;
mod layout;
mod menus;
mod pipeline;
mod stage_popover;
mod table;
mod timeline;
pub(crate) use dialogs::render_confirm_dialog;
use dialogs::{
    render_duplicate_task_dialog, render_stage_editor, render_stage_wait_editor,
    render_status_banner,
};
use layout::{
    CALENDAR_TRACK_HEIGHT, GanttBodyProps, H_SCROLLBAR_HEIGHT, ProjectReleaseMilestone, ROW_HEIGHT,
    TimelineRenderCtx, VisualBlock, blocks_total_height, build_project_release_summary,
    build_visual_blocks, compute_visible_block_range, compute_visible_day_range, f32_from_usize,
    header_height_with_track,
};
use menus::{
    render_date_cell_menu, render_filter_popover, render_group_context_menu,
    render_header_context_menu, render_task_context_menu,
};
use table::{
    render_blank_table_row, render_table_group_box, render_table_header_row,
    render_table_horizontal_scrollbar, render_task_table_row,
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
    let Some(gantt_cache) = view.derived_gantt_cache.as_ref() else {
        return div();
    };
    let timeline_start = gantt_cache.timeline_start;
    let total_days = gantt_cache.total_days;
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
    let (day_kinds, calendar_spans) = match view.calendar_render_cache.as_ref() {
        Some(cache) => (cache.day_kinds.as_slice(), cache.spans.as_slice()),
        None => (&[][..], &[][..]),
    };

    let is_fullscreen = window.is_fullscreen();
    let window_width: f32 = window.viewport_size().width.into();
    let window_height: f32 = window.viewport_size().height.into();
    let reserve_traffic_lights = !view.sidebar_visible && !is_fullscreen;
    let toolbar_width = if view.sidebar_visible {
        (window_width - view.sidebar_width).max(320.0)
    } else {
        (window_width - if reserve_traffic_lights { 64.0 } else { 0.0 }).max(320.0)
    };
    let visible_tasks: Vec<&Task> = gantt_cache
        .visible_task_indices
        .iter()
        .filter_map(|&index| view.tasks.get(index))
        .collect();
    let visible_count = visible_tasks.len();
    let timeline_ctx = TimelineRenderCtx {
        view,
        timeline_start,
        total_days,
        day_width,
        today,
        theme,
        task_overrides: &gantt_cache.task_override_indices,
        calendar_overrides: &view.calendar_overrides,
    };
    let body_props = GanttBodyProps {
        window_height,
        visible_tasks: &visible_tasks,
        day_kinds,
        calendar_spans,
        gantt_width: toolbar_width,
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
            toolbar_width,
            reserve_traffic_lights,
            visible_count,
            theme,
            cx,
        ))
        .when_some(view.status_message.clone(), |el, msg| {
            el.child(render_status_banner(msg, theme, cx))
        })
        .child(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .child(render_gantt_body(&timeline_ctx, &body_props, cx)),
        )
        .when_some(view.context_menu().copied(), |el, menu| {
            el.child(render_task_context_menu(view, menu, theme, cx))
        })
        .when_some(view.group_context_menu().copied(), |el, menu| {
            el.child(render_group_context_menu(view, menu, theme, cx))
        })
        .when_some(view.header_context_menu().copied(), |el, menu| {
            el.child(render_header_context_menu(menu, theme, cx))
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
}

#[allow(clippy::too_many_lines)]
fn render_gantt_toolbar(
    view: &WorkspaceView,
    project: &Project,
    toolbar_width: f32,
    reserve_traffic_lights: bool,
    visible_count: usize,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let project_color: Hsla = rgb(project.color_hex).into();
    let project_name: SharedString = project.name.clone().into();
    let project_desc: SharedString = project.description.clone().into();
    let total_count = view.tasks.len();
    let count_label = if visible_count == total_count {
        format!("{total_count} 个任务")
    } else {
        format!("{visible_count}/{total_count} 个任务")
    };
    let release_summary = build_project_release_summary(project);
    let filters_active = view.filters_active();
    let show_legend = toolbar_width >= 760.0;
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
                            .rounded(px(7.0))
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
                                    .size(px(15.0))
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
                                                .px_2()
                                                .py_0p5()
                                                .rounded(px(5.0))
                                                .flex_shrink_0()
                                                .bg(theme.surface_selected)
                                                .text_size(theme.font_px(11.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(theme.accent_text)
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
                            cx.listener(|this, event: &gpui::MouseDownEvent, _window, cx| {
                                cx.stop_propagation();
                                let pos =
                                    point(event.position.x - px(36.0), event.position.y + px(16.0));
                                this.toggle_filter_menu(pos, cx);
                            }),
                        )
                        .child("筛选 ▾"),
                )
                .when(show_legend, |el| {
                    el.child(
                        div()
                            .w(px(1.0))
                            .h(px(14.0))
                            .mx_1()
                            .flex_shrink_0()
                            .bg(theme.border),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .pl_0p5()
                            .text_size(theme.font_px(11.5))
                            .text_color(theme.text_secondary)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .w(px(3.0))
                                            .h(px(12.0))
                                            .rounded_full()
                                            .bg(theme.success),
                                    )
                                    .child("上线"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .w(px(3.0))
                                            .h(px(12.0))
                                            .rounded_full()
                                            .bg(theme.danger),
                                    )
                                    .child("风险"),
                            ),
                    )
                }),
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
    let visible_count = visible_tasks.len();
    let visual_blocks = build_visual_blocks(visible_tasks, &view.task_groups);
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
    let filters_active = view.filters_active();
    let release_milestone = view.selected_project().and_then(|project| {
        let date = project.next_release_date?;
        let ver = project.next_version.trim();
        let label: SharedString = if ver.is_empty() {
            "◆ 预计发布".into()
        } else {
            format!("◆ {ver} 发布").into()
        };
        Some(ProjectReleaseMilestone { date, label })
    });
    let has_release_track = release_milestone.is_some();
    let header_h = header_height_with_track(has_release_track);
    let content_height = blocks_total_height(&visual_blocks, 0);
    let status_banner_h = if view.status_message.is_some() {
        34.0
    } else {
        0.0
    };
    let bottom_chrome_h = H_SCROLLBAR_HEIGHT + CALENDAR_TRACK_HEIGHT;
    let available_body_h =
        (window_height - 52.0 - status_banner_h - header_h - bottom_chrome_h).max(0.0);
    let blank_rows = if filters_active {
        0
    } else {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let fit = ((available_body_h - content_height).max(0.0) / ROW_HEIGHT).ceil() as usize;
        if fit == 0 { 4 } else { fit }
    };
    let rows_height = blocks_total_height(&visual_blocks, blank_rows);

    let mut widths = view.col_widths;
    let visible = view.col_visible;
    let base_total_cols_width = view.total_table_columns_width();
    let pane_width = view.table_pane_width;
    let total_cols_width = if pane_width > base_total_cols_width {
        if let Some(last_col) = view.col_order.into_iter().rev().find(|&idx| visible[idx]) {
            widths[last_col] += pane_width - base_total_cols_width;
        }
        pane_width
    } else {
        base_total_cols_width
    };
    let max_table_h_scroll = (total_cols_width - pane_width).max(0.0);
    let has_table_h_overflow = max_table_h_scroll > 1.0;
    let table_header_scroll_left =
        f32::from(view.table_h_scroll.offset().x).clamp(-max_table_h_scroll, 0.0);

    let max_timeline_scroll = f32::from(view.timeline_h_scroll.max_offset().x).max(0.0);
    let timeline_scroll_left =
        f32::from(view.timeline_h_scroll.offset().x).clamp(-max_timeline_scroll, 0.0);
    let timeline_viewport_width =
        (gantt_width - if view.calendar_only { 0.0 } else { pane_width }).max(day_width);
    let visible_days = compute_visible_day_range(
        total_days,
        day_width,
        timeline_scroll_left,
        timeline_viewport_width,
    );
    let timeline_left_offset = if view.calendar_only { 0.0 } else { pane_width };
    let scroll_y = (-f32::from(view.task_v_scroll.offset().y)).max(0.0);
    let visible_blocks = compute_visible_block_range(
        &visual_blocks,
        content_height,
        scroll_y,
        available_body_h.max(ROW_HEIGHT),
    );
    let visible_block_slice = &visual_blocks[visible_blocks.start..visible_blocks.end];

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
                                    visible_days,
                                    release_milestone.as_ref(),
                                    day_kinds,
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
                                            release_milestone.as_ref().map(|m| m.date),
                                            day_kinds,
                                        )),
                                ),
                        ),
                )
                .child(
                    div()
                        .id("gantt-body-v-scroll")
                        .relative()
                        .size_full()
                        .overflow_y_scroll()
                        .restrict_scroll_to_axis()
                        .track_scroll(&view.task_v_scroll)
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
                                                    .children(visible_block_slice.iter().map(|block| {
                                                        match block {
                                                            VisualBlock::Solo(task) => {
                                                                render_task_table_row(
                                                                    view,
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
                                                                render_table_group_box(
                                                                    view,
                                                                    group,
                                                                    tasks,
                                                                    widths,
                                                                    visible,
                                                                    multi_drag_payload.as_ref(),
                                                                    theme,
                                                                    cx,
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
                                                            origin_cell
                                                                .set(f32::from(bounds.origin.x));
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
                                                .children(visible_block_slice.iter().map(|block| {
                                                    match block {
                                                        VisualBlock::Solo(task) => {
                                                            render_timeline_row(ctx, task, cx)
                                                                .into_any_element()
                                                        }
                                                        VisualBlock::Group { group, tasks } => {
                                                            render_timeline_group_box(
                                                                ctx, group, tasks, cx,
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
                                    visible_count,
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
                                    visible_count,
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
            el.child(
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
                    .top(px(header_h))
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
}

fn tabular_nums_features() -> gpui::FontFeatures {
    gpui::FontFeatures(Arc::new(vec![("tnum".to_string(), 1)]))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProgressBucket {
    DoneReleased,
    Uat,
    Test,
    Integration,
    Dev,
    Design,
    NotStarted,
}

const PROGRESS_BUCKET_COUNT: usize = 7;

impl ProgressBucket {
    const ALL: [Self; PROGRESS_BUCKET_COUNT] = [
        Self::DoneReleased,
        Self::Uat,
        Self::Test,
        Self::Integration,
        Self::Dev,
        Self::Design,
        Self::NotStarted,
    ];

    const fn index(self) -> usize {
        match self {
            Self::DoneReleased => 0,
            Self::Uat => 1,
            Self::Test => 2,
            Self::Integration => 3,
            Self::Dev => 4,
            Self::Design => 5,
            Self::NotStarted => 6,
        }
    }

    fn color(self, theme: &Theme) -> Hsla {
        match self {
            Self::DoneReleased => theme.success,
            Self::Uat => theme.stage_pair(StageKey::Uat).fill,
            Self::Test => theme.stage_pair(StageKey::Test).fill,
            Self::Integration => theme.stage_pair(StageKey::Integration).fill,
            Self::Dev => theme.stage_pair(StageKey::Dev).fill,
            Self::Design => theme.stage_pair(StageKey::Design).fill,
            Self::NotStarted => theme.stage_pair(StageKey::Design).fill.opacity(0.35),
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
    match task.current_stage().map(|stage| stage.stage_key) {
        Some(StageKey::Release) | None => ProgressBucket::DoneReleased,
        Some(StageKey::Uat) => ProgressBucket::Uat,
        Some(StageKey::Test) => ProgressBucket::Test,
        Some(StageKey::Integration) => ProgressBucket::Integration,
        Some(StageKey::Dev) => ProgressBucket::Dev,
        Some(StageKey::Design) => ProgressBucket::Design,
    }
}

struct StatusBarStats {
    total_tasks: usize,
    visible_count: usize,
    in_progress: usize,
    waiting: usize,
    risky_count: usize,
    bucket_counts: [usize; PROGRESS_BUCKET_COUNT],
}

impl StatusBarStats {
    fn compute(view: &WorkspaceView, visible_count: usize) -> Self {
        let mut bucket_counts = [0_usize; PROGRESS_BUCKET_COUNT];
        let mut in_progress = 0_usize;
        let mut waiting = 0_usize;
        let mut risky_count = 0_usize;
        for task in &view.tasks {
            bucket_counts[task_progress_bucket(task).index()] += 1;
            if task.is_launch_at_risk() {
                risky_count += 1;
            }
            match task.current_stage().map(flux_core::TaskStage::state) {
                Some(StageState::InProgress) => in_progress += 1,
                Some(StageState::Waiting) => waiting += 1,
                Some(StageState::NotStarted | StageState::Done | StageState::Skipped) | None => {}
            }
        }
        Self {
            total_tasks: view.tasks.len(),
            visible_count,
            in_progress,
            waiting,
            risky_count,
            bucket_counts,
        }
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

fn footer_risk_capsule(
    risky_count: usize,
    active: bool,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Stateful<Div> {
    div()
        .id("footer-risk-filter")
        .h(px(18.0))
        .px_1p5()
        .rounded(px(4.0))
        .bg(theme.danger.opacity(0.12))
        .when(active, |el| {
            el.border_1().border_color(theme.danger.opacity(0.45))
        })
        .flex()
        .items_center()
        .whitespace_nowrap()
        .text_size(theme.font_px(10.5))
        .line_height(theme.font_px(10.5))
        .font_weight(FontWeight::MEDIUM)
        .font_features(tabular_nums_features())
        .text_color(theme.danger)
        .cursor_pointer()
        .hover(move |s| s.bg(theme.danger.opacity(0.18)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _event, _window, cx| {
                cx.stop_propagation();
                this.filter_risky_only = !this.filter_risky_only;
                this.bump_filter_version();
                cx.notify();
            }),
        )
        .child(format!("风险 {risky_count}"))
}

fn render_stage_progress_bar(counts: &[usize; PROGRESS_BUCKET_COUNT], theme: Theme) -> Div {
    div()
        .w(px(56.0))
        .h(px(4.0))
        .rounded_full()
        .overflow_hidden()
        .bg(theme.grid_line.opacity(0.65))
        .flex()
        .items_center()
        .gap(px(1.0))
        .flex_shrink_0()
        .children(ProgressBucket::ALL.into_iter().filter_map(|bucket| {
            let count = counts[bucket.index()];
            if count == 0 {
                return None;
            }
            Some(
                div()
                    .h_full()
                    .flex_basis(px(0.0))
                    .flex_grow(f32_from_usize(count))
                    .bg(bucket.color(&theme)),
            )
        }))
}

fn render_completion_summary(done: usize, total: usize, theme: Theme) -> Div {
    div()
        .flex()
        .items_center()
        .whitespace_nowrap()
        .child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .font_features(tabular_nums_features())
                .text_color(theme.text_secondary)
                .child(done.to_string()),
        )
        .child(
            div()
                .font_features(tabular_nums_features())
                .text_color(theme.text_muted)
                .child(format!("/{total} 已上线")),
        )
}

fn render_active_status_item(color: Hsla, text: &'static str, value: usize, theme: Theme) -> Div {
    div()
        .flex()
        .items_center()
        .gap_1()
        .whitespace_nowrap()
        .child(div().size(px(4.0)).rounded_full().bg(color))
        .child(div().text_color(theme.text_muted).child(text))
        .child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .font_features(tabular_nums_features())
                .text_color(theme.text_secondary)
                .child(value.to_string()),
        )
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
                this.clear_task_selection();
                cx.notify();
            },
        ))
}

fn render_filtered_status(
    view: &WorkspaceView,
    stats: &StatusBarStats,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let mut row = div()
        .flex()
        .items_center()
        .gap_3()
        .whitespace_nowrap()
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .whitespace_nowrap()
                .child(div().text_color(theme.text_muted).child("匹配"))
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .font_features(tabular_nums_features())
                        .text_color(theme.text_secondary)
                        .child(stats.visible_count.to_string()),
                )
                .child(div().text_color(theme.text_muted).child("/"))
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .font_features(tabular_nums_features())
                        .text_color(theme.text_secondary)
                        .child(stats.total_tasks.to_string()),
                ),
        )
        .child(footer_text_button(
            "footer-clear-filters",
            "清除筛选",
            theme,
            cx,
            |this, _window, cx| this.clear_task_filters(cx),
        ));
    if stats.risky_count > 0 {
        row = row.child(footer_risk_capsule(
            stats.risky_count,
            view.filter_risky_only,
            theme,
            cx,
        ));
    }
    row
}

fn render_regular_status(
    view: &WorkspaceView,
    stats: &StatusBarStats,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let done = stats.bucket_counts[ProgressBucket::DoneReleased.index()];
    let mut row = div()
        .flex()
        .items_center()
        .gap_3()
        .whitespace_nowrap()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .whitespace_nowrap()
                .child(render_stage_progress_bar(&stats.bucket_counts, theme))
                .child(render_completion_summary(done, stats.total_tasks, theme)),
        );
    if stats.in_progress > 0 {
        row = row.child(render_active_status_item(
            theme.accent.opacity(0.75),
            "进行中",
            stats.in_progress,
            theme,
        ));
    }
    if stats.waiting > 0 {
        row = row.child(render_active_status_item(
            theme.warning.text.opacity(0.75),
            "等待",
            stats.waiting,
            theme,
        ));
    }
    if stats.risky_count > 0 {
        row = row.child(footer_risk_capsule(
            stats.risky_count,
            view.filter_risky_only,
            theme,
            cx,
        ));
    }
    row
}

fn render_bottom_track_summary(
    view: &WorkspaceView,
    visible_count: usize,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let stats = StatusBarStats::compute(view, visible_count);
    let selected_count = view.selected_task_ids.len();
    let filtered = view.filters_active() && stats.visible_count != stats.total_tasks;
    let content = if selected_count >= 2 {
        render_selected_status(selected_count, theme, cx)
    } else if filtered {
        render_filtered_status(view, &stats, theme, cx)
    } else {
        render_regular_status(view, &stats, theme, cx)
    };
    div()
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
            remarks: Vec::new(),
            expected_launch_date: None,
            start_date: day(0),
            end_date: day(10),
            status: TaskStatus::InProgress,
            sort_order: 0,
            group_id: None,
            stages,
            milestones: Vec::new(),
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
}
