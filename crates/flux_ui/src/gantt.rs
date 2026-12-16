use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use flux_core::{
    CalendarSpan, CalendarSpanKind, DayKind, ExpectedDeliveryStatus, GROUP_COLORS, GanttTask,
    OverrideEffect, Project, ProjectId, SimpleDate, StageKey, StageState, TaskGroup, TaskId,
    TaskPriority, WorkCalendar, WorkScope, format_assignees,
};
use gpui::{
    BoxShadow, Context, Div, FontWeight, Hsla, IntoElement, MouseButton, Render, SharedString,
    Stateful, Window, WindowControlArea, anchored, canvas, deferred, div, img, point, prelude::*,
    px, rgb, svg,
};

use crate::Theme;
use crate::workspace::{
    ActiveDatePicker, ActiveDropdown, BarDragMode, CellEditTarget, ColumnHeaderContextMenu,
    ConfirmDialog, DateCellMenu, DateField, DraggedColumn, DraggedGroup, DraggedTask, DropdownKind,
    DuplicateTaskPrompt, EditableField, GroupContextMenu, StageAdjustPrompt, StageEditState,
    StageEditorDateField, StageWaitEditState, TaskContextMenu, WaitReasonPrompt, WorkspaceView,
};

const HEADER_HEIGHT: f32 = 46.0;
const ROW_HEIGHT: f32 = 40.0;
const GROUP_HEADER_HEIGHT: f32 = 28.0;
const GROUP_MARGIN_Y: f32 = 5.0;
const GROUP_BOTTOM_PAD: f32 = 0.0;
const MILESTONE_TRACK_HEIGHT: f32 = 20.0;
/// Fixed height of the always-visible footer calendar track.
const CALENDAR_TRACK_HEIGHT: f32 = 20.0;

fn header_height_with_track(has_track: bool) -> f32 {
    HEADER_HEIGHT
        + if has_track {
            MILESTONE_TRACK_HEIGHT
        } else {
            0.0
        }
}
/// Horizontal padding between the date range edges and the outer capsule.
const GANTT_BAR_PADDING_X: f32 = 5.0;
/// Inner inset for every pipeline segment; adjacent segments keep a 2px gap.
const SEGMENT_INSET_X: f32 = 1.0;
/// Days within which an uncompleted expected delivery date is considered near due.
const EXPECTED_NEAR_DAYS: i64 = 3;

#[derive(Clone)]
struct ProjectReleaseMilestone {
    date: SimpleDate,
    label: SharedString,
}

const COLUMN_HEADERS: [&str; 8] = [
    "任务名称",
    "优先级",
    "负责人",
    "当前阶段",
    "预计上线",
    "开始日期",
    "结束日期",
    "备注",
];

const WEEKDAY_LABELS: [&str; 7] = ["一", "二", "三", "四", "五", "六", "日"];

struct DragTaskPreview {
    title: SharedString,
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

struct DragGroupPreview {
    name: SharedString,
    color_hex: u32,
}

impl Render for DragGroupPreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let accent: Hsla = rgb(self.color_hex).into();
        let label: SharedString = if self.name.trim().is_empty() {
            "未命名需求组".into()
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

struct DragColumnPreview {
    label: SharedString,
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

enum VisualBlock<'a> {
    Solo(&'a GanttTask),
    Group {
        group: &'a TaskGroup,
        tasks: Vec<&'a GanttTask>,
    },
}

fn build_visual_blocks<'a>(
    tasks: &[&'a GanttTask],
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

fn group_box_height(task_count: usize) -> f32 {
    GROUP_HEADER_HEIGHT + f32_from_usize(task_count) * ROW_HEIGHT + GROUP_BOTTOM_PAD
}

fn blocks_total_height(blocks: &[VisualBlock<'_>], blank_rows: usize) -> f32 {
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

/// Renders the right-hand Excel-like spreadsheet and Gantt chart workspace.
pub(crate) fn render_gantt(
    view: &WorkspaceView,
    window: &mut Window,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let theme = *cx.global::<Theme>();

    let Some(project) = view.active_project() else {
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

    let project_color: Hsla = rgb(project.color_hex).into();
    let (timeline_start, total_days) = view.compute_timeline_window();
    let day_width = view.day_width();

    let is_fullscreen = window.is_fullscreen();
    let window_width: f32 = window.viewport_size().width.into();
    let window_height: f32 = window.viewport_size().height.into();
    let reserve_traffic_lights = !view.sidebar_visible && !is_fullscreen;
    let toolbar_width = if view.sidebar_visible {
        (window_width - view.sidebar_width).max(320.0)
    } else {
        (window_width - if reserve_traffic_lights { 64.0 } else { 0.0 }).max(320.0)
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
            project,
            project_color,
            toolbar_width,
            reserve_traffic_lights,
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
                .child(render_gantt_body(
                    view,
                    timeline_start,
                    total_days,
                    day_width,
                    window_height,
                    theme,
                    cx,
                )),
        )
        .when_some(view.context_menu, |el, menu| {
            el.child(render_task_context_menu(view, menu, theme, window, cx))
        })
        .when_some(view.group_context_menu, |el, menu| {
            el.child(render_group_context_menu(view, menu, theme, cx))
        })
        .when_some(view.header_context_menu, |el, menu| {
            el.child(render_header_context_menu(menu, theme, cx))
        })
        .when_some(view.filter_menu_open, |el, pos| {
            el.child(render_filter_popover(view, pos, theme, cx))
        })
        .when_some(view.duplicate_prompt.as_ref(), |el, prompt| {
            el.child(render_duplicate_task_dialog(prompt, theme, cx))
        })
        .when_some(view.stage_editor.as_ref(), |el, editor| {
            let project_id = view.selected_project_id.unwrap_or(ProjectId(0));
            el.child(render_stage_editor(
                editor,
                &view.calendar,
                project_id,
                theme,
                cx,
            ))
        })
        .when_some(view.stage_wait_editor.as_ref(), |el, editor| {
            el.child(render_stage_wait_editor(editor, theme, cx))
        })
        .when_some(view.wait_reason_prompt.as_ref(), |el, prompt| {
            el.child(render_wait_reason_prompt(view, prompt, theme, cx))
        })
        .when_some(view.stage_adjust_prompt.as_ref(), |el, prompt| {
            el.child(render_stage_adjust_prompt(view, prompt, theme, cx))
        })
        .when_some(view.date_cell_menu, |el, menu| {
            el.child(render_date_cell_menu(view, menu, theme, cx))
        })
        .when_some(
            view.hovered_timeline_task.and_then(|hovered_id| {
                if timeline_hover_busy(view) {
                    return None;
                }
                view.tasks.iter().find(|t| t.id == hovered_id)
            }),
            |el, task| {
                let hovered_stage = view
                    .hovered_stage
                    .and_then(|(task_id, stage_id)| (task_id == task.id).then_some(stage_id));
                let hovered_wait = view
                    .hovered_wait_stage
                    .and_then(|(task_id, stage_id)| (task_id == task.id).then_some(stage_id));
                let hovered_expected = view
                    .hovered_expected_stage
                    .and_then(|(task_id, stage_id)| (task_id == task.id).then_some(stage_id));
                let hovered_date = timeline_date_at_x(
                    view.timeline_origin_x.get(),
                    f32::from(view.hover_anchor.x),
                    timeline_start,
                    day_width,
                );
                el.child(render_timeline_hover_card(
                    task,
                    &view.calendar,
                    hovered_date,
                    view.hover_anchor,
                    hovered_stage,
                    hovered_wait,
                    hovered_expected,
                    theme,
                ))
            },
        )
}

fn timeline_hover_busy(view: &WorkspaceView) -> bool {
    view.active_dropdown.is_some()
        || view.wait_reason_prompt.is_some()
        || view.stage_editor.is_some()
        || view.stage_wait_editor.is_some()
        || view.stage_adjust_prompt.is_some()
        || view.active_date_picker.is_some()
        || view.context_menu.is_some()
        || view.group_context_menu.is_some()
        || view.header_context_menu.is_some()
        || view.group_name_edit.is_some()
        || view.filter_menu_open.is_some()
        || view.confirm_dialog.is_some()
        || view.date_cell_menu.is_some()
        || view.duplicate_prompt.is_some()
        || view.panning_timeline.is_some()
        || view.resizing_split.is_some()
        || view.resizing_col.is_some()
        || view.resizing_sidebar.is_some()
        || view.bar_drag.is_some()
        || view.stage_drag.is_some()
}

fn render_status_banner(message: String, theme: Theme, cx: &mut Context<'_, WorkspaceView>) -> Div {
    div()
        .px_3()
        .py_1()
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .bg(theme.danger.opacity(0.08))
        .border_b_1()
        .border_color(theme.danger.opacity(0.28))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(theme.font_px(12.0))
                .text_color(theme.danger)
                .child(message),
        )
        .child(
            div()
                .id("status-banner-dismiss")
                .size(px(24.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.0))
                .text_size(theme.font_px(13.0))
                .text_color(theme.danger)
                .cursor_pointer()
                .hover(move |s| s.bg(theme.surface_hover))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _event, _window, cx| {
                        cx.stop_propagation();
                        this.status_message = None;
                        cx.notify();
                    }),
                )
                .child("×"),
        )
}

#[allow(clippy::too_many_arguments)]
fn render_gantt_toolbar(
    view: &WorkspaceView,
    project: &Project,
    project_color: Hsla,
    toolbar_width: f32,
    reserve_traffic_lights: bool,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let project_name: SharedString = project.name.clone().into();
    let project_desc: SharedString = project.description.clone().into();
    let visible_count = view.visible_tasks().len();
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
                        .border_color(if filters_active || view.filter_menu_open.is_some() {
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

fn render_gantt_body(
    view: &WorkspaceView,
    timeline_start: SimpleDate,
    total_days: usize,
    day_width: f32,
    window_height: f32,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let today = SimpleDate::today();
    let calendar = Arc::clone(&view.calendar);
    let project_scope = WorkScope::project(view.selected_project_id.unwrap_or(ProjectId(0)));
    let total_timeline_width = f32_from_usize(total_days) * day_width;
    let visible_tasks = view.visible_tasks();
    let visual_blocks = build_visual_blocks(&visible_tasks, &view.task_groups);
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
    let available_body_h =
        (window_height - 52.0 - status_banner_h - header_h - 14.0 - CALENDAR_TRACK_HEIGHT).max(0.0);
    let blank_rows = if filters_active {
        0
    } else if content_height + ROW_HEIGHT + 1.0 <= available_body_h {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let fit = ((available_body_h - content_height - 1.0) / ROW_HEIGHT).floor() as usize;
        fit
    } else {
        4
    };
    let rows_height = blocks_total_height(&visual_blocks, blank_rows);

    let widths = view.col_widths;
    let visible = view.col_visible;
    let total_cols_width = view.total_table_columns_width();
    let pane_width = view.table_pane_width.min(total_cols_width);
    let max_table_h_scroll = (total_cols_width - pane_width).max(0.0);
    let has_table_h_overflow = max_table_h_scroll > 1.0;
    let table_header_scroll_left =
        f32::from(view.table_h_scroll.offset().x).clamp(-max_table_h_scroll, 0.0);

    let max_timeline_scroll = f32::from(view.timeline_h_scroll.max_offset().x).max(0.0);
    let timeline_scroll_left =
        f32::from(view.timeline_h_scroll.offset().x).clamp(-max_timeline_scroll, 0.0);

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
                                    timeline_start,
                                    total_days,
                                    day_width,
                                    today,
                                    timeline_scroll_left,
                                    release_milestone.as_ref(),
                                    &calendar,
                                    project_scope,
                                    theme,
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
                                            timeline_start,
                                            total_days,
                                            day_width,
                                            today,
                                            release_milestone.as_ref().map(|m| m.date),
                                            &calendar,
                                            project_scope,
                                            theme,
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
                                                    .children(visual_blocks.iter().map(|block| {
                                                        match block {
                                                            VisualBlock::Solo(task) => {
                                                                render_task_table_row(
                                                                    view,
                                                                    task,
                                                                    widths,
                                                                    visible,
                                                                    false,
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
                                                                    theme,
                                                                    cx,
                                                                )
                                                                .into_any_element()
                                                            }
                                                        }
                                                    }))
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
                                                .children(visual_blocks.iter().map(|block| {
                                                    match block {
                                                        VisualBlock::Solo(task) => {
                                                            render_timeline_row(
                                                                view,
                                                                task,
                                                                timeline_start,
                                                                total_days,
                                                                day_width,
                                                                today,
                                                                theme,
                                                                cx,
                                                            )
                                                            .into_any_element()
                                                        }
                                                        VisualBlock::Group { group, tasks } => {
                                                            render_timeline_group_box(
                                                                view,
                                                                group,
                                                                tasks,
                                                                timeline_start,
                                                                total_days,
                                                                day_width,
                                                                today,
                                                                theme,
                                                                cx,
                                                            )
                                                            .into_any_element()
                                                        }
                                                    }
                                                }))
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
                                                            )),
                                                    )
                                                }),
                                        ),
                                ),
                        ),
                )
                .when(filters_active && visible_tasks.is_empty(), |el| {
                    let left_offset = if view.calendar_only { 0.0 } else { pane_width };
                    el.child(
                        div()
                            .absolute()
                            .top(px(40.0))
                            .left(px(left_offset))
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
            // Bottom horizontal scrollbar row aligned with table and timeline panes.
            div()
                .h(px(14.0))
                .w_full()
                .flex_shrink_0()
                .flex()
                .when(!view.calendar_only, |el| {
                    el.child(
                        div()
                            .w(px(pane_width))
                            .h_full()
                            .flex_shrink_0()
                            .border_r_1()
                            .border_color(theme.border)
                            .child(if has_table_h_overflow {
                                render_table_horizontal_scrollbar(
                                    view,
                                    pane_width,
                                    total_cols_width,
                                    theme,
                                    cx,
                                )
                            } else {
                                div()
                                    .h(px(14.0))
                                    .w_full()
                                    .flex_shrink_0()
                                    .bg(theme.sidebar)
                                    .border_t_1()
                                    .border_color(theme.grid_line)
                            }),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .child(render_timeline_horizontal_scrollbar(
                            view,
                            total_timeline_width,
                            theme,
                            cx,
                        )),
                ),
        )
        .child(render_calendar_track(
            view,
            timeline_start,
            total_days,
            day_width,
            timeline_scroll_left,
            pane_width,
            theme,
        ))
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
                    .top_0()
                    .left(px(pane_width - 3.0))
                    .w(px(6.0))
                    .h_full()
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

fn render_table_horizontal_scrollbar(
    view: &WorkspaceView,
    pane_width: f32,
    total_cols_width: f32,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let track_w = (pane_width - 8.0).max(40.0);
    let thumb_w = ((pane_width / total_cols_width) * track_w).clamp(32.0, track_w);
    let max_scroll = (total_cols_width - pane_width).max(1.0);
    let current_scroll = (-f32::from(view.table_h_scroll.offset().x)).clamp(0.0, max_scroll);
    let thumb_left = (current_scroll / max_scroll) * (track_w - thumb_w);

    div()
        .h(px(14.0))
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
            div().relative().w(px(track_w)).h(px(8.0)).child(
                div()
                    .id("table-h-scrollbar-thumb")
                    .absolute()
                    .top_0()
                    .left(px(thumb_left))
                    .w(px(thumb_w))
                    .h(px(8.0))
                    .rounded_full()
                    .bg(theme.text_muted.opacity(0.45))
                    .cursor_pointer()
                    .hover(move |s| s.bg(theme.text_muted.opacity(0.75)))
                    .active(move |s| s.bg(theme.text_secondary))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &gpui::MouseDownEvent, _window, cx| {
                            cx.stop_propagation();
                            let start_x: f32 = event.position.x.into();
                            this.start_table_scrollbar_drag(start_x, cx);
                        }),
                    ),
            ),
        )
}

fn render_table_header_row(
    widths: [f32; 8],
    visible: [bool; 8],
    order: [usize; 8],
    header_height: f32,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    div()
        .h(px(header_height))
        .flex()
        .items_center()
        .bg(theme.surface)
        .children(
            order
                .into_iter()
                .filter(|&col_idx| visible[col_idx])
                .map(|col_idx| {
                    let label = COLUMN_HEADERS[col_idx];
                    let drag_payload = DraggedColumn {
                        col_index: col_idx,
                        label: label.into(),
                    };
                    div()
                        .id(("col-header", col_idx))
                        .relative()
                        .w(px(widths[col_idx]))
                        .h_full()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .border_r_1()
                        .border_color(theme.grid_line)
                        .cursor_grab()
                        .hover(move |s| s.bg(theme.surface_hover.opacity(0.6)))
                        .on_drag(drag_payload, |payload, _offset, _window, cx| {
                            cx.new(|_| DragColumnPreview {
                                label: payload.label.clone(),
                            })
                        })
                        .drag_over::<DraggedColumn>(move |style, _, _, _| {
                            style
                                .border_l_2()
                                .border_color(theme.accent)
                                .bg(theme.accent.opacity(0.08))
                        })
                        .on_drop(
                            cx.listener(move |this, dragged: &DraggedColumn, _window, cx| {
                                this.reorder_column(dragged.col_index, col_idx, cx);
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                                cx.stop_propagation();
                                this.open_header_context_menu(col_idx, event.position, cx);
                            }),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .px_2()
                                .text_size(theme.font_px(12.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text_muted)
                                .truncate()
                                .child(label),
                        )
                        .child(
                            div()
                                .id(("col-resize", col_idx))
                                .absolute()
                                .top_0()
                                .right(px(-3.0))
                                .w(px(6.0))
                                .h_full()
                                .cursor_col_resize()
                                .hover(move |s| s.bg(theme.accent.opacity(0.45)))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(
                                        move |this, event: &gpui::MouseDownEvent, _window, cx| {
                                            cx.stop_propagation();
                                            if event.click_count >= 2 {
                                                this.auto_fit_single_column(col_idx, cx);
                                            } else {
                                                let start_x: f32 = event.position.x.into();
                                                this.start_column_resize(col_idx, start_x, cx);
                                            }
                                        },
                                    ),
                                ),
                        )
                }),
        )
}

fn render_table_group_box(
    view: &WorkspaceView,
    group: &TaskGroup,
    tasks: &[&GanttTask],
    widths: [f32; 8],
    visible: [bool; 8],
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let group_id = group.id;
    let raw_gid = u64::try_from(group_id.as_i64()).unwrap_or(0);
    let group_color: Hsla = rgb(group.color_hex).into();
    let box_height = group_box_height(tasks.len());
    let first_task_id = tasks.first().map(|t| t.id);
    let is_editing = view
        .group_name_edit
        .as_ref()
        .is_some_and(|edit| edit.group_id == group_id);
    let display_name: SharedString = if group.name.trim().is_empty() {
        "点击命名需求…".into()
    } else {
        group.name.clone().into()
    };
    let is_unnamed = group.name.trim().is_empty();
    let drag_payload = DraggedGroup {
        group_id,
        name: group.name.clone().into(),
        color_hex: group.color_hex,
    };

    let rail_color = group_color;
    let frame_border = group_color.opacity(if theme.is_dark { 0.35 } else { 0.42 });

    let group_drag_handle = div()
        .id(("group-drag-handle", raw_gid))
        .w(px(24.0))
        .h_full()
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .cursor_grab()
        .active(gpui::Styled::cursor_grabbing)
        .text_size(theme.font_px(11.0))
        .text_color(theme.text_muted)
        .hover(move |s| s.text_color(theme.text_primary))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _event, _window, cx| {
                cx.stop_propagation();
                this.select_group_tasks(group_id, cx);
            }),
        )
        .on_drag(drag_payload, |payload, _offset, _window, cx| {
            cx.new(|_| DragGroupPreview {
                name: payload.name.clone(),
                color_hex: payload.color_hex,
            })
        })
        .child("⋮⋮");

    let header_bar = div()
        .id(("group-header-bar", raw_gid))
        .relative()
        .h(px(GROUP_HEADER_HEIGHT))
        .w_full()
        .pr_2()
        .flex()
        .items_center()
        .gap_1()
        .bg(group_color.opacity(0.055))
        .border_b_1()
        .border_color(group_color.opacity(0.14))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _event, _window, cx| {
                cx.stop_propagation();
                this.select_group_tasks(group_id, cx);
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
            .drag_over::<DraggedTask>(move |style, _, _, _| {
                style.border_t_2().border_color(group_color)
            })
            .on_drop(
                cx.listener(move |this, dragged: &DraggedGroup, _window, cx| {
                    this.reorder_group(dragged.group_id, target_tid, false, cx);
                }),
            )
            .on_drop(
                cx.listener(move |this, dragged: &DraggedTask, _window, cx| {
                    this.move_tasks_to_target(&dragged.task_ids, target_tid, false, cx);
                }),
            )
        })
        .child(group_drag_handle)
        .child(if is_editing {
            if let Some(edit) = view.group_name_edit.as_ref() {
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_this, _event, _window, cx| {
                            cx.stop_propagation();
                        }),
                    )
                    .child(
                        div()
                            .size(px(8.0))
                            .rounded_full()
                            .flex_shrink_0()
                            .bg(group_color),
                    )
                    .child(div().w(px(176.0)).child(edit.input.clone()))
                    .into_any_element()
            } else {
                div().into_any_element()
            }
        } else {
            div()
                .id(("group-label-pill", raw_gid))
                .h(px(20.0))
                .px_2()
                .rounded_full()
                .bg(group_color.opacity(0.14))
                .border_1()
                .border_color(group_color.opacity(0.32))
                .flex()
                .items_center()
                .gap_1p5()
                .max_w(px(260.0))
                .cursor_pointer()
                .hover(move |s| s.bg(group_color.opacity(0.22)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _event: &gpui::MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.begin_rename_group(group_id, window, cx);
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                        cx.stop_propagation();
                        this.open_group_context_menu(group_id, event.position, cx);
                    }),
                )
                .child(
                    div()
                        .size(px(7.0))
                        .rounded_full()
                        .flex_shrink_0()
                        .bg(group_color),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(theme.font_px(11.5))
                        .font_weight(if is_unnamed {
                            FontWeight::NORMAL
                        } else {
                            FontWeight::SEMIBOLD
                        })
                        .text_color(if is_unnamed {
                            theme.text_muted
                        } else {
                            theme.text_primary
                        })
                        .child(display_name),
                )
                .child(
                    div()
                        .px_1()
                        .rounded_full()
                        .bg(group_color.opacity(0.2))
                        .text_size(theme.font_px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(group_color)
                        .child(format!("{}", tasks.len())),
                )
                .into_any_element()
        });

    div()
        .my(px(GROUP_MARGIN_Y))
        .h(px(box_height))
        .w_full()
        .flex_shrink_0()
        .relative()
        .rounded_l(px(4.0))
        .overflow_hidden()
        .bg(group_color.opacity(0.018))
        .border_t_1()
        .border_b_1()
        .border_l_1()
        .border_color(frame_border)
        .flex()
        .flex_col()
        .child(
            // Left accent rail for crisp visual grouping without shifting column widths.
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left_0()
                .w(px(2.5))
                .bg(rail_color),
        )
        .child(header_bar)
        .children(tasks.iter().enumerate().map(|(idx, task)| {
            let is_last = idx + 1 == tasks.len();
            render_task_table_row(view, task, widths, visible, is_last, theme, cx)
        }))
}

#[allow(clippy::too_many_arguments, clippy::cast_precision_loss)]
fn render_timeline_group_box(
    view: &WorkspaceView,
    group: &TaskGroup,
    tasks: &[&GanttTask],
    timeline_start: SimpleDate,
    total_days: usize,
    day_width: f32,
    today: SimpleDate,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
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
        .border_b_1()
        .border_color(theme.grid_line)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _event, _window, cx| {
                cx.stop_propagation();
                this.select_group_tasks(group_id, cx);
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
        .children(tasks.iter().map(|task| {
            render_timeline_row(
                view,
                task,
                timeline_start,
                total_days,
                day_width,
                today,
                theme,
                cx,
            )
        }))
}

fn render_task_table_row(
    view: &WorkspaceView,
    task: &GanttTask,
    widths: [f32; 8],
    visible: [bool; 8],
    hide_bottom_border: bool,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Stateful<Div> {
    let task_id = task.id;
    let task_start_date = task.start_date;
    let raw_id = u64::try_from(task_id.as_i64()).unwrap_or(0);
    let at_risk = task.is_launch_at_risk();

    let title_text: SharedString = task.title.clone().into();
    let is_selected = view.is_task_selected(task_id);
    let is_multi_selected = view.selected_task_ids.len() > 1 && is_selected;

    let drag_payload = if is_multi_selected {
        let task_ids: Vec<TaskId> = view
            .tasks
            .iter()
            .filter(|t| view.selected_task_ids.contains(&t.id))
            .map(|t| t.id)
            .collect();
        let count = task_ids.len();
        DraggedTask {
            task_ids,
            title: format!("拖动 {count} 个任务").into(),
        }
    } else {
        DraggedTask {
            task_ids: vec![task_id],
            title: title_text.clone(),
        }
    };

    let is_dragging = cx.has_active_drag();

    div()
        .id(("task-row-container", raw_id))
        .relative()
        .h(px(ROW_HEIGHT))
        .flex_shrink_0()
        .flex()
        .items_center()
        .when(!hide_bottom_border, |el| {
            el.border_b_1().border_color(if is_selected {
                theme.accent.opacity(0.4)
            } else {
                theme.grid_line
            })
        })
        .when(is_selected, |el| {
            el.bg(theme.surface_selected.opacity(0.75))
                .border_t_1()
                .border_color(theme.accent.opacity(0.4))
        })
        .when(is_multi_selected, |el| {
            el.child(
                div()
                    .absolute()
                    .top(px(3.0))
                    .bottom(px(3.0))
                    .left(px(3.0))
                    .w(px(3.0))
                    .rounded_full()
                    .bg(theme.accent),
            )
        })
        .hover(move |s| {
            if is_selected {
                s.bg(theme.surface_selected.opacity(0.85))
            } else {
                s.bg(theme.surface_hover.opacity(0.45))
            }
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                this.click_task_row(task_id, event.modifiers.platform, event.modifiers.shift, cx);
                cx.stop_propagation();
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                cx.stop_propagation();
                this.open_table_task_context_menu(task_id, task_start_date, event.position, cx);
            }),
        )
        .children(
            view.col_order
                .into_iter()
                .filter(|&col_idx| visible[col_idx])
                .map(|col_idx| match col_idx {
                    0 => render_title_cell_with_drag_handle(
                        view,
                        task_id,
                        widths[0],
                        title_text.clone(),
                        drag_payload.clone(),
                        theme,
                        cx,
                    )
                    .into_any_element(),
                    1 => render_priority_dropdown_cell(
                        view,
                        task_id,
                        task.priority,
                        widths[1],
                        theme,
                        cx,
                    )
                    .into_any_element(),
                    2 => render_multi_tag_cell(
                        view,
                        task_id,
                        EditableField::Assignees,
                        &task.assignees,
                        widths[2],
                        theme,
                        cx,
                    )
                    .into_any_element(),
                    3 => render_stage_dropdown_cell(view, task, widths[3], theme, cx)
                        .into_any_element(),
                    4 => render_date_picker_cell(
                        view,
                        task_id,
                        DateField::ExpectedLaunch,
                        task.expected_launch_date,
                        None,
                        at_risk,
                        widths[4],
                        theme,
                        cx,
                    )
                    .into_any_element(),
                    5 => render_date_picker_cell(
                        view,
                        task_id,
                        DateField::StartDate,
                        Some(task.start_date),
                        None,
                        false,
                        widths[5],
                        theme,
                        cx,
                    )
                    .into_any_element(),
                    6 => render_date_picker_cell(
                        view,
                        task_id,
                        DateField::EndDate,
                        Some(task.end_date),
                        Some(task.start_date),
                        false,
                        widths[6],
                        theme,
                        cx,
                    )
                    .into_any_element(),
                    _ => render_multi_tag_cell(
                        view,
                        task_id,
                        EditableField::Dependencies,
                        &task.dependencies,
                        widths[7],
                        theme,
                        cx,
                    )
                    .into_any_element(),
                }),
        )
        .when(is_dragging, |el| {
            let half_h = ROW_HEIGHT * 0.5;
            el.child(
                div()
                    .id(("task-drop-before", raw_id))
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(half_h))
                    .drag_over::<DraggedTask>(move |style, _, _, _| {
                        style.border_t_2().border_color(theme.accent)
                    })
                    .drag_over::<DraggedGroup>(move |style, _, _, _| {
                        style.border_t_2().border_color(theme.accent)
                    })
                    .on_drop(
                        cx.listener(move |this, dragged: &DraggedTask, _window, cx| {
                            this.move_tasks_to_target(&dragged.task_ids, task_id, false, cx);
                        }),
                    )
                    .on_drop(
                        cx.listener(move |this, dragged: &DraggedGroup, _window, cx| {
                            this.reorder_group(dragged.group_id, task_id, false, cx);
                        }),
                    ),
            )
            .child(
                div()
                    .id(("task-drop-after", raw_id))
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .h(px(half_h))
                    .drag_over::<DraggedTask>(move |style, _, _, _| {
                        style.border_b_2().border_color(theme.accent)
                    })
                    .drag_over::<DraggedGroup>(move |style, _, _, _| {
                        style.border_b_2().border_color(theme.accent)
                    })
                    .on_drop(
                        cx.listener(move |this, dragged: &DraggedTask, _window, cx| {
                            this.move_tasks_to_target(&dragged.task_ids, task_id, true, cx);
                        }),
                    )
                    .on_drop(
                        cx.listener(move |this, dragged: &DraggedGroup, _window, cx| {
                            this.reorder_group(dragged.group_id, task_id, true, cx);
                        }),
                    ),
            )
        })
}

fn render_title_cell_with_drag_handle(
    view: &WorkspaceView,
    task_id: TaskId,
    width: f32,
    display_text: SharedString,
    drag_payload: DraggedTask,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let raw_id = u64::try_from(task_id.as_i64()).unwrap_or(0);
    let active_input = view.active_cell_edit.as_ref().and_then(|edit| {
        if edit.target == CellEditTarget::Existing(task_id, EditableField::Title) {
            Some(edit.input.clone())
        } else {
            None
        }
    });

    let drag_handle = div()
        .id(("drag-handle", raw_id))
        .w(px(24.0))
        .h_full()
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .cursor_grab()
        .active(gpui::Styled::cursor_grabbing)
        .text_size(theme.font_px(11.0))
        .text_color(theme.text_muted)
        .hover(move |s| s.text_color(theme.text_primary))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                cx.stop_propagation();
                let cmd = event.modifiers.platform;
                let shift = event.modifiers.shift;
                if cmd || shift {
                    this.click_task_row(task_id, cmd, shift, cx);
                } else if !(this.selected_task_ids.len() >= 2
                    && this.selected_task_ids.contains(&task_id))
                {
                    this.click_task_row(task_id, false, false, cx);
                }
            }),
        )
        .on_drag(drag_payload, |dragged, _, _, cx| {
            let title = dragged.title.clone();
            cx.new(|_| DragTaskPreview { title })
        })
        .child("⋮⋮");

    let content_area = div()
        .id(("title-cell", raw_id))
        .flex_1()
        .min_w_0()
        .h_full()
        .pr_1p5()
        .flex()
        .items_center();

    let content_area = if let Some(input) = active_input {
        content_area
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_this, _event, _window, cx| {
                    cx.stop_propagation();
                }),
            )
            .child(input)
    } else {
        content_area
            .cursor_pointer()
            .hover(move |s| s.bg(theme.surface_hover))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    if event.modifiers.platform || event.modifiers.shift {
                        this.click_task_row(
                            task_id,
                            event.modifiers.platform,
                            event.modifiers.shift,
                            cx,
                        );
                    } else {
                        this.begin_task_cell_edit(task_id, EditableField::Title, None, window, cx);
                    }
                }),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .px_1()
                    .text_size(theme.font_px(13.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text_primary)
                    .truncate()
                    .child(display_text),
            )
    };

    div()
        .w(px(width))
        .h_full()
        .flex_shrink_0()
        .flex()
        .items_center()
        .border_r_1()
        .border_color(theme.grid_line)
        .child(drag_handle)
        .child(content_area)
}

#[allow(clippy::too_many_arguments)]
fn render_multi_tag_cell(
    view: &WorkspaceView,
    task_id: TaskId,
    field: EditableField,
    items: &[String],
    width: f32,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Stateful<Div> {
    let raw_id = u64::try_from(task_id.as_i64()).unwrap_or(0);
    let field_tag = match field {
        EditableField::Assignees => "assignees",
        EditableField::Dependencies => "dependencies",
        EditableField::Title => "title",
    };

    let active_edit = view.active_cell_edit.as_ref().and_then(|edit| {
        if edit.target == CellEditTarget::Existing(task_id, field) {
            Some((edit.input.clone(), edit.anchor_pos))
        } else {
            None
        }
    });

    let cell = div()
        .id((field_tag, raw_id))
        .relative()
        .w(px(width))
        .h_full()
        .px_1p5()
        .flex_shrink_0()
        .flex()
        .items_center()
        .border_r_1()
        .border_color(theme.grid_line);

    if let Some((input, _anchor_pos)) = active_edit {
        let tags_owned: Vec<String> = items.to_vec();
        cell.on_mouse_down(
            MouseButton::Left,
            cx.listener(|_this, _event, _window, cx| {
                cx.stop_propagation();
            }),
        )
        .child(input)
        .when(!tags_owned.is_empty(), |el| {
            el.child(
                div()
                    .absolute()
                    .left(px(6.0))
                    .top(px(ROW_HEIGHT + 2.0))
                    .child(
                        deferred(
                            anchored().snap_to_window_with_margin(px(8.0)).child(
                                div()
                                    .max_w(px(260.0))
                                    .p_1p5()
                                    .rounded(px(10.0))
                                    .bg(theme.surface_elevated)
                                    .border_1()
                                    .border_color(theme.border)
                                    .shadow_lg()
                                    .flex()
                                    .flex_wrap()
                                    .gap_1()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|_this, _event, _window, cx| {
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .children(tags_owned.into_iter().enumerate().map(
                                        |(idx, tag)| {
                                            div()
                                                .h(px(24.0))
                                                .px_2()
                                                .rounded(px(5.0))
                                                .bg(theme.surface_selected)
                                                .flex()
                                                .items_center()
                                                .gap_1()
                                                .text_size(theme.font_px(11.0))
                                                .text_color(theme.text_primary)
                                                .child(tag)
                                                .child(
                                                    div()
                                                        .id((field_tag, idx))
                                                        .size(px(24.0))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .rounded(px(3.0))
                                                        .text_color(theme.text_muted)
                                                        .cursor_pointer()
                                                        .hover(move |s| s.text_color(theme.danger))
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(move |this, _e, _w, cx| {
                                                                cx.stop_propagation();
                                                                this.remove_task_tag(
                                                                    task_id, field, idx, cx,
                                                                );
                                                            }),
                                                        )
                                                        .child("×"),
                                                )
                                        },
                                    )),
                            ),
                        )
                        .with_priority(2),
                    ),
            )
        })
    } else {
        let display_text: SharedString = if items.is_empty() {
            "".into()
        } else {
            format_assignees(items).into()
        };
        cell.cursor_pointer()
            .hover(move |s| s.bg(theme.surface_hover))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    if event.modifiers.platform || event.modifiers.shift {
                        this.click_task_row(
                            task_id,
                            event.modifiers.platform,
                            event.modifiers.shift,
                            cx,
                        );
                    } else {
                        let pos = point(event.position.x - px(24.0), event.position.y + px(16.0));
                        this.begin_task_cell_edit(task_id, field, Some(pos), window, cx);
                    }
                }),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .px_1()
                    .text_size(theme.font_px(13.0))
                    .text_color(if items.is_empty() {
                        theme.text_muted
                    } else {
                        theme.text_primary
                    })
                    .truncate()
                    .child(display_text),
            )
    }
}

#[allow(clippy::too_many_arguments)]
fn render_date_picker_cell(
    view: &WorkspaceView,
    task_id: TaskId,
    field: DateField,
    selected_date: Option<SimpleDate>,
    min_date: Option<SimpleDate>,
    is_danger: bool,
    width: f32,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Stateful<Div> {
    let raw_id = u64::try_from(task_id.as_i64()).unwrap_or(0);
    let id_prefix = match field {
        DateField::ExpectedLaunch => "date-launch",
        DateField::StartDate => "date-start",
        DateField::EndDate => "date-end",
    };

    let open_picker = view
        .active_date_picker
        .filter(|p| p.task_id == task_id && p.field == field);

    let display_text: SharedString = match selected_date {
        Some(d) if is_danger => format!("⚠ {}", d.format_iso()).into(),
        Some(d) => d.format_iso().into(),
        None => "".into(),
    };

    let text_color = if is_danger {
        theme.danger
    } else if selected_date.is_none() {
        theme.text_muted
    } else {
        theme.text_primary
    };

    div()
        .id((id_prefix, raw_id))
        .relative()
        .w(px(width))
        .h_full()
        .px_2()
        .flex_shrink_0()
        .flex()
        .items_center()
        .border_r_1()
        .border_color(theme.grid_line)
        .cursor_pointer()
        .hover(move |s| s.bg(theme.surface_hover))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                cx.stop_propagation();
                if event.modifiers.platform || event.modifiers.shift {
                    this.click_task_row(
                        task_id,
                        event.modifiers.platform,
                        event.modifiers.shift,
                        cx,
                    );
                } else {
                    let pos = point(event.position.x - px(24.0), event.position.y + px(14.0));
                    this.open_date_picker(task_id, field, pos, cx);
                }
            }),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .text_size(theme.font_px(13.0))
                .font_weight(if is_danger {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(text_color)
                .truncate()
                .child(display_text),
        )
        .when_some(open_picker, |el, picker| {
            el.child(render_calendar_popover(
                picker,
                selected_date,
                min_date,
                theme,
                cx,
            ))
        })
}

fn render_calendar_popover(
    picker: ActiveDatePicker,
    selected_date: Option<SimpleDate>,
    min_date: Option<SimpleDate>,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> impl IntoElement {
    let view_month = picker.view_month.first_of_month();
    let leading_days = i64::from(view_month.weekday_monday_zero());
    let grid_start = view_month.add_days(-leading_days);
    let today = SimpleDate::today();
    let allow_clear = matches!(picker.field, DateField::ExpectedLaunch);

    let weeks: Vec<Vec<SimpleDate>> = (0..6)
        .map(|week| {
            (0..7)
                .map(|day| grid_start.add_days(week * 7 + day))
                .collect()
        })
        .collect();

    deferred(
        anchored()
            .position(picker.position)
            .snap_to_window_with_margin(px(8.0))
            .child(
                div()
                    .w(px(244.0))
                    .p_2p5()
                    .rounded(px(10.0))
                    .bg(theme.surface_elevated)
                    .border_1()
                    .border_color(theme.border)
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_this, _event, _window, cx| {
                            cx.stop_propagation();
                        }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .id("cal-prev-month")
                                    .size(px(24.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(5.0))
                                    .text_size(theme.font_px(15.0))
                                    .text_color(theme.text_secondary)
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(theme.surface_hover))
                                    .active(move |s| s.bg(theme.surface_active))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _event, _window, cx| {
                                            cx.stop_propagation();
                                            this.shift_date_picker_month(-1, cx);
                                        }),
                                    )
                                    .child("‹"),
                            )
                            .child(
                                div()
                                    .text_size(theme.font_px(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.text_primary)
                                    .child(format!(
                                        "{:04}-{:02}",
                                        view_month.year(),
                                        view_month.month()
                                    )),
                            )
                            .child(
                                div()
                                    .id("cal-next-month")
                                    .size(px(24.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(5.0))
                                    .text_size(theme.font_px(15.0))
                                    .text_color(theme.text_secondary)
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(theme.surface_hover))
                                    .active(move |s| s.bg(theme.surface_active))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _event, _window, cx| {
                                            cx.stop_propagation();
                                            this.shift_date_picker_month(1, cx);
                                        }),
                                    )
                                    .child("›"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .children(WEEKDAY_LABELS.iter().map(|label| {
                                div()
                                    .w(px(31.0))
                                    .h(px(22.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(theme.font_px(11.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.text_muted)
                                    .child(*label)
                            })),
                    )
                    .children(weeks.into_iter().enumerate().map(|(w_idx, week)| {
                        div()
                            .flex()
                            .items_center()
                            .children(week.into_iter().enumerate().map(|(d_idx, day)| {
                                let in_month = day.month() == view_month.month();
                                let is_selected = selected_date == Some(day);
                                let is_today = day == today;
                                let is_disabled = min_date.is_some_and(|min| day < min);
                                let cell_idx = w_idx * 7 + d_idx;

                                div()
                                    .id(("cal-day", cell_idx))
                                    .w(px(31.0))
                                    .h(px(28.0))
                                    .rounded(px(6.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(theme.font_px(12.0))
                                    .font_weight(if is_selected || is_today {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .bg(if is_selected {
                                        theme.accent_fill
                                    } else {
                                        gpui::transparent_black()
                                    })
                                    .when(is_today && !is_selected, |el| {
                                        el.border_1().border_color(theme.accent)
                                    })
                                    .text_color(if is_selected {
                                        theme.on_accent
                                    } else if is_disabled {
                                        theme.border
                                    } else if in_month {
                                        theme.text_primary
                                    } else {
                                        theme.text_muted
                                    })
                                    .when(!is_disabled, |el| {
                                        el.cursor_pointer()
                                            .hover(move |s| {
                                                if is_selected {
                                                    s.bg(theme.accent_fill_hover)
                                                } else {
                                                    s.bg(theme.surface_hover)
                                                }
                                            })
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _event, _window, cx| {
                                                    cx.stop_propagation();
                                                    this.pick_task_date(
                                                        picker.task_id,
                                                        picker.field,
                                                        Some(day),
                                                        cx,
                                                    );
                                                }),
                                            )
                                    })
                                    .child(format!("{}", day.day()))
                            }))
                    }))
                    .child(
                        div()
                            .pt_1()
                            .border_t_1()
                            .border_color(theme.grid_line)
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .id("cal-today-btn")
                                    .h(px(24.0))
                                    .px_2()
                                    .flex()
                                    .items_center()
                                    .rounded(px(5.0))
                                    .text_size(theme.font_px(12.0))
                                    .text_color(theme.accent_text)
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(theme.surface_hover))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _event, _window, cx| {
                                            cx.stop_propagation();
                                            this.pick_task_date(
                                                picker.task_id,
                                                picker.field,
                                                Some(today),
                                                cx,
                                            );
                                        }),
                                    )
                                    .child("今天"),
                            )
                            .when(allow_clear, |el| {
                                el.child(
                                    div()
                                        .id("cal-clear-btn")
                                        .h(px(24.0))
                                        .px_2()
                                        .flex()
                                        .items_center()
                                        .rounded(px(5.0))
                                        .text_size(theme.font_px(12.0))
                                        .text_color(theme.text_muted)
                                        .cursor_pointer()
                                        .hover(move |s| {
                                            s.bg(theme.surface_hover).text_color(theme.danger)
                                        })
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _event, _window, cx| {
                                                cx.stop_propagation();
                                                this.pick_task_date(
                                                    picker.task_id,
                                                    picker.field,
                                                    None,
                                                    cx,
                                                );
                                            }),
                                        )
                                        .child("清除"),
                                )
                            }),
                    ),
            ),
    )
    .with_priority(1)
}

fn render_priority_dropdown_cell(
    view: &WorkspaceView,
    task_id: TaskId,
    priority: TaskPriority,
    width: f32,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Stateful<Div> {
    let raw_id = u64::try_from(task_id.as_i64()).unwrap_or(0);
    let color: Hsla = theme.priority_pair(priority).text;
    let open_dropdown = view
        .active_dropdown
        .filter(|d| d.task_id == task_id && d.kind == DropdownKind::Priority);

    div()
        .id(("priority-cell", raw_id))
        .relative()
        .w(px(width))
        .h_full()
        .px_1p5()
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .border_r_1()
        .border_color(theme.grid_line)
        .cursor_pointer()
        .hover(move |s| s.bg(theme.surface_hover))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                cx.stop_propagation();
                if event.modifiers.platform || event.modifiers.shift {
                    this.click_task_row(
                        task_id,
                        event.modifiers.platform,
                        event.modifiers.shift,
                        cx,
                    );
                } else {
                    let pos = point(event.position.x - px(24.0), event.position.y + px(14.0));
                    this.toggle_dropdown(task_id, DropdownKind::Priority, pos, cx);
                }
            }),
        )
        .child(
            div()
                .px_2()
                .py_0p5()
                .rounded(px(5.0))
                .bg(theme.priority_badge_bg(priority))
                .text_size(theme.font_px(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color)
                .child(format!("{} ▾", priority.as_str())),
        )
        .when_some(open_dropdown, |el, dropdown| {
            el.child(
                deferred(
                    anchored()
                        .position(dropdown.position)
                        .snap_to_window_with_margin(px(8.0))
                        .child(
                            div()
                                .w(px(104.0))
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
                                    cx.listener(|_this, _event, _window, cx| {
                                        cx.stop_propagation();
                                    }),
                                )
                                .children(TaskPriority::ALL.into_iter().enumerate().map(
                                    |(idx, opt)| {
                                        let opt_pair = theme.priority_pair(opt);
                                        let opt_color: Hsla = opt_pair.text;
                                        let opt_dot: Hsla = opt_pair.fill;
                                        let selected = opt == priority;
                                        div()
                                            .id(("prio-item", idx))
                                            .h(px(28.0))
                                            .px_2()
                                            .rounded(px(6.0))
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .cursor_pointer()
                                            .bg(if selected {
                                                theme.surface_selected
                                            } else {
                                                gpui::transparent_black()
                                            })
                                            .hover(move |s| {
                                                if selected {
                                                    s.bg(theme.surface_selected)
                                                } else {
                                                    s.bg(theme.surface_hover)
                                                }
                                            })
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _event, _window, cx| {
                                                    cx.stop_propagation();
                                                    this.select_task_priority(task_id, opt, cx);
                                                }),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap_2()
                                                    .child(
                                                        div()
                                                            .size(px(6.0))
                                                            .rounded_full()
                                                            .bg(opt_dot),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(theme.font_px(12.5))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(opt_color)
                                                            .child(opt.as_str()),
                                                    ),
                                            )
                                            .when(selected, |s| {
                                                s.child(
                                                    div()
                                                        .text_size(theme.font_px(12.0))
                                                        .text_color(theme.accent_text)
                                                        .child("✓"),
                                                )
                                            })
                                    },
                                )),
                        ),
                )
                .with_priority(1),
            )
        })
}

fn render_stage_dropdown_cell(
    view: &WorkspaceView,
    task: &GanttTask,
    width: f32,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Stateful<Div> {
    let task_id = task.id;
    let raw_id = u64::try_from(task_id.as_i64()).unwrap_or(0);
    let color: Hsla = theme.task_stage_pair(task).text;
    let label: SharedString = task.stage_display_label().into();
    let open_dropdown = view
        .active_dropdown
        .filter(|d| d.task_id == task_id && d.kind == DropdownKind::Stage);

    div()
        .id(("stage-cell", raw_id))
        .relative()
        .w(px(width))
        .h_full()
        .px_1p5()
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .border_r_1()
        .border_color(theme.grid_line)
        .cursor_pointer()
        .hover(move |s| s.bg(theme.surface_hover))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                cx.stop_propagation();
                if event.modifiers.platform || event.modifiers.shift {
                    this.click_task_row(
                        task_id,
                        event.modifiers.platform,
                        event.modifiers.shift,
                        cx,
                    );
                } else {
                    let pos = point(event.position.x - px(36.0), event.position.y + px(14.0));
                    this.toggle_dropdown(task_id, DropdownKind::Stage, pos, cx);
                }
            }),
        )
        .child(
            div()
                .px_2()
                .py_0p5()
                .rounded(px(5.0))
                .bg(color.opacity(0.15))
                .text_size(theme.font_px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(color)
                .whitespace_nowrap()
                .child(format!("{label} ▾")),
        )
        .when_some(open_dropdown, |el, dropdown| {
            el.child(render_stage_menu(task, dropdown, theme, cx))
        })
}

fn render_stage_menu(
    task: &GanttTask,
    dropdown: ActiveDropdown,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> impl IntoElement {
    let task_id = task.id;
    let raw_id = u64::try_from(task_id.as_i64()).unwrap_or(0);
    let mut menu = div()
        .w(px(188.0))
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
            cx.listener(|_this, _event, _window, cx| {
                cx.stop_propagation();
            }),
        );

    if let Some(current) = task.current_stage() {
        let stage_id = current.id;
        let stage_label = current.stage_key.label();
        let stage_color: Hsla = theme.stage_pair(current.stage_key).text;
        let state = current.state();
        let is_in_progress = state == StageState::InProgress;
        let next_stage = task.next_stage_after(current);

        match state {
            StageState::NotStarted | StageState::Waiting => {
                let item_label: SharedString = format!("开始{stage_label}").into();
                menu = menu.child(
                    stage_menu_item("stage-menu-start", raw_id, item_label, stage_color, theme)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _event, _window, cx| {
                                cx.stop_propagation();
                                this.start_task_stage(task_id, stage_id, cx);
                            }),
                        ),
                );
            }
            StageState::InProgress => {
                if let Some(next) = next_stage {
                    let next_stage_id = next.id;
                    let next_label = next.stage_key.label();
                    let next_color: Hsla = theme.stage_pair(next.stage_key).text;
                    menu = menu.child(
                        stage_menu_item(
                            "stage-menu-complete-start",
                            raw_id,
                            format!("完成并开始{next_label}").into(),
                            next_color,
                            theme,
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _event, _window, cx| {
                                cx.stop_propagation();
                                this.complete_task_stage_and_start_next(
                                    task_id,
                                    stage_id,
                                    next_stage_id,
                                    cx,
                                );
                            }),
                        ),
                    );
                    let prompt_pos = point(dropdown.position.x + px(160.0), dropdown.position.y);
                    menu = menu.child(
                        stage_menu_item(
                            "stage-menu-complete-wait",
                            raw_id,
                            format!("完成，等待{next_label}就绪 →").into(),
                            next_color,
                            theme,
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _event, window, cx| {
                                cx.stop_propagation();
                                this.open_wait_reason_prompt(
                                    task_id,
                                    stage_id,
                                    next_stage_id,
                                    prompt_pos,
                                    window,
                                    cx,
                                );
                            }),
                        ),
                    );
                } else {
                    let item_label: SharedString = format!("完成{stage_label}").into();
                    menu = menu.child(
                        stage_menu_item(
                            "stage-menu-complete-final",
                            raw_id,
                            item_label,
                            stage_color,
                            theme,
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _event, _window, cx| {
                                cx.stop_propagation();
                                this.complete_final_task_stage(task_id, stage_id, cx);
                            }),
                        ),
                    );
                }
            }
            StageState::Done | StageState::Skipped => {}
        }

        let skip_label: SharedString = format!("跳过{stage_label}").into();
        menu = menu.child(
            stage_menu_item(
                "stage-menu-skip",
                raw_id,
                skip_label,
                theme.text_muted,
                theme,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _event, _window, cx| {
                    cx.stop_propagation();
                    this.skip_task_stage(task_id, stage_id, cx);
                }),
            ),
        );

        let min_target_order = if is_in_progress {
            next_stage.map_or(i64::MAX, |next| next.sort_order)
        } else {
            current.sort_order
        };
        if current.ready_date().is_some() {
            menu = menu.child(
                stage_menu_item(
                    "stage-menu-edit-wait",
                    raw_id,
                    "编辑等待信息…".into(),
                    theme.accent_text,
                    theme,
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _event, window, cx| {
                        cx.stop_propagation();
                        this.open_stage_wait_editor(task_id, stage_id, window, cx);
                    }),
                ),
            );
        }
        let jump_targets: Vec<(flux_core::StageId, &'static str, Hsla)> = task
            .stages
            .iter()
            .filter(|candidate| {
                candidate.sort_order > min_target_order
                    && !matches!(candidate.state(), StageState::Done | StageState::Skipped)
            })
            .map(|candidate| {
                (
                    candidate.id,
                    candidate.stage_key.label(),
                    theme.stage_pair(candidate.stage_key).text,
                )
            })
            .collect();
        if !jump_targets.is_empty() {
            menu = menu.child(stage_menu_section("跳到后续阶段", theme));
            for (idx, (target_id, target_label, target_color)) in
                jump_targets.into_iter().enumerate()
            {
                let item_label: SharedString = if is_in_progress {
                    format!("完成并跳到{target_label}").into()
                } else {
                    format!("跳到{target_label}").into()
                };
                let jump_key = raw_id
                    .saturating_mul(100)
                    .saturating_add(u64::try_from(idx).unwrap_or(0));
                menu = menu.child(
                    stage_menu_item("stage-menu-jump", jump_key, item_label, target_color, theme)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _event, _window, cx| {
                                cx.stop_propagation();
                                this.jump_to_task_stage(task_id, stage_id, target_id, cx);
                            }),
                        ),
                );
            }
        }
        let adjust_pos = point(dropdown.position.x + px(160.0), dropdown.position.y);
        menu = menu.child(
            stage_menu_item(
                "stage-menu-adjust",
                raw_id,
                "调整状态…".into(),
                theme.accent_text,
                theme,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _event, _window, cx| {
                    cx.stop_propagation();
                    this.open_stage_adjust_prompt(task_id, adjust_pos, cx);
                }),
            ),
        );
    } else if task.stages.is_empty() {
        menu = menu.child(
            stage_menu_item(
                "stage-menu-init",
                raw_id,
                "初始化交付阶段".into(),
                theme.task_stage_pair(task).text,
                theme,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _event, _window, cx| {
                    cx.stop_propagation();
                    this.initialize_task_pipeline(task_id, cx);
                }),
            ),
        );
    } else {
        let adjust_pos = point(dropdown.position.x + px(160.0), dropdown.position.y);
        menu = menu
            .child(
                div()
                    .px_2()
                    .py_1p5()
                    .text_size(theme.font_px(12.0))
                    .text_color(theme.text_muted)
                    .child("全部阶段已完成"),
            )
            .child(
                stage_menu_item(
                    "stage-menu-adjust-done",
                    raw_id,
                    "调整状态…".into(),
                    theme.accent_text,
                    theme,
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _event, _window, cx| {
                        cx.stop_propagation();
                        this.open_stage_adjust_prompt(task_id, adjust_pos, cx);
                    }),
                ),
            );
    }

    deferred(
        anchored()
            .position(dropdown.position)
            .snap_to_window_with_margin(px(8.0))
            .child(menu),
    )
    .with_priority(1)
}

fn stage_menu_section(title: &'static str, theme: Theme) -> Div {
    div()
        .mt_1()
        .pt_1p5()
        .px_2()
        .pb_0p5()
        .border_t_1()
        .border_color(theme.grid_line)
        .text_size(theme.font_px(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.text_muted)
        .child(title)
}

fn stage_menu_item(
    id_prefix: &'static str,
    raw_id: u64,
    label: SharedString,
    dot_color: Hsla,
    theme: Theme,
) -> Stateful<Div> {
    div()
        .id((id_prefix, raw_id))
        .h(px(30.0))
        .px_2()
        .rounded(px(5.0))
        .flex()
        .items_center()
        .gap_1p5()
        .cursor_pointer()
        .hover(move |s| s.bg(theme.surface_hover))
        .child(
            div()
                .size(px(7.0))
                .rounded_full()
                .flex_shrink_0()
                .bg(dot_color),
        )
        .child(
            div()
                .min_w_0()
                .text_size(theme.font_px(13.0))
                .text_color(theme.text_primary)
                .truncate()
                .child(label),
        )
}

fn render_stage_adjust_prompt(
    view: &WorkspaceView,
    prompt: &StageAdjustPrompt,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> impl IntoElement {
    let task = view.tasks.iter().find(|task| task.id == prompt.task_id);
    let task_id = prompt.task_id;
    let raw_id = u64::try_from(task_id.as_i64()).unwrap_or(0);
    let current = task.and_then(GanttTask::current_stage);
    let current_summary: SharedString = task.map_or_else(
        || "未找到任务".into(),
        |task| format!("当前：{}", task.stage_display_label()).into(),
    );

    let mut rows: Vec<Stateful<Div>> = Vec::new();
    let mut row_index: usize = 0;

    if let Some(task) = task {
        let current_order = current.map(|stage| stage.sort_order);
        let mut rollback_targets: Vec<&flux_core::TaskStage> = task
            .stages
            .iter()
            .filter(|stage| {
                let is_rollbackable = matches!(
                    stage.state(),
                    StageState::Done | StageState::Skipped | StageState::InProgress
                );
                if !is_rollbackable {
                    return false;
                }
                match current_order {
                    Some(order) => stage.sort_order < order,
                    None => true,
                }
            })
            .collect();
        rollback_targets.sort_by_key(|stage| std::cmp::Reverse(stage.sort_order));
        for target in rollback_targets {
            let target_id = target.id;
            let target_color: Hsla = theme.stage_pair(target.stage_key).text;
            let item_id = raw_id
                .saturating_mul(100)
                .saturating_add(u64::try_from(row_index).unwrap_or(0));
            row_index = row_index.saturating_add(1);
            rows.push(
                stage_menu_item(
                    "stage-adjust-rollback",
                    item_id,
                    format!("回退到{}", target.stage_key.label()).into(),
                    target_color,
                    theme,
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _event, window, cx| {
                        cx.stop_propagation();
                        this.request_rollback_to_task_stage(task_id, target_id, window, cx);
                    }),
                ),
            );
        }

        if let Some(current) = current
            && matches!(
                current.state(),
                StageState::InProgress | StageState::Waiting
            )
        {
            let stage_id = current.id;
            let stage_color: Hsla = theme.stage_pair(current.stage_key).text;
            rows.push(
                stage_menu_item(
                    "stage-adjust-reset",
                    raw_id,
                    format!("重置{}为未开始", current.stage_key.label()).into(),
                    stage_color,
                    theme,
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _event, window, cx| {
                        cx.stop_propagation();
                        this.request_reset_task_stage(task_id, stage_id, window, cx);
                    }),
                ),
            );
        }
    }

    let mut content = div()
        .px_1()
        .text_size(theme.font_px(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.text_muted)
        .child(current_summary);
    if rows.is_empty() {
        content = content.child(
            div()
                .pt_2()
                .text_size(theme.font_px(12.0))
                .text_color(theme.text_muted)
                .child("暂无可回退或重置的状态"),
        );
    }

    deferred(
        anchored()
            .position(prompt.position)
            .snap_to_window_with_margin(px(8.0))
            .child(
                div()
                    .w(px(204.0))
                    .p_2()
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
                        cx.listener(|_this, _event, _window, cx| {
                            cx.stop_propagation();
                        }),
                    )
                    .child(content)
                    .children(rows),
            ),
    )
    .with_priority(2)
}

fn render_wait_reason_prompt(
    view: &WorkspaceView,
    prompt: &WaitReasonPrompt,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> impl IntoElement {
    let task = view.tasks.iter().find(|task| task.id == prompt.task_id);
    let next_label = task
        .and_then(|task| {
            task.stages
                .iter()
                .find(|stage| stage.id == prompt.next_stage_id)
                .map(|stage| stage.stage_key.label())
        })
        .unwrap_or("下一阶段");

    deferred(
        anchored()
            .position(prompt.position)
            .snap_to_window_with_margin(px(8.0))
            .child(
                div()
                    .w(px(270.0))
                    .p_2p5()
                    .rounded(px(10.0))
                    .bg(theme.surface_elevated)
                    .border_1()
                    .border_color(theme.border)
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_this, _event, _window, cx| {
                            cx.stop_propagation();
                        }),
                    )
                    .child(
                        div()
                            .text_size(theme.font_px(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text_muted)
                            .child(format!("等待「{next_label}」开始的原因")),
                    )
                    .child(prompt.input.clone())
                    .child(
                        div()
                            .text_size(theme.font_px(11.0))
                            .text_color(theme.text_muted)
                            .child("可选，用一句话说明等待原因"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .child(
                                div()
                                    .id("wait-prompt-cancel-btn")
                                    .h(px(26.0))
                                    .px_2p5()
                                    .flex()
                                    .items_center()
                                    .rounded(px(6.0))
                                    .border_1()
                                    .border_color(theme.border)
                                    .text_size(theme.font_px(12.0))
                                    .text_color(theme.text_secondary)
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(theme.surface_hover))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _event, _window, cx| {
                                            cx.stop_propagation();
                                            this.cancel_wait_reason_prompt(cx);
                                        }),
                                    )
                                    .child("取消"),
                            )
                            .child(
                                div()
                                    .id("wait-prompt-confirm-btn")
                                    .h(px(26.0))
                                    .px_2p5()
                                    .flex()
                                    .items_center()
                                    .rounded(px(6.0))
                                    .bg(theme.accent_fill)
                                    .text_size(theme.font_px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.on_accent)
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(theme.accent_fill_hover))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _event, _window, cx| {
                                            cx.stop_propagation();
                                            this.confirm_wait_reason(cx);
                                        }),
                                    )
                                    .child("确认等待"),
                            ),
                    ),
            ),
    )
    .with_priority(2)
}

fn render_blank_table_row(
    view: &WorkspaceView,
    blank_idx: usize,
    widths: [f32; 8],
    visible: [bool; 8],
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Stateful<Div> {
    let active_input = view.active_cell_edit.as_ref().and_then(|edit| {
        if edit.target == CellEditTarget::NewRowTitle(blank_idx) {
            Some(edit.input.clone())
        } else {
            None
        }
    });

    let title_cell = div()
        .id(("blank-title-cell", blank_idx))
        .w(px(widths[0]))
        .h_full()
        .px_1p5()
        .flex_shrink_0()
        .flex()
        .items_center()
        .border_r_1()
        .border_color(theme.grid_line);

    let title_cell = if let Some(input) = active_input {
        title_cell
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_this, _event, _window, cx| {
                    cx.stop_propagation();
                }),
            )
            .child(input)
    } else {
        title_cell
            .cursor_text()
            .hover(move |s| s.bg(theme.surface_hover))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _event, window, cx| {
                    cx.stop_propagation();
                    this.begin_blank_row_edit(blank_idx, window, cx);
                }),
            )
    };

    let mut title_cell_opt = Some(title_cell);
    div()
        .id(("blank-row", blank_idx))
        .h(px(ROW_HEIGHT))
        .flex_shrink_0()
        .flex()
        .items_center()
        .border_b_1()
        .border_color(theme.grid_line)
        .drag_over::<DraggedTask>(move |style, _, _, _| {
            style.border_t_2().border_color(theme.accent)
        })
        .drag_over::<DraggedGroup>(move |style, _, _, _| {
            style.border_t_2().border_color(theme.accent)
        })
        .on_drop(
            cx.listener(move |this, dragged: &DraggedTask, _window, cx| {
                this.move_tasks_out_to_end(&dragged.task_ids, cx);
            }),
        )
        .on_drop(
            cx.listener(move |this, dragged: &DraggedGroup, _window, cx| {
                this.move_group_to_end(dragged.group_id, cx);
            }),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _event, window, cx| {
                cx.stop_propagation();
                this.begin_blank_row_edit(blank_idx, window, cx);
            }),
        )
        .children(
            view.col_order
                .into_iter()
                .filter(|&col_idx| visible[col_idx])
                .map(|col_idx| {
                    if col_idx == 0 {
                        title_cell_opt.take().map_or_else(
                            || empty_cell(widths[0], theme).into_any_element(),
                            IntoElement::into_any_element,
                        )
                    } else {
                        empty_cell(widths[col_idx], theme).into_any_element()
                    }
                }),
        )
}

fn render_header_context_menu(
    menu: ColumnHeaderContextMenu,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> impl IntoElement {
    let col_idx = menu.col_index;
    let label = COLUMN_HEADERS.get(col_idx).copied().unwrap_or("列");
    let can_hide = col_idx != 0;

    let panel = div()
        .w(px(184.0))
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
            cx.listener(|_this, _event, _window, cx| {
                cx.stop_propagation();
            }),
        )
        .child(
            div()
                .px_2()
                .py_1()
                .text_size(theme.font_px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_muted)
                .child(label),
        )
        .child(context_menu_action(
            "hdr-ctx-auto-fit-one",
            "自动适应本列宽度".into(),
            theme.text_primary,
            theme,
            cx,
            move |this, _window, cx| {
                this.auto_fit_single_column(col_idx, cx);
            },
        ))
        .child(context_menu_action(
            "hdr-ctx-auto-fit-all",
            "自动适应所有列宽".into(),
            theme.text_primary,
            theme,
            cx,
            |this, _window, cx| {
                this.auto_fit_column_widths(cx);
            },
        ))
        .when(can_hide, |el| {
            el.child(div().h(px(1.0)).mx_1().my_0p5().bg(theme.grid_line))
                .child(context_menu_action(
                    "hdr-ctx-hide-col",
                    "隐藏此列".into(),
                    theme.text_secondary,
                    theme,
                    cx,
                    move |this, _window, cx| {
                        this.header_context_menu = None;
                        this.toggle_column_visibility(col_idx, cx);
                    },
                ))
        });

    deferred(
        anchored()
            .position(menu.position)
            .snap_to_window_with_margin(px(8.0))
            .child(panel),
    )
    .with_priority(3)
}

#[derive(Clone)]
enum OverrideAction {
    Add {
        effect: OverrideEffect,
        start: SimpleDate,
        end: SimpleDate,
        note: String,
    },
    Delete(i64),
}

struct OverrideMenuItem {
    id: u64,
    text: String,
    dot: Hsla,
    color: Hsla,
    action: OverrideAction,
}

fn build_override_menu_items(
    view: &WorkspaceView,
    project_id: ProjectId,
    task_id: TaskId,
    date: SimpleDate,
    theme: Theme,
) -> (DayKind, Vec<OverrideMenuItem>) {
    let project_scope = WorkScope::project(project_id);
    let task_scope = WorkScope::task(project_id, task_id);
    let day_kind = view.calendar.day_kind(date, task_scope);
    let mut items = Vec::new();
    if let Some(existing) = view.calendar.override_at(date, task_scope) {
        let action_word = match existing.effect {
            OverrideEffect::Work => "加班",
            OverrideEffect::Rest => "休息",
        };
        let text = if existing.task_id == Some(task_id) {
            format!("移除{action_word}")
        } else if existing.project_id.is_some() {
            format!("移除项目{action_word}")
        } else {
            format!("移除全局{action_word}")
        };
        items.push(OverrideMenuItem {
            id: 1,
            text,
            dot: theme.text_muted,
            color: theme.danger,
            action: OverrideAction::Delete(existing.id),
        });
        return (day_kind, items);
    }

    items.push(OverrideMenuItem {
        id: 1,
        text: "将本日设为加班日".to_string(),
        dot: theme.overtime.fill,
        color: theme.text_primary,
        action: OverrideAction::Add {
            effect: OverrideEffect::Work,
            start: date,
            end: date,
            note: "加班".to_string(),
        },
    });

    let search_start = date.add_days(-62);
    let search_end = date.add_days(62);
    let holiday_span = view
        .calendar
        .spans_in(search_start, search_end, project_scope)
        .into_iter()
        .find(|span| {
            matches!(
                span.kind,
                CalendarSpanKind::Holiday | CalendarSpanKind::ManualRest
            ) && span.start <= date
                && date <= span.end
                && span.calendar_days() >= 2
        });
    if let Some(span) = holiday_span {
        items.push(OverrideMenuItem {
            id: 2,
            text: format!(
                "整个「{}」设为加班日（{}–{}）",
                span.name,
                span.start.format_short(),
                span.end.format_short()
            ),
            dot: theme.overtime.fill,
            color: theme.text_primary,
            action: OverrideAction::Add {
                effect: OverrideEffect::Work,
                start: span.start,
                end: span.end,
                note: format!("{}加班", span.name),
            },
        });
    } else if date.weekday_monday_zero() >= 5 {
        let saturday = date.add_days(-i64::from(date.weekday_monday_zero() - 5));
        let sunday = saturday.add_days(1);
        items.push(OverrideMenuItem {
            id: 2,
            text: format!(
                "本周末设为加班日（{}–{}）",
                saturday.format_short(),
                sunday.format_short()
            ),
            dot: theme.overtime.fill,
            color: theme.text_primary,
            action: OverrideAction::Add {
                effect: OverrideEffect::Work,
                start: saturday,
                end: sunday,
                note: "周末加班".to_string(),
            },
        });
    }

    let is_already_rest = matches!(
        day_kind,
        DayKind::Holiday { .. } | DayKind::Weekend | DayKind::ManualRest { .. }
    );
    if !is_already_rest {
        items.push(OverrideMenuItem {
            id: 3,
            text: "将本日设为休息日".to_string(),
            dot: theme.holiday.fill,
            color: theme.text_primary,
            action: OverrideAction::Add {
                effect: OverrideEffect::Rest,
                start: date,
                end: date,
                note: "休息".to_string(),
            },
        });
    }
    (day_kind, items)
}

fn render_override_menu_rows(
    view: &WorkspaceView,
    project_id: ProjectId,
    task_id: TaskId,
    date: SimpleDate,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> (DayKind, Vec<Stateful<Div>>) {
    let (day_kind, items) = build_override_menu_items(view, project_id, task_id, date, theme);
    let rows = items
        .into_iter()
        .map(|item| {
            let action = item.action;
            div()
                .id(("override-menu-item", item.id))
                .h(px(28.0))
                .px_2()
                .rounded(px(5.0))
                .flex()
                .items_center()
                .gap_1p5()
                .text_size(theme.font_px(12.0))
                .text_color(item.color)
                .cursor_pointer()
                .hover(move |s| s.bg(theme.surface_hover))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _event, _window, cx| {
                        cx.stop_propagation();
                        this.context_menu = None;
                        this.date_cell_menu = None;
                        match &action {
                            OverrideAction::Add {
                                effect,
                                start,
                                end,
                                note,
                            } => this.add_task_override(
                                task_id,
                                *effect,
                                *start,
                                *end,
                                note.clone(),
                                cx,
                            ),
                            OverrideAction::Delete(id) => {
                                this.delete_workday_override(*id, cx);
                            }
                        }
                    }),
                )
                .child(
                    div()
                        .size(px(7.0))
                        .rounded_full()
                        .flex_shrink_0()
                        .bg(item.dot),
                )
                .child(div().min_w_0().truncate().child(item.text))
        })
        .collect();
    (day_kind, rows)
}

fn render_date_cell_menu(
    view: &WorkspaceView,
    menu: DateCellMenu,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> impl IntoElement {
    let task = view.tasks.iter().find(|task| task.id == menu.task_id);
    let stages = task.map_or_else(Vec::new, |task| task.stages.clone());
    let project_id = task.map_or_else(
        || view.selected_project_id.unwrap_or(ProjectId(0)),
        |task| task.project_id,
    );
    let task_scope = WorkScope::task(project_id, menu.task_id);
    let planned_date = view
        .calendar
        .next_workday_on_or_after(menu.date, task_scope);
    let snap_note = (planned_date != menu.date).then(|| {
        format!(
            "本日为非工作日，期望交付将顺延至 {}",
            planned_date.format_iso()
        )
    });

    let rows: Vec<Stateful<Div>> = stages
        .iter()
        .enumerate()
        .map(|(idx, stage)| {
            let label = stage.stage_key.label();
            let color: Hsla = theme.stage_pair(stage.stage_key).text;
            let skipped = stage.skipped;
            let current = stage.planned_end;
            let same_day = current == Some(planned_date);
            let (text, text_color, action_date, clickable) = if skipped {
                (format!("{label} · 已跳过"), theme.text_muted, None, false)
            } else if same_day {
                (
                    format!("删除「{label}」本日期望交付"),
                    theme.danger,
                    None,
                    true,
                )
            } else if current.is_some() {
                (
                    format!("将「{label}」期望交付改到本日"),
                    theme.text_primary,
                    Some(planned_date),
                    true,
                )
            } else {
                (
                    format!("设置「{label}」期望交付为本日"),
                    theme.text_primary,
                    Some(planned_date),
                    true,
                )
            };
            let task_id = menu.task_id;
            let stage_id = stage.id;
            let mut row = div()
                .id(("date-cell-menu-item", idx))
                .h(px(28.0))
                .px_2()
                .rounded(px(5.0))
                .flex()
                .items_center()
                .gap_1p5()
                .text_size(theme.font_px(12.0))
                .text_color(text_color)
                .child(
                    div()
                        .size(px(7.0))
                        .rounded_full()
                        .flex_shrink_0()
                        .bg(if skipped { theme.border } else { color }),
                )
                .child(div().min_w_0().truncate().child(text));
            if clickable {
                row = row
                    .cursor_pointer()
                    .hover(move |s| s.bg(theme.surface_hover))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _event, _window, cx| {
                            cx.stop_propagation();
                            this.set_stage_planned_end(task_id, stage_id, action_date, cx);
                        }),
                    );
            }
            row
        })
        .collect();

    let (day_kind, override_rows) =
        render_override_menu_rows(view, project_id, menu.task_id, menu.date, theme, cx);

    deferred(
        anchored()
            .position(menu.position)
            .snap_to_window_with_margin(px(8.0))
            .child(
                div()
                    .w(px(276.0))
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
                        cx.listener(|_this, _event, _window, cx| {
                            cx.stop_propagation();
                        }),
                    )
                    .child(
                        div()
                            .px_2()
                            .py_1()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_size(theme.font_px(12.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme.text_primary)
                                            .child(menu.date.format_iso()),
                                    )
                                    .when_some(snap_note.clone(), |el, note| {
                                        el.child(
                                            div()
                                                .text_size(theme.font_px(10.5))
                                                .text_color(theme.holiday.text)
                                                .child(note),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .id("date-cell-menu-close")
                                    .size(px(24.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(4.0))
                                    .text_size(theme.font_px(11.0))
                                    .text_color(theme.text_muted)
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(theme.surface_hover))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _event, _window, cx| {
                                            cx.stop_propagation();
                                            this.close_date_cell_menu(cx);
                                        }),
                                    )
                                    .child("×"),
                            ),
                    )
                    .children(rows)
                    .child(div().mx_1().my_0p5().h(px(1.0)).bg(theme.grid_line))
                    .child(
                        div()
                            .px_2()
                            .py_1()
                            .text_size(theme.font_px(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text_muted)
                            .child(format!("工作日历 · {}", day_kind.label())),
                    )
                    .children(override_rows),
            ),
    )
    .with_priority(3)
}

fn context_menu_action(
    id: &'static str,
    label: SharedString,
    color: Hsla,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
    action: impl Fn(&mut WorkspaceView, &mut Window, &mut Context<'_, WorkspaceView>) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(28.0))
        .px_2p5()
        .rounded(px(5.0))
        .flex()
        .items_center()
        .text_size(theme.font_px(13.0))
        .text_color(color)
        .cursor_pointer()
        .hover(move |s| s.bg(theme.surface_hover))
        .active(move |s| s.bg(theme.surface_active))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _event, window, cx| {
                cx.stop_propagation();
                this.context_menu = None;
                action(this, window, cx);
                cx.notify();
            }),
        )
        .child(label)
}

fn render_task_context_menu(
    view: &WorkspaceView,
    menu: TaskContextMenu,
    theme: Theme,
    window: &mut Window,
    cx: &mut Context<'_, WorkspaceView>,
) -> impl IntoElement {
    let task_id = menu.task_id;
    let date = menu.date;
    let position = menu.position;
    let task = view.tasks.iter().find(|task| task.id == task_id);
    let multi_count = if !menu.from_timeline
        && view.selected_task_ids.len() >= 2
        && view.selected_task_ids.contains(&task_id)
    {
        view.selected_task_ids.len()
    } else {
        0
    };
    let _ = window;

    // Multi-selection context menu in the data table:
    // - All selected tasks are the entire membership of one group -> dissolve only.
    // - All selected tasks belong to one group with other members remaining -> leave group only.
    // - Otherwise -> combine into a new group.
    if multi_count >= 2 {
        let selected_tasks: Vec<&GanttTask> = view
            .tasks
            .iter()
            .filter(|t| view.selected_task_ids.contains(&t.id))
            .collect();
        let shared_group_id = selected_tasks
            .first()
            .and_then(|first| first.group_id)
            .filter(|gid| selected_tasks.iter().all(|t| t.group_id == Some(*gid)));
        let group_total_count = shared_group_id.map_or(0, |gid| {
            view.tasks
                .iter()
                .filter(|t| t.group_id == Some(gid))
                .count()
        });

        let mut panel = div()
            .w(px(196.0))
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
                cx.listener(|_this, _event, _window, cx| {
                    cx.stop_propagation();
                }),
            )
            .child(
                div()
                    .px_2()
                    .py_1()
                    .min_w_0()
                    .truncate()
                    .text_size(theme.font_px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text_muted)
                    .child(format!("已选中 {multi_count} 个任务")),
            );

        if let Some(gid) = shared_group_id {
            if group_total_count <= multi_count {
                panel = panel.child(context_menu_action(
                    "ctx-multi-dissolve-group",
                    "解散分组".into(),
                    theme.danger,
                    theme,
                    cx,
                    move |this, _window, cx| {
                        this.selected_task_ids.clear();
                        this.dissolve_group(gid, cx);
                    },
                ));
            } else {
                panel = panel.child(context_menu_action(
                    "ctx-multi-leave-group",
                    format!("退出该组 ({multi_count})").into(),
                    theme.text_primary,
                    theme,
                    cx,
                    |this, _window, cx| {
                        this.remove_selected_tasks_from_group(cx);
                    },
                ));
            }
        } else {
            let next_group_color: Hsla = rgb(view.next_group_color()).into();
            panel = panel.child(
                div()
                    .id("ctx-group-selected-tasks")
                    .h(px(28.0))
                    .px_2()
                    .rounded(px(6.0))
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(theme.font_px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text_primary)
                    .cursor_pointer()
                    .hover(move |s| s.bg(theme.surface_hover))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _event, window, cx| {
                            cx.stop_propagation();
                            this.group_selected_tasks(window, cx);
                        }),
                    )
                    .child(
                        div()
                            .size(px(8.0))
                            .rounded_full()
                            .flex_shrink_0()
                            .bg(next_group_color),
                    )
                    .child(format!("组合为需求组 ({multi_count})")),
            );
        }

        return deferred(
            anchored()
                .position(position)
                .snap_to_window_with_margin(px(8.0))
                .child(panel),
        )
        .with_priority(2);
    }

    let task_group_id = task.and_then(|t| t.group_id);
    let title: SharedString = task.map_or_default(|task| task.title.clone()).into();
    let clicked_stage = menu.clicked_stage_id.and_then(|sid| {
        task.and_then(|t| t.stages.iter().find(|s| s.id == sid))
            .map(|s| (s.id, s.stage_key.label()))
    });
    let wait_targets: Vec<(flux_core::StageId, &'static str)> = if !menu.from_timeline {
        Vec::new()
    } else if let Some(wait_sid) = menu.clicked_wait_stage_id {
        task.and_then(|t| t.stages.iter().find(|s| s.id == wait_sid))
            .map_or_default(|s| vec![(s.id, s.stage_key.label())])
    } else if let Some(stage_sid) = menu.clicked_stage_id {
        task.and_then(|t| t.stages.iter().find(|s| s.id == stage_sid))
            .filter(|s| s.ready_date().is_some())
            .map_or_default(|s| vec![(s.id, s.stage_key.label())])
    } else {
        task.map_or_default(|t| {
            t.stages
                .iter()
                .rev()
                .filter(|s| !s.skipped && s.ready_date().is_some())
                .map(|s| (s.id, s.stage_key.label()))
                .collect()
        })
    };

    let override_section = menu.from_timeline.then(|| {
        let project_id = task.map_or_else(
            || view.selected_project_id.unwrap_or(ProjectId(0)),
            |task| task.project_id,
        );
        render_override_menu_rows(view, project_id, task_id, date, theme, cx)
    });
    let mut panel = div()
        .w(px(if menu.from_timeline { 268.0 } else { 204.0 }))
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
            cx.listener(|_this, _event, _window, cx| {
                cx.stop_propagation();
            }),
        )
        .child(
            div()
                .px_2()
                .py_1()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(theme.font_px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_muted)
                        .child(title),
                )
                .when(menu.from_timeline, |el| {
                    el.child(
                        div()
                            .text_size(theme.font_px(11.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text_primary)
                            .child(date.format_iso()),
                    )
                }),
        );

    if let Some((stage_id, stage_label)) = clicked_stage {
        panel = panel.child(context_menu_action(
            "ctx-edit-stage",
            format!("编辑「{stage_label}」阶段…").into(),
            theme.text_primary,
            theme,
            cx,
            move |this, window, cx| {
                this.open_stage_editor(task_id, stage_id, window, cx);
            },
        ));
    }

    for (idx, (wait_stage_id, wait_stage_label)) in wait_targets.iter().copied().enumerate() {
        let label: SharedString = if wait_targets.len() == 1 && menu.clicked_wait_stage_id.is_none()
        {
            format!("编辑等待信息（{wait_stage_label}）…").into()
        } else {
            format!("编辑「{wait_stage_label}」等待信息…").into()
        };
        let item_id = match idx {
            0 => "ctx-edit-wait-0",
            1 => "ctx-edit-wait-1",
            2 => "ctx-edit-wait-2",
            3 => "ctx-edit-wait-3",
            4 => "ctx-edit-wait-4",
            _ => "ctx-edit-wait-n",
        };
        panel = panel.child(context_menu_action(
            item_id,
            label,
            theme.warning.text,
            theme,
            cx,
            move |this, window, cx| {
                this.open_stage_wait_editor(task_id, wait_stage_id, window, cx);
            },
        ));
    }

    panel = panel
        .when(menu.from_timeline, |el| {
            el.child(context_menu_action(
                "ctx-set-delivery",
                "设置本日期望交付…".into(),
                theme.text_primary,
                theme,
                cx,
                move |this, _window, cx| {
                    this.open_date_cell_menu(
                        task_id,
                        date,
                        point(position.x + px(204.0), position.y),
                        cx,
                    );
                },
            ))
        })
        .when_some(override_section, |el, (day_kind, override_rows)| {
            el.child(div().h(px(1.0)).mx_1().my_0p5().bg(theme.grid_line))
                .child(
                    div()
                        .px_2()
                        .py_1()
                        .text_size(theme.font_px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_muted)
                        .child(format!("工作日历 · {}", day_kind.label())),
                )
                .children(override_rows)
        })
        .when(!menu.from_timeline, |el| {
            el.child(context_menu_action(
                "ctx-duplicate-task",
                "复制任务".into(),
                theme.text_primary,
                theme,
                cx,
                move |this, _window, cx| {
                    this.duplicate_task(task_id, cx);
                },
            ))
            .when_some(task_group_id, |el, gid| {
                el.child(div().h(px(1.0)).mx_1().my_0p5().bg(theme.grid_line))
                    .child(context_menu_action(
                        "ctx-remove-from-group",
                        "退出该组".into(),
                        theme.text_primary,
                        theme,
                        cx,
                        move |this, _window, cx| {
                            this.remove_task_from_group(task_id, cx);
                        },
                    ))
                    .child(context_menu_action(
                        "ctx-dissolve-group-from-task",
                        "解散所在分组".into(),
                        theme.text_secondary,
                        theme,
                        cx,
                        move |this, _window, cx| {
                            this.dissolve_group(gid, cx);
                        },
                    ))
            })
        })
        .child(div().h(px(1.0)).mx_1().my_0p5().bg(theme.grid_line))
        .child(context_menu_action(
            "ctx-delete-task",
            "删除任务".into(),
            theme.danger,
            theme,
            cx,
            move |this, window, cx| {
                this.request_delete_task(task_id, window, cx);
            },
        ));

    deferred(
        anchored()
            .position(position)
            .snap_to_window_with_margin(px(8.0))
            .child(panel),
    )
    .with_priority(2)
}

fn render_group_context_menu(
    view: &WorkspaceView,
    menu: GroupContextMenu,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> impl IntoElement {
    let group_id = menu.group_id;
    let position = menu.position;
    let group = view.task_groups.iter().find(|g| g.id == group_id);
    let title: SharedString = group
        .map(|g| g.name.trim())
        .filter(|name| !name.is_empty())
        .map_or_else(|| "未命名需求组".into(), |name| name.to_string().into());
    let current_color = group.map_or(GROUP_COLORS[0], |g| g.color_hex);

    let panel = div()
        .w(px(208.0))
        .p_1p5()
        .rounded(px(10.0))
        .bg(theme.surface_elevated)
        .border_1()
        .border_color(theme.border)
        .shadow_lg()
        .flex()
        .flex_col()
        .gap_1()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|_this, _event, _window, cx| {
                cx.stop_propagation();
            }),
        )
        .child(
            div()
                .px_2()
                .py_0p5()
                .min_w_0()
                .truncate()
                .text_size(theme.font_px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_muted)
                .child(title),
        )
        .child(context_menu_action(
            "group-ctx-rename",
            "重命名需求组…".into(),
            theme.text_primary,
            theme,
            cx,
            move |this, window, cx| {
                this.begin_rename_group(group_id, window, cx);
            },
        ))
        .child(div().h(px(1.0)).mx_1().bg(theme.grid_line))
        .child(
            div()
                .px_2()
                .py_1()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(
                    div()
                        .text_size(theme.font_px(10.5))
                        .text_color(theme.text_muted)
                        .child("分组颜色"),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_1()
                        .children(GROUP_COLORS.iter().enumerate().map(|(idx, &hex)| {
                            let swatch: Hsla = rgb(hex).into();
                            let active = hex == current_color;
                            div()
                                .id(("group-color-swatch", idx))
                                .size(px(18.0))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .border_2()
                                .border_color(if active {
                                    swatch
                                } else {
                                    gpui::transparent_black()
                                })
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _event, _window, cx| {
                                        cx.stop_propagation();
                                        this.set_group_color(group_id, hex, cx);
                                    }),
                                )
                                .child(div().size(px(11.0)).rounded_full().bg(swatch))
                        })),
                ),
        )
        .child(div().h(px(1.0)).mx_1().bg(theme.grid_line))
        .child(context_menu_action(
            "group-ctx-dissolve",
            "解散分组（保留任务）".into(),
            theme.danger,
            theme,
            cx,
            move |this, _window, cx| {
                this.dissolve_group(group_id, cx);
            },
        ));

    deferred(
        anchored()
            .position(position)
            .snap_to_window_with_margin(px(8.0))
            .child(panel),
    )
    .with_priority(2)
}

pub(crate) fn render_confirm_dialog(
    dialog: &ConfirmDialog,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> impl IntoElement {
    let title = dialog.title.clone();
    let message = dialog.message.clone();
    let confirm_label = dialog.confirm_label.clone();
    deferred(
        div()
            .absolute()
            .inset_0()
            .bg(gpui::black().opacity(0.32))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _event, _window, cx| {
                    cx.stop_propagation();
                    this.cancel_confirm_dialog(cx);
                }),
            )
            .child(
                div()
                    .w(px(380.0))
                    .p_5()
                    .rounded(px(12.0))
                    .bg(theme.surface_elevated)
                    .border_1()
                    .border_color(theme.border)
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_this, _event, _window, cx| {
                            cx.stop_propagation();
                        }),
                    )
                    .child(
                        div()
                            .text_size(theme.font_px(15.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text_primary)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(theme.font_px(13.0))
                            .text_color(theme.text_secondary)
                            .child(message),
                    )
                    .child(
                        div()
                            .pt_1()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .child(
                                div()
                                    .id("confirm-cancel-btn")
                                    .h(px(28.0))
                                    .px_3()
                                    .flex()
                                    .items_center()
                                    .rounded(px(7.0))
                                    .border_1()
                                    .border_color(theme.border)
                                    .text_size(theme.font_px(13.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.text_primary)
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(theme.surface_hover))
                                    .active(move |s| s.bg(theme.surface_active))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _event, _window, cx| {
                                            cx.stop_propagation();
                                            this.cancel_confirm_dialog(cx);
                                        }),
                                    )
                                    .child("取消"),
                            )
                            .child(
                                div()
                                    .id("confirm-accept-btn")
                                    .h(px(28.0))
                                    .px_3()
                                    .flex()
                                    .items_center()
                                    .rounded(px(7.0))
                                    .bg(theme.danger)
                                    .text_size(theme.font_px(13.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.on_accent)
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(theme.danger.opacity(0.86)))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _event, _window, cx| {
                                            cx.stop_propagation();
                                            this.accept_confirm_dialog(cx);
                                        }),
                                    )
                                    .child(confirm_label),
                            ),
                    ),
            ),
    )
    .with_priority(10)
}

fn filter_chip(
    id: (&'static str, usize),
    label: String,
    selected: bool,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
    action: impl Fn(&mut WorkspaceView, &mut Context<'_, WorkspaceView>) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(24.0))
        .px_2()
        .rounded(px(5.0))
        .flex()
        .items_center()
        .gap_1()
        .border_1()
        .border_color(if selected { theme.accent } else { theme.border })
        .bg(if selected {
            theme.surface_selected
        } else {
            theme.surface
        })
        .text_size(theme.font_px(12.0))
        .text_color(if selected {
            theme.accent_text
        } else {
            theme.text_secondary
        })
        .cursor_pointer()
        .hover(move |s| s.bg(theme.surface_hover))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _event, _window, cx| {
                cx.stop_propagation();
                action(this, cx);
                cx.notify();
            }),
        )
        .child(label)
}

fn render_filter_popover(
    view: &WorkspaceView,
    position: gpui::Point<gpui::Pixels>,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> impl IntoElement {
    let assignees = view.all_assignees();
    let priority = view.filter_priority;
    let stage = view.filter_stage;
    let assignee = view.filter_assignee.clone();
    let risky_only = view.filter_risky_only;

    let mut priority_chips: Vec<Stateful<Div>> = Vec::new();
    priority_chips.push(filter_chip(
        ("filter-priority", 0),
        "全部".into(),
        priority.is_none(),
        theme,
        cx,
        |this, _cx| this.filter_priority = None,
    ));
    for (idx, option) in TaskPriority::ALL.into_iter().enumerate() {
        priority_chips.push(filter_chip(
            ("filter-priority", idx + 1),
            option.as_str().to_string(),
            priority == Some(option),
            theme,
            cx,
            move |this, _cx| this.filter_priority = Some(option),
        ));
    }

    let mut stage_chips: Vec<Stateful<Div>> = Vec::new();
    stage_chips.push(filter_chip(
        ("filter-stage", 0),
        "全部".into(),
        stage.is_none(),
        theme,
        cx,
        |this, _cx| this.filter_stage = None,
    ));
    for (idx, option) in StageKey::ALL.into_iter().enumerate() {
        stage_chips.push(filter_chip(
            ("filter-stage", idx + 1),
            option.label().to_string(),
            stage == Some(option),
            theme,
            cx,
            move |this, _cx| this.filter_stage = Some(option),
        ));
    }

    let mut assignee_chips: Vec<Stateful<Div>> = Vec::new();
    assignee_chips.push(filter_chip(
        ("filter-assignee", 0),
        "全部".into(),
        assignee.is_none(),
        theme,
        cx,
        |this, _cx| this.filter_assignee = None,
    ));
    for (idx, name) in assignees.iter().enumerate() {
        let selected = assignee
            .as_ref()
            .is_some_and(|current| current.eq_ignore_ascii_case(name));
        let value = name.clone();
        assignee_chips.push(filter_chip(
            ("filter-assignee", idx + 1),
            name.clone(),
            selected,
            theme,
            cx,
            move |this, _cx| this.filter_assignee = Some(value.clone()),
        ));
    }

    deferred(
        anchored()
            .position(position)
            .snap_to_window_with_margin(px(8.0))
            .child(
                div()
                    .id("filter-menu-popover")
                    .w(px(272.0))
                    .max_h(px(420.0))
                    .overflow_y_scroll()
                    .restrict_scroll_to_axis()
                    .p_2p5()
                    .rounded(px(10.0))
                    .bg(theme.surface_elevated)
                    .border_1()
                    .border_color(theme.border)
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_this, _event, _window, cx| {
                            cx.stop_propagation();
                        }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(theme.font_px(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.text_primary)
                                    .child("筛选任务"),
                            )
                            .when(view.filters_active(), |el| {
                                el.child(
                                    div()
                                        .id("filter-clear-btn")
                                        .h(px(24.0))
                                        .px_2()
                                        .flex()
                                        .items_center()
                                        .rounded(px(5.0))
                                        .text_size(theme.font_px(11.0))
                                        .text_color(theme.accent_text)
                                        .cursor_pointer()
                                        .hover(move |s| s.bg(theme.surface_hover))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _event, _window, cx| {
                                                cx.stop_propagation();
                                                this.clear_task_filters(cx);
                                            }),
                                        )
                                        .child("清除筛选"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(theme.font_px(11.0))
                                    .text_color(theme.text_muted)
                                    .child("优先级"),
                            )
                            .child(div().flex().flex_wrap().gap_1().children(priority_chips)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(theme.font_px(11.0))
                                    .text_color(theme.text_muted)
                                    .child("当前阶段"),
                            )
                            .child(div().flex().flex_wrap().gap_1().children(stage_chips)),
                    )
                    .when(!assignees.is_empty(), |el| {
                        el.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_size(theme.font_px(11.0))
                                        .text_color(theme.text_muted)
                                        .child("负责人"),
                                )
                                .child(div().flex().flex_wrap().gap_1().children(assignee_chips)),
                        )
                    })
                    .child(
                        div()
                            .id("filter-risky-toggle")
                            .h(px(28.0))
                            .px_2()
                            .rounded(px(5.0))
                            .flex()
                            .items_center()
                            .justify_between()
                            .border_1()
                            .border_color(theme.border)
                            .text_size(theme.font_px(12.0))
                            .text_color(theme.text_primary)
                            .cursor_pointer()
                            .hover(move |s| s.bg(theme.surface_hover))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _event, _window, cx| {
                                    cx.stop_propagation();
                                    this.filter_risky_only = !this.filter_risky_only;
                                    cx.notify();
                                }),
                            )
                            .child("仅看延期风险")
                            .child(
                                div()
                                    .text_size(theme.font_px(12.0))
                                    .text_color(if risky_only {
                                        theme.accent_text
                                    } else {
                                        gpui::transparent_black()
                                    })
                                    .child("✓"),
                            ),
                    ),
            ),
    )
    .with_priority(4)
}

fn render_detail_field(label: &'static str, value: SharedString, color: Hsla, theme: Theme) -> Div {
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

fn empty_cell(width: f32, theme: Theme) -> Div {
    div()
        .w(px(width))
        .h_full()
        .flex_shrink_0()
        .border_r_1()
        .border_color(theme.grid_line)
}

fn compute_month_spans(timeline_start: SimpleDate, total_days: usize) -> Vec<(i32, u8, usize)> {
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

fn render_empty_timeline_row(
    timeline_start: SimpleDate,
    total_days: usize,
    day_width: f32,
    today: SimpleDate,
    release_date: Option<SimpleDate>,
    calendar: &WorkCalendar,
    project_scope: WorkScope,
    theme: Theme,
) -> Div {
    let release_color: Hsla = theme.release.fill;

    if day_width < 12.0 {
        let month_spans = compute_month_spans(timeline_start, total_days);
        let today_x = {
            let offset = timeline_start.days_between(today);
            (offset >= 0 && usize::try_from(offset).is_ok_and(|o| o < total_days))
                .then(|| (f32_from_i64(offset) + 0.5) * day_width - 0.75)
        };
        let release_x = release_date.and_then(|date| {
            let offset = timeline_start.days_between(date);
            (offset >= 0 && usize::try_from(offset).is_ok_and(|o| o < total_days)).then(|| {
                let shift = if date == today { 2.5 } else { -0.75 };
                (f32_from_i64(offset) + 0.5) * day_width + shift
            })
        });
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
            .when_some(release_x, |el, x| {
                el.child(
                    div()
                        .absolute()
                        .top_0()
                        .left(px(x))
                        .w(px(1.5))
                        .h_full()
                        .bg(release_color.opacity(0.55)),
                )
            });
    }

    div()
        .size_full()
        .flex()
        .children((0..total_days).map(|offset| {
            let date = timeline_start.add_days(i64::try_from(offset).unwrap_or(0));
            let is_today = date == today;
            let is_release = release_date == Some(date);
            let day_kind = calendar.day_kind(date, project_scope);
            let day_tint = (!is_today && !is_release)
                .then(|| theme.day_kind_bg(&day_kind))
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
                .when(is_week_start && day_width >= 12.0, |el| {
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

#[allow(clippy::too_many_arguments)]
fn render_timeline_header(
    timeline_start: SimpleDate,
    total_days: usize,
    day_width: f32,
    today: SimpleDate,
    timeline_scroll_left: f32,
    release: Option<&ProjectReleaseMilestone>,
    calendar: &WorkCalendar,
    project_scope: WorkScope,
    theme: Theme,
) -> Div {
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
    let release_flag = release.and_then(|milestone| {
        let offset = timeline_start.days_between(milestone.date);
        if offset >= 0 && usize::try_from(offset).is_ok_and(|o| o < total_days) {
            let x = (f32_from_i64(offset) + 0.5) * day_width;
            Some((x, milestone.label.clone()))
        } else {
            None
        }
    });

    let bottom_row = if is_day_scale {
        div()
            .flex_1()
            .flex()
            .children((0..total_days).map(|offset| {
                let date = timeline_start.add_days(i64::try_from(offset).unwrap_or(0));
                let is_today = date == today;
                let is_release = release.is_some_and(|m| m.date == date);
                let day_kind = calendar.day_kind(date, project_scope);
                let day_tint = (!is_today && !is_release)
                    .then(|| theme.day_kind_bg(&day_kind))
                    .flatten();
                let wd = WEEKDAY_LABELS
                    .get(usize::from(date.weekday_monday_zero()))
                    .copied()
                    .unwrap_or("");
                let label = format!("{:02} {wd}", date.day());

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
                                match &day_kind {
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
        let mut week_spans: Vec<(SimpleDate, SimpleDate, usize, bool)> = Vec::new();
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
        .h(px(header_height_with_track(release.is_some())))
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
        .when_some(release_flag, |el, (x, label)| {
            el.child(
                div()
                    .relative()
                    .h(px(MILESTONE_TRACK_HEIGHT))
                    .w_full()
                    .border_t_1()
                    .border_color(theme.grid_line)
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left(px(x))
                            .w(px(1.5))
                            .bg(release_fill.opacity(0.55)),
                    )
                    .child(
                        div()
                            .absolute()
                            .top(px(1.0))
                            .left(px((x - 10.0).max(4.0)))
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
                            .child(label),
                    ),
            )
        })
}

#[allow(clippy::too_many_arguments)]
fn render_timeline_row(
    view: &WorkspaceView,
    task: &GanttTask,
    timeline_start: SimpleDate,
    total_days: usize,
    day_width: f32,
    today: SimpleDate,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Stateful<Div> {
    let task_id = task.id;
    let raw_id = u64::try_from(task_id.as_i64()).unwrap_or(0);
    let is_selected = view.is_task_selected(task_id);
    let highlighted_cell_date = view
        .date_cell_menu
        .filter(|menu| menu.task_id == task_id)
        .map(|menu| menu.date)
        .or_else(|| {
            view.expected_marker_drag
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
        .bar_drag
        .filter(|drag| drag.task_id == task_id && can_drag_bar);
    let stage_drag_preview = view.stage_drag.filter(|drag| drag.task_id == task_id);

    // Apply live drag previews onto a lightweight task clone so bar bounds,
    // stage spans, and wait blocks stay in exact sync while dragging.
    let preview_task_owned: Option<GanttTask> =
        if drag_preview.is_some() || stage_drag_preview.is_some() {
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

    let start_offset = timeline_start.days_between(bar_start_date).max(0);
    let duration = bar_start_date.days_between(bar_end_date) + 1;
    // The capsule extends 5px beyond the date range on both sides so its inner
    // blocks keep a symmetric gap from the border and the left accent rail.
    let bar_left = f32_from_i64(start_offset) * day_width - GANTT_BAR_PADDING_X;
    let bar_width = (f32_from_i64(duration) * day_width + GANTT_BAR_PADDING_X * 2.0).max(20.0);
    let fill_width = bar_width * (f32::from(task.status.progress_percent()) / 100.0);

    let bar_label: SharedString = if task.assignees.is_empty() {
        format!("[{}] {}", task.priority.as_str(), task.title).into()
    } else {
        format!(
            "[{}] {} · {}",
            task.priority.as_str(),
            task.title,
            format_assignees(&task.assignees)
        )
        .into()
    };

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
    let fills = if has_pipeline_segments {
        build_pipeline_fills(
            effective_task,
            &view.calendar,
            bar_start_date,
            bar_left,
            visible_left,
            timeline_start,
            day_width,
            today,
            &view.timeline_origin_x,
            theme,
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
    let task_override_overlays: Vec<Div> = view
        .calendar_overrides
        .iter()
        .filter(|item| item.task_id == Some(task_id))
        .filter_map(|item| {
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
                            this.begin_task_cell_edit(
                                task_id,
                                EditableField::Title,
                                None,
                                window,
                                cx,
                            );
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
                    .when(inline_bar_label, |el| {
                        el.child(
                            div()
                                .relative()
                                .w_full()
                                .h_full()
                                .pl_2p5()
                                .pr_2()
                                .flex()
                                .items_center()
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .text_size(theme.font_px(12.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme.text_primary)
                                        .truncate()
                                        .child(bar_label),
                                ),
                        )
                    })
                    .child(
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
                .when(show_outside_title, |el| {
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
        .when(show_outside_title, |el| {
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
                    .on_drop(
                        cx.listener(move |this, dragged: &DraggedGroup, _window, cx| {
                            this.reorder_group(dragged.group_id, task_id, false, cx);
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
                    .on_drop(
                        cx.listener(move |this, dragged: &DraggedGroup, _window, cx| {
                            this.reorder_group(dragged.group_id, task_id, true, cx);
                        }),
                    ),
            )
        })
}

#[allow(clippy::cast_possible_truncation)]
fn timeline_date_at_x(
    content_origin_x: f32,
    x: f32,
    timeline_start: SimpleDate,
    day_width: f32,
) -> SimpleDate {
    let offset = ((x - content_origin_x) / day_width).floor() as i64;
    timeline_start.add_days(offset)
}

fn expected_status_color_and_glow(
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
    today: SimpleDate,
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

fn render_expected_delivery_markers(
    view: &WorkspaceView,
    task: &GanttTask,
    timeline_start: SimpleDate,
    total_days: usize,
    day_width: f32,
    today: SimpleDate,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Vec<Stateful<Div>> {
    let task_id = task.id;
    let mut entries: Vec<(usize, SimpleDate)> = Vec::new();
    for (stage_index, stage) in task.stages.iter().enumerate() {
        if stage.skipped {
            continue;
        }
        let Some(planned) = stage.planned_end else {
            continue;
        };
        let display_date = view
            .expected_marker_drag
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

fn compute_pipeline_bar_bounds(task: &GanttTask, today: SimpleDate) -> (SimpleDate, SimpleDate) {
    let mut start = task.start_date;
    let mut end = task.end_date.max(task.start_date);
    for stage in &task.stages {
        if stage.skipped {
            continue;
        }
        if let Some(ready) = stage.ready_date() {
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
struct StageActiveSpan {
    start_day: f32,
    end_day_exclusive: f32,
}

/// Computes fractional day spans for active stage blocks.
///
/// A stage's start and end dates are both inclusive. Normally each stage owns
/// whole day cells, but when the next stage starts on the same day the previous
/// one ends, both stages include that boundary day; that shared cell is split
/// evenly between them so every adjacent block keeps the same visual gutter.
fn stage_active_spans(
    task: &GanttTask,
    bar_start: SimpleDate,
    today: SimpleDate,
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

#[allow(clippy::too_many_arguments)]
fn build_pipeline_fills(
    task: &GanttTask,
    calendar: &WorkCalendar,
    bar_start: SimpleDate,
    bar_left: f32,
    visible_left: f32,
    timeline_start: SimpleDate,
    day_width: f32,
    today: SimpleDate,
    origin_x: &Rc<Cell<f32>>,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Vec<Stateful<Div>> {
    let white: Hsla = theme.on_accent;
    let task_id = task.id;
    let active_spans = stage_active_spans(task, bar_start, today);
    let mut views: Vec<Stateful<Div>> = Vec::new();
    for (stage_index, stage) in task.stages.iter().enumerate() {
        if stage.skipped {
            continue;
        }

        if let Some(ready) = stage.ready_date() {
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
                    + GANTT_BAR_PADDING_X
                    + SEGMENT_INSET_X;
                let width =
                    (f32_from_i64(calendar_days) * day_width - SEGMENT_INSET_X * 2.0).max(4.0);
                let clipped_left = (visible_left - (bar_left + left)).max(0.0);
                let visible_width = (width - clipped_left).max(0.0);
                let (wait_label, is_compact_wait): (Option<String>, bool) = if workdays <= 0 {
                    (None, true)
                } else if visible_width >= 64.0 {
                    (Some(format!("等待{workdays}天")), false)
                } else if visible_width >= 40.0 {
                    (Some(format!("等{workdays}天")), clipped_left == 0.0)
                } else {
                    (None, true)
                };
                let wait_label_pad_left = clipped_left + 6.0;
                let stage_id = stage.id;
                let fill_id = u64::try_from(stage_id.as_i64()).unwrap_or(0);
                let origin_cell = Rc::clone(origin_x);
                views.push(
                    div()
                        .id(("wait-fill", fill_id))
                        .absolute()
                        .top(px(2.0))
                        .left(px(left))
                        .w(px(width))
                        .h(px(20.0))
                        .rounded(px(4.0))
                        .bg(theme.warning.fill.opacity(if rest_only {
                            if theme.is_dark { 0.05 } else { 0.035 }
                        } else if theme.is_dark {
                            0.16
                        } else {
                            0.12
                        }))
                        .border_1()
                        .border_dashed()
                        .border_color(theme.warning.text.opacity(if rest_only {
                            0.26
                        } else {
                            0.58
                        }))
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
                            el.child(
                                div()
                                    .when(!is_compact_wait, |d| {
                                        d.w_full()
                                            .min_w_0()
                                            .pl(px(wait_label_pad_left))
                                            .pr_1()
                                            .truncate()
                                    })
                                    .when(is_compact_wait, |d| d.px_1().whitespace_nowrap())
                                    .text_size(theme.font_px(11.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.warning.text)
                                    .child(text),
                            )
                        }),
                );
            }
        }

        if let Some(span) = active_spans.get(stage_index).copied().flatten() {
            let left = span.start_day * day_width + GANTT_BAR_PADDING_X + SEGMENT_INSET_X;
            let width = ((span.end_day_exclusive - span.start_day) * day_width
                - SEGMENT_INSET_X * 2.0)
                .max(4.0);
            let stage_color: Hsla = theme.stage_pair(stage.stage_key).fill;
            let is_active = stage.state() == StageState::InProgress;
            let stage_id = stage.id;
            let fill_id = u64::try_from(stage_id.as_i64()).unwrap_or(0);
            let origin_cell = Rc::clone(origin_x);
            let mut block = div()
                .id(("stage-fill", fill_id))
                .absolute()
                .top(px(2.0))
                .left(px(left))
                .w(px(width))
                .h(px(20.0))
                .rounded(px(4.0))
                .bg(if is_active {
                    stage_color
                } else {
                    stage_color.opacity(0.76)
                })
                .border_1()
                .border_color(if is_active {
                    white.opacity(0.88)
                } else {
                    white.opacity(0.14)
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
            let clipped_left = (visible_left - (bar_left + left)).max(0.0);
            let visible_width = (width - clipped_left).max(0.0);
            if visible_width >= 46.0 {
                let label: SharedString = if is_active {
                    format!("{}中", stage.stage_key.label()).into()
                } else {
                    stage.stage_key.label().to_string().into()
                };
                block = block.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .pl(px(clipped_left + 6.0))
                        .pr_1()
                        .truncate()
                        .text_size(theme.font_px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(white)
                        .child(label),
                );
            }
            views.push(block);
        }
    }
    views
}

fn render_timeline_horizontal_scrollbar(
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
        .h(px(14.0))
        .w_full()
        .px_1()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap_2()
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
                .h(px(8.0))
                .rounded_full()
                .bg(theme.grid_line)
                .child(
                    div()
                        .id("timeline-h-scrollbar-thumb")
                        .absolute()
                        .top_0()
                        .left(gpui::relative(left_pct))
                        .w(gpui::relative(thumb_fraction))
                        .h(px(8.0))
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

#[allow(clippy::too_many_arguments)]
fn render_calendar_track(
    view: &WorkspaceView,
    timeline_start: SimpleDate,
    total_days: usize,
    day_width: f32,
    timeline_scroll_left: f32,
    pane_width: f32,
    theme: Theme,
) -> Div {
    let project_scope = WorkScope::project(view.selected_project_id.unwrap_or(ProjectId(0)));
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

    let total_w = f32_from_usize(total_days) * day_width;
    let visible_left = (-timeline_scroll_left).max(0.0);
    let legend_item = |label: &'static str, color: Hsla, theme: Theme| {
        div()
            .flex()
            .items_center()
            .gap_1()
            .child(div().size(px(6.0)).rounded_full().bg(color))
            .child(
                div()
                    .whitespace_nowrap()
                    .text_size(theme.font_px(10.0))
                    .text_color(theme.text_secondary)
                    .child(label),
            )
    };

    div()
        .h(px(CALENDAR_TRACK_HEIGHT))
        .w_full()
        .flex_shrink_0()
        .flex()
        .when(!view.calendar_only, |el| {
            el.child(
                div()
                    .w(px(pane_width))
                    .h_full()
                    .flex_shrink_0()
                    .bg(theme.surface)
                    .border_t_1()
                    .border_r_1()
                    .border_color(theme.border)
                    .px_2p5()
                    .flex()
                    .items_center()
                    .gap_2()
                    .overflow_hidden()
                    .child(
                        div()
                            .whitespace_nowrap()
                            .text_size(theme.font_px(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text_muted)
                            .child("节假日"),
                    )
                    .when(pane_width >= 300.0, |el| {
                        el.child(legend_item("休", theme.holiday.fill, theme))
                            .child(legend_item("班", theme.makeup.fill, theme))
                            .child(legend_item("加班", theme.overtime.fill, theme))
                    }),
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
                .border_t_1()
                .border_color(theme.grid_line)
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left(px(timeline_scroll_left))
                        .w(px(total_w))
                        .h_full()
                        .children(spans.iter().enumerate().filter_map(|(index, span)| {
                            render_calendar_span(
                                index,
                                span,
                                timeline_start,
                                total_days,
                                day_width,
                                visible_left,
                                theme,
                            )
                        })),
                ),
        )
}

#[allow(clippy::too_many_arguments)]
fn render_calendar_span(
    index: usize,
    span: &CalendarSpan,
    timeline_start: SimpleDate,
    total_days: usize,
    day_width: f32,
    visible_left: f32,
    theme: Theme,
) -> Option<Stateful<Div>> {
    let start_offset = timeline_start.days_between(span.start);
    let end_offset = timeline_start.days_between(span.end);
    let total = i64::try_from(total_days).unwrap_or(i64::MAX);
    if end_offset < 0 || start_offset >= total {
        return None;
    }
    let x = f32_from_i64(start_offset.max(0)) * day_width;
    let width = (f32_from_i64(span.calendar_days()) * day_width).max(day_width);
    let pair = theme.calendar_span_pair(span.kind);
    let is_single = span.calendar_days() == 1;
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
                    .when(is_event, |el| {
                        el.border_1()
                            .border_color(pair.text.opacity(0.65))
                            .bg(theme.sidebar)
                    })
                    .when(!is_event, |el| el.bg(pair.fill))
                    .flex()
                    .items_center()
                    .justify_center()
                    .whitespace_nowrap()
                    .text_size(theme.font_px(10.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(if is_event { pair.text } else { theme.on_accent })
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
    let visible_width = (width - clipped_left).max(0.0);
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
        let label_layer = if clipped_left > 0.0 {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(clipped_left))
                .w(px(visible_width))
                .flex()
                .items_center()
                .pl(px(6.0))
                .child(label_chip)
        } else {
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(label_chip)
        };
        view_el = view_el.child(label_layer);
    }
    Some(view_el)
}

fn single_day_span_label(span: &CalendarSpan, day_width: f32) -> String {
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

fn shorten_chars(value: &str, max_chars: usize) -> String {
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

fn render_stage_editor_date_field(
    editor: &StageEditState,
    field: StageEditorDateField,
    label: &'static str,
    placeholder: &'static str,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let selected = match field {
        StageEditorDateField::Start => editor.start_date,
        StageEditorDateField::End => editor.end_date,
    };
    let is_open = editor.active_date_field == Some(field);
    let display: SharedString =
        selected.map_or_else(|| placeholder.into(), |date| date.format_iso().into());
    let display_color = if selected.is_some() {
        theme.text_primary
    } else {
        theme.text_muted
    };
    let field_idx: usize = match field {
        StageEditorDateField::Start => 0,
        StageEditorDateField::End => 1,
    };

    let mut container = div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_size(theme.font_px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child(label),
        )
        .child(
            div()
                .id(("stage-editor-date-btn", field_idx))
                .h(px(32.0))
                .px_3()
                .rounded(px(7.0))
                .bg(if is_open {
                    theme.surface_selected
                } else {
                    theme.surface
                })
                .border_1()
                .border_color(if is_open { theme.accent } else { theme.border })
                .flex()
                .items_center()
                .justify_between()
                .cursor_pointer()
                .hover(move |s| s.bg(theme.surface_hover))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _event, _window, cx| {
                        cx.stop_propagation();
                        this.toggle_stage_editor_picker(field, cx);
                    }),
                )
                .child(
                    div()
                        .text_size(theme.font_px(13.0))
                        .text_color(display_color)
                        .child(display),
                )
                .child(
                    div()
                        .text_size(theme.font_px(11.0))
                        .text_color(theme.text_muted)
                        .child("▾"),
                ),
        );
    if is_open {
        container = container.child(render_stage_editor_calendar(editor, field, theme, cx));
    }
    container
}

fn render_stage_editor_calendar(
    editor: &StageEditState,
    field: StageEditorDateField,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let view_month = editor.picker_month.first_of_month();
    let leading_days = i64::from(view_month.weekday_monday_zero());
    let grid_start = view_month.add_days(-leading_days);
    let today = SimpleDate::today();
    let selected = match field {
        StageEditorDateField::Start => editor.start_date,
        StageEditorDateField::End => editor.end_date,
    };
    let min_date = match field {
        StageEditorDateField::End => editor.start_date,
        StageEditorDateField::Start => None,
    };
    let allow_clear = matches!(field, StageEditorDateField::End);
    let field_idx: usize = match field {
        StageEditorDateField::Start => 0,
        StageEditorDateField::End => 1,
    };
    let today_disabled = min_date.is_some_and(|min| today < min);
    let weeks: Vec<Vec<SimpleDate>> = (0..6)
        .map(|week| {
            (0..7)
                .map(|day| grid_start.add_days(week * 7 + day))
                .collect()
        })
        .collect();

    div()
        .w_full()
        .p_2()
        .rounded(px(8.0))
        .bg(theme.background)
        .border_1()
        .border_color(theme.border)
        .flex()
        .flex_col()
        .gap_1p5()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .id(("stage-cal-prev", field_idx))
                        .size(px(24.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(5.0))
                        .text_size(theme.font_px(15.0))
                        .text_color(theme.text_secondary)
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.surface_hover))
                        .active(move |s| s.bg(theme.surface_active))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _event, _window, cx| {
                                cx.stop_propagation();
                                this.shift_stage_editor_picker_month(-1, cx);
                            }),
                        )
                        .child("‹"),
                )
                .child(
                    div()
                        .text_size(theme.font_px(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_primary)
                        .child(format!(
                            "{:04}-{:02}",
                            view_month.year(),
                            view_month.month()
                        )),
                )
                .child(
                    div()
                        .id(("stage-cal-next", field_idx))
                        .size(px(24.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(5.0))
                        .text_size(theme.font_px(15.0))
                        .text_color(theme.text_secondary)
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.surface_hover))
                        .active(move |s| s.bg(theme.surface_active))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _event, _window, cx| {
                                cx.stop_propagation();
                                this.shift_stage_editor_picker_month(1, cx);
                            }),
                        )
                        .child("›"),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .children(WEEKDAY_LABELS.iter().map(|label| {
                    div()
                        .flex_1()
                        .h(px(22.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(theme.font_px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_muted)
                        .child(*label)
                })),
        )
        .children(weeks.into_iter().enumerate().map(|(w_idx, week)| {
            div()
                .flex()
                .items_center()
                .children(week.into_iter().enumerate().map(|(d_idx, day)| {
                    let in_month = day.month() == view_month.month();
                    let is_selected = selected == Some(day);
                    let is_today = day == today;
                    let is_disabled = min_date.is_some_and(|min| day < min);
                    let cell_key = field_idx
                        .saturating_mul(100)
                        .saturating_add(w_idx * 7 + d_idx);
                    div()
                        .id(("stage-cal-day", cell_key))
                        .flex_1()
                        .h(px(28.0))
                        .rounded(px(6.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(theme.font_px(12.0))
                        .font_weight(if is_selected || is_today {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .bg(if is_selected {
                            theme.accent_fill
                        } else {
                            gpui::transparent_black()
                        })
                        .when(is_today && !is_selected, |el| {
                            el.border_1().border_color(theme.accent)
                        })
                        .text_color(if is_selected {
                            theme.on_accent
                        } else if is_disabled {
                            theme.border
                        } else if in_month {
                            theme.text_primary
                        } else {
                            theme.text_muted
                        })
                        .when(!is_disabled, |el| {
                            el.cursor_pointer()
                                .hover(move |s| {
                                    if is_selected {
                                        s.bg(theme.accent_fill_hover)
                                    } else {
                                        s.bg(theme.surface_hover)
                                    }
                                })
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _event, _window, cx| {
                                        cx.stop_propagation();
                                        this.pick_stage_editor_date(field, Some(day), cx);
                                    }),
                                )
                        })
                        .child(format!("{}", day.day()))
                }))
        }))
        .child(
            div()
                .pt_1()
                .border_t_1()
                .border_color(theme.grid_line)
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .id(("stage-cal-today", field_idx))
                        .h(px(24.0))
                        .px_2()
                        .flex()
                        .items_center()
                        .rounded(px(5.0))
                        .text_size(theme.font_px(12.0))
                        .text_color(if today_disabled {
                            theme.border
                        } else {
                            theme.accent_text
                        })
                        .when(!today_disabled, |el| {
                            el.cursor_pointer()
                                .hover(move |s| s.bg(theme.surface_hover))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _event, _window, cx| {
                                        cx.stop_propagation();
                                        this.pick_stage_editor_date(field, Some(today), cx);
                                    }),
                                )
                        })
                        .child("今天"),
                )
                .when(allow_clear, |el| {
                    el.child(
                        div()
                            .id(("stage-cal-clear", field_idx))
                            .h(px(24.0))
                            .px_2()
                            .flex()
                            .items_center()
                            .rounded(px(5.0))
                            .text_size(theme.font_px(12.0))
                            .text_color(theme.text_muted)
                            .cursor_pointer()
                            .hover(move |s| s.bg(theme.surface_hover).text_color(theme.danger))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _event, _window, cx| {
                                    cx.stop_propagation();
                                    this.pick_stage_editor_date(field, None, cx);
                                }),
                            )
                            .child("清除"),
                    )
                }),
        )
}

fn render_stage_editor(
    editor: &StageEditState,
    calendar: &WorkCalendar,
    project_id: ProjectId,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> impl IntoElement {
    let field =
        |label: &'static str, input: gpui::Entity<crate::text_input::TextInput>, theme: Theme| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_size(theme.font_px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_muted)
                        .child(label),
                )
                .child(input)
        };

    deferred(
        div()
            .absolute()
            .inset_0()
            .bg(gpui::black().opacity(0.32))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _event, _window, cx| {
                    cx.stop_propagation();
                    this.submit_stage_editor(cx);
                }),
            )
            .child(
                div()
                    .w(px(360.0))
                    .p_5()
                    .rounded(px(12.0))
                    .bg(theme.surface_elevated)
                    .border_1()
                    .border_color(theme.border)
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_this, _event, _window, cx| {
                            cx.stop_propagation();
                        }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_size(theme.font_px(15.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.text_primary)
                                    .child(format!("编辑「{}」阶段", editor.stage_label)),
                            )
                            .child(
                                div()
                                    .text_size(theme.font_px(11.0))
                                    .text_color(theme.text_muted)
                                    .child("可指定该阶段负责人，或调整起止日期、等待与备注"),
                            ),
                    )
                    .child(render_stage_editor_assignees_section(editor, theme, cx))
                    .child(render_stage_editor_date_field(
                        editor,
                        StageEditorDateField::Start,
                        "开始日期",
                        "选择开始日期",
                        theme,
                        cx,
                    ))
                    .child(render_stage_editor_date_field(
                        editor,
                        StageEditorDateField::End,
                        "结束日期",
                        "未结束（进行中）",
                        theme,
                        cx,
                    ))
                    .when_some(editor.ready_date, |el, ready_date| {
                        el.child(render_stage_editor_wait_section(
                            editor, ready_date, calendar, project_id, theme,
                        ))
                    })
                    .child(field("备注", editor.note_input.clone(), theme))
                    .when_some(editor.error.clone(), |el, error| {
                        el.child(
                            div()
                                .px_2p5()
                                .py_1p5()
                                .rounded(px(6.0))
                                .bg(theme.danger.opacity(0.12))
                                .text_size(theme.font_px(12.0))
                                .text_color(theme.danger)
                                .child(error),
                        )
                    })
                    .child(
                        div()
                            .pt_1()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .id("stage-editor-delete-btn")
                                    .h(px(28.0))
                                    .px_3()
                                    .flex()
                                    .items_center()
                                    .rounded(px(7.0))
                                    .border_1()
                                    .border_color(theme.danger.opacity(0.45))
                                    .text_size(theme.font_px(13.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.danger)
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(theme.danger.opacity(0.1)))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _event, window, cx| {
                                            cx.stop_propagation();
                                            this.request_delete_stage_from_editor(window, cx);
                                        }),
                                    )
                                    .child("删除阶段"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id("stage-editor-cancel-btn")
                                            .h(px(28.0))
                                            .px_3()
                                            .flex()
                                            .items_center()
                                            .rounded(px(7.0))
                                            .border_1()
                                            .border_color(theme.border)
                                            .text_size(theme.font_px(13.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme.text_primary)
                                            .cursor_pointer()
                                            .hover(move |s| s.bg(theme.surface_hover))
                                            .active(move |s| s.bg(theme.surface_active))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _event, _window, cx| {
                                                    cx.stop_propagation();
                                                    this.close_stage_editor(cx);
                                                }),
                                            )
                                            .child("取消"),
                                    )
                                    .child(
                                        div()
                                            .id("stage-editor-save-btn")
                                            .h(px(28.0))
                                            .px_3()
                                            .flex()
                                            .items_center()
                                            .rounded(px(7.0))
                                            .bg(theme.accent_fill)
                                            .text_size(theme.font_px(13.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme.on_accent)
                                            .cursor_pointer()
                                            .hover(move |s| s.bg(theme.accent_fill_hover))
                                            .active(move |s| s.bg(theme.accent_fill_active))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _event, _window, cx| {
                                                    cx.stop_propagation();
                                                    this.submit_stage_editor(cx);
                                                }),
                                            )
                                            .child("保存"),
                                    ),
                            ),
                    ),
            ),
    )
    .with_priority(4)
}

fn render_stage_editor_assignees_section(
    editor: &StageEditState,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let selected_assignees = flux_core::parse_assignees(editor.assignees_input.read(cx).value());
    let has_chips = !editor.task_assignees.is_empty();

    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(theme.font_px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_muted)
                        .child("阶段负责人（选填）"),
                )
                .when(!selected_assignees.is_empty(), |el| {
                    el.child(
                        div()
                            .id("stage-editor-clear-assignees")
                            .text_size(theme.font_px(11.0))
                            .text_color(theme.text_muted)
                            .cursor_pointer()
                            .hover(move |s| s.text_color(theme.text_primary))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _event, _window, cx| {
                                    cx.stop_propagation();
                                    if let Some(ed) = this.stage_editor.as_ref() {
                                        let input = ed.assignees_input.clone();
                                        input.update(cx, |ti, cx| ti.set_value("", cx));
                                        cx.notify();
                                    }
                                }),
                            )
                            .child("清空"),
                    )
                }),
        )
        .child(editor.assignees_input.clone())
        .when(has_chips, |el| {
            el.child(
                div()
                    .pt_0p5()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .text_size(theme.font_px(10.5))
                            .text_color(theme.text_muted)
                            .child("快捷选择:"),
                    )
                    .children(editor.task_assignees.iter().enumerate().map(|(idx, name)| {
                        let is_picked = selected_assignees
                            .iter()
                            .any(|existing| existing.eq_ignore_ascii_case(name));
                        let name_owned = name.clone();
                        div()
                            .id(("stage-assignee-chip", idx))
                            .px_2()
                            .py_0p5()
                            .rounded_full()
                            .border_1()
                            .border_color(if is_picked {
                                theme.accent.opacity(0.6)
                            } else {
                                theme.border
                            })
                            .bg(if is_picked {
                                theme.accent.opacity(0.14)
                            } else {
                                theme.surface
                            })
                            .text_size(theme.font_px(11.0))
                            .font_weight(if is_picked {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if is_picked {
                                theme.accent
                            } else {
                                theme.text_secondary
                            })
                            .cursor_pointer()
                            .hover(move |s| {
                                s.bg(if is_picked {
                                    theme.accent.opacity(0.22)
                                } else {
                                    theme.surface_hover
                                })
                            })
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _event, _window, cx| {
                                    cx.stop_propagation();
                                    this.toggle_stage_editor_assignee(name_owned.clone(), cx);
                                }),
                            )
                            .child(name.clone())
                    })),
            )
        })
}

fn render_stage_editor_wait_section(
    editor: &StageEditState,
    ready_date: SimpleDate,
    calendar: &WorkCalendar,
    project_id: ProjectId,
    theme: Theme,
) -> Div {
    let today = SimpleDate::today();
    let scope = WorkScope::task(project_id, editor.task_id);
    let wait_days = match editor.start_date {
        Some(started) => {
            calendar.workdays_inclusive(ready_date.add_days(1), started.add_days(-1), scope)
        }
        None => calendar.workdays_inclusive(ready_date.add_days(1), today, scope),
    };
    let status = if editor.start_date.is_some() {
        if wait_days > 0 {
            format!("已结束 · 等待 {wait_days} 个工作日")
        } else {
            "休息间隔 · 无工作日等待".to_string()
        }
    } else if wait_days > 0 {
        format!("等待中 · 已等待 {wait_days} 个工作日")
    } else {
        "休息间隔 · 无工作日等待".to_string()
    };
    div()
        .pt_2()
        .border_t_1()
        .border_color(theme.grid_line)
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
                        .text_size(theme.font_px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_muted)
                        .child("等待信息"),
                )
                .child(
                    div()
                        .text_size(theme.font_px(11.0))
                        .text_color(theme.text_secondary)
                        .child(status),
                ),
        )
        .child(
            div()
                .text_size(theme.font_px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child("等待原因"),
        )
        .child(editor.wait_input.clone())
        .child(
            div()
                .text_size(theme.font_px(11.0))
                .text_color(theme.text_muted)
                .child("可选，用一句话说明等待原因"),
        )
}

fn render_stage_wait_editor(
    editor: &StageWaitEditState,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> impl IntoElement {
    let today = SimpleDate::today();
    let wait_start = editor.ready_date.add_days(1);
    let range_text = match editor.started_date {
        Some(started) => {
            if editor.wait_days > 0 {
                format!(
                    "{} ~ {} · {} 天",
                    wait_start.format_iso(),
                    started.add_days(-1).format_iso(),
                    editor.wait_days
                )
            } else {
                format!(
                    "{} 结束，{} 开始 · 无工作日等待（仅跨越非工作日）",
                    editor.ready_date.format_iso(),
                    started.format_iso()
                )
            }
        }
        None => {
            if editor.wait_days > 0 {
                format!(
                    "{} ~ {} · 已等待 {} 个工作日",
                    wait_start.format_iso(),
                    today.format_iso(),
                    editor.wait_days
                )
            } else {
                format!(
                    "{} 就绪 · 等待中（仅跨越非工作日）",
                    editor.ready_date.format_iso()
                )
            }
        }
    };

    let body = div()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .text_size(theme.font_px(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_primary)
                        .child("编辑等待信息"),
                )
                .child(
                    div()
                        .text_size(theme.font_px(11.0))
                        .text_color(theme.text_muted)
                        .child(format!("阶段：{}", editor.stage_label)),
                ),
        )
        .child(
            div()
                .px_2p5()
                .py_2()
                .rounded(px(8.0))
                .bg(theme.background)
                .border_1()
                .border_color(theme.grid_line)
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .text_size(theme.font_px(11.0))
                        .text_color(theme.text_muted)
                        .child("等待区间"),
                )
                .child(
                    div()
                        .text_size(theme.font_px(13.0))
                        .text_color(theme.text_primary)
                        .child(range_text),
                ),
        )
        .child(
            div()
                .text_size(theme.font_px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child("等待原因"),
        )
        .child(editor.input.clone())
        .child(
            div()
                .text_size(theme.font_px(11.0))
                .text_color(theme.text_muted)
                .child("可选，用一句话说明等待原因"),
        )
        .child(
            div()
                .pt_1()
                .flex()
                .items_center()
                .justify_end()
                .gap_2()
                .child(
                    div()
                        .id("wait-editor-cancel-btn")
                        .h(px(28.0))
                        .px_3()
                        .flex()
                        .items_center()
                        .rounded(px(7.0))
                        .border_1()
                        .border_color(theme.border)
                        .text_size(theme.font_px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_primary)
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.surface_hover))
                        .active(move |s| s.bg(theme.surface_active))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _event, _window, cx| {
                                cx.stop_propagation();
                                this.close_stage_wait_editor(cx);
                            }),
                        )
                        .child("取消"),
                )
                .child(
                    div()
                        .id("wait-editor-save-btn")
                        .h(px(28.0))
                        .px_3()
                        .flex()
                        .items_center()
                        .rounded(px(7.0))
                        .bg(theme.accent_fill)
                        .text_size(theme.font_px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.on_accent)
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.accent_fill_hover))
                        .active(move |s| s.bg(theme.accent_fill_active))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _event, _window, cx| {
                                cx.stop_propagation();
                                this.submit_stage_wait_editor(cx);
                            }),
                        )
                        .child("保存"),
                ),
        );

    deferred(
        div()
            .absolute()
            .inset_0()
            .bg(gpui::black().opacity(0.32))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _event, _window, cx| {
                    cx.stop_propagation();
                    this.submit_stage_wait_editor(cx);
                }),
            )
            .child(
                div()
                    .w(px(360.0))
                    .p_5()
                    .rounded(px(12.0))
                    .bg(theme.surface_elevated)
                    .border_1()
                    .border_color(theme.border)
                    .shadow_lg()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_this, _event, _window, cx| {
                            cx.stop_propagation();
                        }),
                    )
                    .child(body),
            ),
    )
    .with_priority(4)
}

fn render_duplicate_task_dialog(
    prompt: &DuplicateTaskPrompt,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> impl IntoElement {
    let title = prompt.existing_title.clone();

    deferred(
        div()
            .absolute()
            .inset_0()
            .bg(gpui::black().opacity(0.32))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _event, _window, cx| {
                    cx.stop_propagation();
                    this.cancel_duplicate_and_locate(cx);
                }),
            )
            .child(
                div()
                    .w(px(360.0))
                    .p_5()
                    .rounded(px(12.0))
                    .bg(theme.surface_elevated)
                    .border_1()
                    .border_color(theme.border)
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_this, _event, _window, cx| {
                            cx.stop_propagation();
                        }),
                    )
                    .child(
                        div()
                            .text_size(theme.font_px(15.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text_primary)
                            .child("发现同名任务"),
                    )
                    .child(
                        div()
                            .text_size(theme.font_px(13.0))
                            .text_color(theme.text_secondary)
                            .child(format!(
                                "当前项目中已存在名为「{title}」的任务，是否继续添加？点击取消将自动定位到已有任务。"
                            )),
                    )
                    .child(
                        div()
                            .pt_2()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .child(
                                div()
                                    .id("duplicate-cancel-locate-btn")
                                    .h(px(28.0))
                                    .px_3()
                                    .flex()
                                    .items_center()
                                    .rounded(px(7.0))
                                    .border_1()
                                    .border_color(theme.border)
                                    .text_size(theme.font_px(13.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.text_primary)
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(theme.surface_hover))
                                    .active(move |s| s.bg(theme.surface_active))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _event, _window, cx| {
                                            cx.stop_propagation();
                                            this.cancel_duplicate_and_locate(cx);
                                        }),
                                    )
                                    .child("取消并定位"),
                            )
                            .child(
                                div()
                                    .id("duplicate-continue-btn")
                                    .h(px(28.0))
                                    .px_3()
                                    .flex()
                                    .items_center()
                                    .rounded(px(7.0))
                                    .bg(theme.accent_fill)
                                    .text_size(theme.font_px(13.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.on_accent)
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(theme.accent_fill_hover))
                                    .active(move |s| s.bg(theme.accent_fill_active))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _event, _window, cx| {
                                            cx.stop_propagation();
                                            this.confirm_duplicate_task(cx);
                                        }),
                                    )
                                    .child("继续添加"),
                            ),
                    ),
            ),
    )
    .with_priority(4)
}

fn render_timeline_hover_card(
    task: &GanttTask,
    calendar: &WorkCalendar,
    hovered_date: SimpleDate,
    cursor: gpui::Point<gpui::Pixels>,
    hovered_stage: Option<flux_core::StageId>,
    hovered_wait_stage: Option<flux_core::StageId>,
    hovered_expected_stage: Option<flux_core::StageId>,
    theme: Theme,
) -> impl IntoElement {
    let today = SimpleDate::today();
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
        let completed_text = stage.completed_date().map(SimpleDate::format_iso);

        let focus_box = div()
            .p_2p5()
            .rounded(px(8.0))
            .bg(status_color.opacity(0.08))
            .border_1()
            .border_color(status_color.opacity(0.24))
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
                                .bg(status_color.opacity(0.16))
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
    let dependencies: SharedString = if task.dependencies.is_empty() {
        "无".into()
    } else {
        format_assignees(&task.dependencies).into()
    };
    let at_risk = task.is_launch_at_risk();
    let launch_text: SharedString = match task.expected_launch_date {
        Some(date) if at_risk => format!("⚠ {}", date.format_iso()).into(),
        Some(date) => date.format_iso().into(),
        None => "未设置".into(),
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
        .w(px(316.0))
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
                            dependencies,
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
                                format!(
                                    "{} → {} ({}天)",
                                    task.start_date.format_short(),
                                    task.end_date.format_short(),
                                    task.duration_workdays(calendar)
                                )
                                .into(),
                                theme.text_primary,
                                theme,
                            )),
                        )
                        .child(div().flex_1().min_w_0().child(render_detail_field(
                            "预计上线",
                            launch_text,
                            if at_risk {
                                theme.danger
                            } else {
                                theme.text_primary
                            },
                            theme,
                        ))),
                ),
        );

    if !task.stages.is_empty() {
        card = card.child(
            div()
                .pt_2()
                .border_t_1()
                .border_color(theme.grid_line)
                .child(render_stage_summary_section(
                    task,
                    hovered_wait_stage,
                    calendar,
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
                    "备注",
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

fn render_expected_delivery_section(
    task: &GanttTask,
    today: SimpleDate,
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
            .pt_1p5()
            .border_t_1()
            .border_color(theme.grid_line)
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

fn render_stage_summary_section(
    task: &GanttTask,
    hovered_wait_stage: Option<flux_core::StageId>,
    calendar: &WorkCalendar,
    theme: Theme,
) -> Div {
    let today = SimpleDate::today();
    let current_id = task.current_stage().map(|stage| stage.id);
    let total_days = task_recorded_total_days(task, today, calendar);
    let total_wait_days: i64 = task
        .stages
        .iter()
        .map(|stage| stage_counted_wait_days(stage, today, calendar, task.project_id))
        .sum();
    let overtime_days = task_overtime_days(task, today, calendar);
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
            ))
            .child(stage_table_cell(
                "结束".into(),
                48.0,
                theme.text_muted,
                false,
            ))
            .child(stage_table_cell(
                "天数".into(),
                36.0,
                theme.text_muted,
                false,
            ))
            .child(stage_table_cell(
                "占比".into(),
                38.0,
                theme.text_muted,
                true,
            )),
    ];
    for stage in &task.stages {
        let state = stage.state();
        if matches!(state, StageState::Skipped) {
            continue;
        }
        if matches!(state, StageState::NotStarted) && current_id != Some(stage.id) {
            continue;
        }
        let color: Hsla = if state == StageState::Skipped {
            theme.text_muted
        } else {
            theme.stage_pair(stage.stage_key).text
        };
        let active_days = stage_counted_active_days(stage, today, calendar, task.project_id);
        let wait_days = stage_counted_wait_days(stage, today, calendar, task.project_id);
        let active_pct = format_share_percent(active_days, total_days);
        let wait_pct = format_share_percent(wait_days, total_days);
        let started_text = stage
            .started_date()
            .map_or_else(|| dash.clone(), SimpleDate::format_short);
        let completed_text = stage
            .completed_date()
            .map_or_else(|| dash.clone(), SimpleDate::format_short);
        let (start_text, end_text, days_text, pct_text, end_color, label_color) = match state {
            StageState::NotStarted => (
                dash.clone(),
                dash.clone(),
                dash.clone(),
                dash.clone(),
                theme.text_muted,
                theme.text_primary,
            ),
            StageState::Waiting => {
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
                    theme.danger,
                    theme.text_primary,
                )
            }
            StageState::InProgress => (
                started_text,
                "进行中".to_string(),
                format!("{active_days}天"),
                active_pct.unwrap_or_else(|| dash.clone()),
                theme.text_secondary,
                theme.text_primary,
            ),
            StageState::Done => (
                started_text,
                completed_text,
                format!("{active_days}天"),
                active_pct.unwrap_or_else(|| dash.clone()),
                theme.text_muted,
                theme.text_primary,
            ),
            StageState::Skipped => (
                dash.clone(),
                "已跳过".to_string(),
                dash.clone(),
                dash.clone(),
                theme.text_muted,
                theme.text_muted,
            ),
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
                .child(stage_table_cell(start_text, 38.0, theme.text_muted, false))
                .child(stage_table_cell(end_text, 48.0, end_color, false))
                .child(stage_table_cell(days_text, 36.0, theme.text_muted, false))
                .child(stage_table_cell(pct_text, 38.0, theme.text_secondary, true)),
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
                ))
                .child(stage_table_cell(
                    dash.clone(),
                    48.0,
                    theme.text_muted,
                    false,
                ))
                .child(stage_table_cell(
                    format!("{total_wait_days}天"),
                    36.0,
                    theme.text_secondary,
                    false,
                ))
                .child(stage_table_cell(wait_pct, 38.0, theme.text_secondary, true)),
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
                ))
                .child(stage_table_cell(
                    dash.clone(),
                    48.0,
                    theme.text_muted,
                    false,
                ))
                .child(stage_table_cell(
                    format!("{overtime_days}天"),
                    36.0,
                    theme.overtime.text,
                    false,
                ))
                .child(stage_table_cell(
                    overtime_pct,
                    38.0,
                    theme.text_secondary,
                    true,
                )),
        );
    }
    if let Some(hovered_id) = hovered_wait_stage
        && let Some(stage) = task
            .stages
            .iter()
            .find(|stage| stage.id == hovered_id && stage.state() != StageState::Skipped)
    {
        let wait_days = stage_counted_wait_days(stage, today, calendar, task.project_id);
        let mut parts: Vec<String> = Vec::new();
        if wait_days > 0 {
            parts.push(format!("本次等待 {wait_days}天"));
        }
        match stage.wait_reason.as_deref().map(str::trim) {
            Some(text) if !text.is_empty() => parts.push(text.to_string()),
            _ => parts.push("未记录原因".to_string()),
        }
        rows.push(
            div()
                .pl(px(13.0))
                .text_size(theme.font_px(11.0))
                .text_color(theme.text_secondary)
                .child(parts.join(" · ")),
        );
    }
    div()
        .pt_1p5()
        .border_t_1()
        .border_color(theme.grid_line)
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

fn stage_table_cell(value: String, width: f32, color: Hsla, align_right: bool) -> Div {
    let cell = div()
        .w(px(width))
        .flex_shrink_0()
        .flex()
        .whitespace_nowrap()
        .text_size(px(11.0))
        .text_color(color);
    let cell = if align_right {
        cell.justify_end()
    } else {
        cell
    };
    cell.child(value)
}

fn task_overtime_days(task: &GanttTask, today: SimpleDate, calendar: &WorkCalendar) -> i64 {
    let scope = WorkScope::task(task.project_id, task.id);
    let mut days = std::collections::BTreeSet::new();
    for stage in &task.stages {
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

fn task_recorded_total_days(task: &GanttTask, today: SimpleDate, calendar: &WorkCalendar) -> i64 {
    task.stages
        .iter()
        .map(|stage| {
            stage_counted_active_days(stage, today, calendar, task.project_id)
                + stage_counted_wait_days(stage, today, calendar, task.project_id)
        })
        .sum()
}

fn stage_counted_active_days(
    stage: &flux_core::TaskStage,
    today: SimpleDate,
    calendar: &WorkCalendar,
    project_id: ProjectId,
) -> i64 {
    if matches!(stage.state(), StageState::Done | StageState::InProgress) {
        stage.active_workdays(today, calendar, project_id)
    } else {
        0
    }
}

fn stage_counted_wait_days(
    stage: &flux_core::TaskStage,
    today: SimpleDate,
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

fn format_share_percent(days: i64, total: i64) -> Option<String> {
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

fn build_project_release_summary(project: &Project) -> Option<String> {
    let cur = project.current_version.trim();
    let nxt = project.next_version.trim();
    let mut parts = Vec::new();
    match (cur.is_empty(), nxt.is_empty()) {
        (false, false) => parts.push(format!("{cur} → {nxt}")),
        (false, true) => parts.push(format!("当前 {cur}")),
        (true, false) => parts.push(format!("下版 {nxt}")),
        (true, true) => {}
    }
    if let Some(date) = project.next_release_date {
        parts.push(format!("预计发布 {}", date.format_iso()));
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" · "))
    }
}

#[allow(clippy::cast_precision_loss)]
fn f32_from_usize(value: usize) -> f32 {
    value as f32
}

#[allow(clippy::cast_precision_loss)]
fn f32_from_i64(value: i64) -> f32 {
    value as f32
}

#[cfg(test)]
mod tests {
    use flux_core::{
        GanttTask, ProjectId, SimpleDate, StageId, StageKey, TaskId, TaskPriority, TaskStage,
        TaskStatus, unix_day_start,
    };

    use super::stage_active_spans;

    const BASE_DAY: i64 = 20_000;

    fn day(offset: i64) -> SimpleDate {
        SimpleDate::from_epoch_days(BASE_DAY + offset)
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
            round: 1,
            sort_order,
            planned_start: None,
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

    fn task(stages: Vec<TaskStage>) -> GanttTask {
        GanttTask {
            id: TaskId(1),
            project_id: ProjectId(1),
            title: "Task".into(),
            priority: TaskPriority::P1,
            assignees: Vec::new(),
            dependencies: Vec::new(),
            expected_launch_date: None,
            start_date: day(0),
            test_submit_date: None,
            end_date: day(10),
            status: TaskStatus::InProgress,
            sort_order: 0,
            group_id: None,
            stages,
            milestones: Vec::new(),
        }
    }

    fn assert_span(span: Option<super::StageActiveSpan>, start: f32, end: f32) -> bool {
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
