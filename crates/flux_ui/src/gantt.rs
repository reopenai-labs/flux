use flux_core::{
    GanttTask, Project, SimpleDate, TaskId, TaskPriority, TaskStatus, format_assignees,
};
use gpui::{
    BoxShadow, Context, Div, FontWeight, Hsla, IntoElement, MouseButton, Render, SharedString,
    Stateful, Window, anchored, deferred, div, img, point, prelude::*, px, rgb, svg,
};

use crate::Theme;
use crate::workspace::{
    ActiveDatePicker, CellEditTarget, DAY_COLUMN_WIDTH, DateField, DraggedTask, DropdownKind,
    DuplicateTaskPrompt, EditableField, TaskContextMenu, WorkspaceView,
};

const HEADER_HEIGHT: f32 = 46.0;
const ROW_HEIGHT: f32 = 40.0;
const RELEASE_MILESTONE_HEX: u32 = 0x007C_3AED;

#[derive(Clone)]
struct ProjectReleaseMilestone {
    date: SimpleDate,
    label: SharedString,
}

const COLUMN_HEADERS: [&str; 9] = [
    "任务名称",
    "优先级",
    "负责人",
    "状态",
    "预计上线",
    "开始日期",
    "提测日期",
    "结束日期",
    "外部依赖",
];

const WEEKDAY_LABELS: [&str; 7] = ["一", "二", "三", "四", "五", "六", "日"];

/// Curated macOS-inspired colorful palette for Gantt period bars.
const GANTT_BAR_COLORS: [u32; 6] = [
    0x000E_A5E9, // Sky Blue
    0x008B_5CF6, // Violet
    0x0010_B981, // Emerald
    0x00F5_9E0B, // Amber
    0x00F4_3F5E, // Rose
    0x0063_66F1, // Indigo
];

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
            .bg(theme.surface)
            .border_1()
            .border_color(theme.accent)
            .shadow_md()
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.text_primary)
            .child(self.title.clone())
    }
}

/// Renders the right-hand Excel-like spreadsheet and Gantt chart workspace.
pub(crate) fn render_gantt(view: &WorkspaceView, cx: &mut Context<'_, WorkspaceView>) -> Div {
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
                    .text_base()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text_primary)
                    .child("还没有项目"),
            )
            .child(
                div()
                    .text_sm()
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
                    .text_size(px(13.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(0x00FF_FFFF))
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
            theme,
            cx,
        ))
        .when_some(view.status_message.clone(), |el, msg| {
            el.child(
                div()
                    .px_4()
                    .py_1p5()
                    .bg(theme.surface_hover)
                    .border_b_1()
                    .border_color(theme.border)
                    .text_size(px(12.0))
                    .text_color(theme.danger)
                    .child(msg),
            )
        })
        .child(render_gantt_body(
            view,
            timeline_start,
            total_days,
            DAY_COLUMN_WIDTH,
            theme,
            cx,
        ))
        .when_some(view.context_menu, |el, menu| {
            el.child(render_task_context_menu(menu, theme, cx))
        })
        .when_some(view.column_picker_open, |el, pos| {
            el.child(render_column_picker_popover(
                pos,
                view.col_visible,
                theme,
                cx,
            ))
        })
        .when_some(view.duplicate_prompt.as_ref(), |el, prompt| {
            el.child(render_duplicate_task_dialog(prompt, theme, cx))
        })
        .when_some(
            view.hovered_timeline_task.and_then(|hovered_id| {
                let busy = view.active_dropdown.is_some()
                    || view.active_date_picker.is_some()
                    || view.context_menu.is_some()
                    || view.column_picker_open.is_some()
                    || view.duplicate_prompt.is_some()
                    || view.panning_timeline.is_some()
                    || view.resizing_split.is_some()
                    || view.resizing_col.is_some()
                    || view.resizing_sidebar.is_some();
                if busy {
                    None
                } else {
                    view.tasks.iter().find(|t| t.id == hovered_id)
                }
            }),
            |el, task| el.child(render_timeline_hover_card(task, view.last_mouse_pos, theme)),
        )
}

fn render_gantt_toolbar(
    view: &WorkspaceView,
    project: &Project,
    project_color: Hsla,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let project_name: SharedString = project.name.clone().into();
    let project_desc: SharedString = project.description.clone().into();
    let task_count = view.tasks.len();
    let release_summary = build_project_release_summary(project);

    div()
        .min_h(px(52.0))
        .px_4()
        .py_2()
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .bg(theme.surface)
        .border_b_1()
        .border_color(theme.border)
        .child(
            div()
                .flex()
                .items_center()
                .gap_2p5()
                .min_w_0()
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
                                        .text_size(px(14.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme.text_primary)
                                        .truncate()
                                        .child(project_name),
                                )
                                .child(
                                    div()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .flex_shrink_0()
                                        .bg(theme.sidebar)
                                        .text_size(px(11.5))
                                        .text_color(theme.text_muted)
                                        .child(format!("{task_count} 个任务")),
                                )
                                .when_some(release_summary, |row, summary| {
                                    row.child(
                                        div()
                                            .px_2()
                                            .py_0p5()
                                            .rounded(px(5.0))
                                            .flex_shrink_0()
                                            .bg(theme.surface_selected)
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme.accent_text)
                                            .child(summary),
                                    )
                                }),
                        )
                        .when(!project.description.is_empty(), |el| {
                            el.child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .text_size(px(12.0))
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
                .gap_2()
                .flex_shrink_0()
                .child(
                    div()
                        .id("column-picker-btn")
                        .h(px(28.0))
                        .px_2p5()
                        .flex()
                        .items_center()
                        .rounded(px(7.0))
                        .border_1()
                        .border_color(if view.column_picker_open.is_some() {
                            theme.accent
                        } else {
                            theme.border
                        })
                        .bg(if view.column_picker_open.is_some() {
                            theme.surface_selected
                        } else {
                            theme.surface
                        })
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if view.column_picker_open.is_some() {
                            theme.accent_text
                        } else {
                            theme.text_secondary
                        })
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.surface_hover).text_color(theme.text_primary))
                        .active(move |s| s.bg(theme.surface_active))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, event: &gpui::MouseDownEvent, _window, cx| {
                                cx.stop_propagation();
                                let pos =
                                    point(event.position.x - px(90.0), event.position.y + px(16.0));
                                this.toggle_column_picker(pos, cx);
                            }),
                        )
                        .child("显示字段 ▾"),
                )
                .child(
                    div()
                        .id("auto-fit-columns-btn")
                        .h(px(28.0))
                        .px_2p5()
                        .flex()
                        .items_center()
                        .rounded(px(7.0))
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.surface)
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_secondary)
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.surface_hover).text_color(theme.text_primary))
                        .active(move |s| s.bg(theme.surface_active))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _event, _window, cx| {
                                cx.stop_propagation();
                                this.auto_fit_column_widths(cx);
                            }),
                        )
                        .child("自适应列宽"),
                ),
        )
}

fn render_gantt_body(
    view: &WorkspaceView,
    timeline_start: SimpleDate,
    total_days: usize,
    day_width: f32,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let today = SimpleDate::today();
    let total_timeline_width = f32_from_usize(total_days) * day_width;
    let blank_rows = 10_usize.saturating_sub(view.tasks.len()).max(4);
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

    div()
        .flex_1()
        .min_h_0()
        .flex()
        .overflow_hidden()
        .child(render_task_table_columns(view, blank_rows, theme, cx))
        .child(
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_hidden()
                .flex()
                .flex_col()
                .bg(theme.background)
                .child(
                    div()
                        .id("gantt-timeline-scroll")
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_scroll()
                        .track_scroll(&view.timeline_h_scroll)
                        .cursor_grab()
                        .on_scroll(cx.listener(|_this, _event, _window, cx| {
                            cx.notify();
                        }))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, event: &gpui::MouseDownEvent, _window, cx| {
                                this.dismiss_overlays(cx);
                                cx.stop_propagation();
                                let start_x: f32 = event.position.x.into();
                                this.start_timeline_pan(start_x, cx);
                            }),
                        )
                        .child(
                            div()
                                .w(px(total_timeline_width))
                                .flex()
                                .flex_col()
                                .child(render_timeline_header(
                                    timeline_start,
                                    total_days,
                                    day_width,
                                    today,
                                    release_milestone.as_ref(),
                                    theme,
                                ))
                                .children(view.tasks.iter().map(|task| {
                                    render_timeline_row(
                                        view,
                                        task,
                                        timeline_start,
                                        total_days,
                                        day_width,
                                        today,
                                        release_milestone.as_ref().map(|m| m.date),
                                        theme,
                                        cx,
                                    )
                                }))
                                .children((0..blank_rows).map(|_| {
                                    render_empty_timeline_row(
                                        timeline_start,
                                        total_days,
                                        day_width,
                                        today,
                                        release_milestone.as_ref().map(|m| m.date),
                                        theme,
                                    )
                                })),
                        ),
                )
                .child(render_timeline_horizontal_scrollbar(
                    view,
                    total_timeline_width,
                    theme,
                    cx,
                ))
                .child(
                    // Soft left-edge shadow cast from the data table onto the calendar pane.
                    div()
                        .absolute()
                        .top_0()
                        .left(px(-1.0))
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
                        .left(px(-3.0))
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
                ),
        )
}

fn render_task_table_columns(
    view: &WorkspaceView,
    blank_rows: usize,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let widths = view.col_widths;
    let visible = view.col_visible;
    let total_cols_width = view.total_table_columns_width();
    let pane_width = view.table_pane_width.min(total_cols_width);
    let has_overflow = total_cols_width > pane_width + 1.0;

    div()
        .relative()
        .w(px(pane_width))
        .h_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .bg(theme.surface)
        .border_r_1()
        .border_color(theme.border)
        .child(
            div()
                .id("gantt-table-h-scroll")
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_x_scroll()
                .track_scroll(&view.table_h_scroll)
                .on_scroll(cx.listener(|_this, _event, _window, cx| {
                    cx.notify();
                }))
                .child(
                    div()
                        .w(px(total_cols_width))
                        .h_full()
                        .flex()
                        .flex_col()
                        .child(render_table_header_row(widths, visible, theme, cx))
                        .child(
                            div()
                                .id("gantt-task-table-rows")
                                .flex_1()
                                .overflow_y_scroll()
                                .track_scroll(&view.task_v_scroll)
                                .flex()
                                .flex_col()
                                .children(view.tasks.iter().map(|task| {
                                    render_task_table_row(view, task, widths, visible, theme, cx)
                                }))
                                .children((0..blank_rows).map(|blank_idx| {
                                    render_blank_table_row(
                                        view, blank_idx, widths, visible, theme, cx,
                                    )
                                })),
                        ),
                ),
        )
        .when(has_overflow, |el| {
            el.child(render_table_horizontal_scrollbar(
                view,
                pane_width,
                total_cols_width,
                theme,
                cx,
            ))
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
    widths: [f32; 9],
    visible: [bool; 9],
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    div()
        .h(px(HEADER_HEIGHT))
        .flex()
        .items_center()
        .bg(theme.surface)
        .border_b_1()
        .border_color(theme.border)
        .children(
            COLUMN_HEADERS
                .iter()
                .enumerate()
                .filter(|(col_idx, _)| visible[*col_idx])
                .map(|(col_idx, label)| {
                    div()
                        .relative()
                        .w(px(widths[col_idx]))
                        .h_full()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .border_r_1()
                        .border_color(theme.grid_line)
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .px_2()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text_muted)
                                .truncate()
                                .child(*label),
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
                                            let start_x: f32 = event.position.x.into();
                                            this.start_column_resize(col_idx, start_x, cx);
                                        },
                                    ),
                                ),
                        )
                }),
        )
}

fn render_task_table_row(
    view: &WorkspaceView,
    task: &GanttTask,
    widths: [f32; 9],
    visible: [bool; 9],
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Stateful<Div> {
    let task_id = task.id;
    let raw_id = u64::try_from(task_id.as_i64()).unwrap_or(0);
    let at_risk = task.is_launch_at_risk();

    let title_text: SharedString = task.title.clone().into();

    let drag_payload = DraggedTask {
        task_id,
        title: title_text.clone(),
    };
    let is_selected = view.selected_task_id == Some(task_id);

    div()
        .id(("task-row-container", raw_id))
        .h(px(ROW_HEIGHT))
        .flex()
        .items_center()
        .border_b_1()
        .border_color(if is_selected {
            theme.accent.opacity(0.4)
        } else {
            theme.grid_line
        })
        .when(is_selected, |el| {
            el.bg(theme.surface_selected.opacity(0.75))
                .border_t_1()
                .border_color(theme.accent.opacity(0.4))
        })
        .hover(move |s| {
            if is_selected {
                s.bg(theme.surface_selected.opacity(0.85))
            } else {
                s.bg(theme.surface_hover.opacity(0.45))
            }
        })
        .drag_over::<DraggedTask>(move |style, _, _, _| {
            style.border_t_2().border_color(theme.accent)
        })
        .on_drop(
            cx.listener(move |this, dragged: &DraggedTask, _window, cx| {
                this.reorder_task(dragged.task_id, task_id, cx);
            }),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _event, _window, cx| {
                this.dismiss_overlays(cx);
                this.select_task(task_id, cx);
                cx.stop_propagation();
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                cx.stop_propagation();
                this.open_task_context_menu(task_id, event.position, cx);
            }),
        )
        .child(render_title_cell_with_drag_handle(
            view,
            task_id,
            widths[0],
            title_text,
            drag_payload,
            theme,
            cx,
        ))
        .when(visible[1], |el| {
            el.child(render_priority_dropdown_cell(
                view,
                task_id,
                task.priority,
                widths[1],
                theme,
                cx,
            ))
        })
        .when(visible[2], |el| {
            el.child(render_multi_tag_cell(
                view,
                task_id,
                EditableField::Assignees,
                &task.assignees,
                widths[2],
                theme,
                cx,
            ))
        })
        .when(visible[3], |el| {
            el.child(render_status_dropdown_cell(
                view,
                task_id,
                task.status,
                widths[3],
                theme,
                cx,
            ))
        })
        .when(visible[4], |el| {
            el.child(render_date_picker_cell(
                view,
                task_id,
                DateField::ExpectedLaunch,
                task.expected_launch_date,
                None,
                at_risk,
                widths[4],
                theme,
                cx,
            ))
        })
        .when(visible[5], |el| {
            el.child(render_date_picker_cell(
                view,
                task_id,
                DateField::StartDate,
                Some(task.start_date),
                None,
                false,
                widths[5],
                theme,
                cx,
            ))
        })
        .when(visible[6], |el| {
            el.child(render_date_picker_cell(
                view,
                task_id,
                DateField::TestSubmit,
                task.test_submit_date,
                None,
                false,
                widths[6],
                theme,
                cx,
            ))
        })
        .when(visible[7], |el| {
            el.child(render_date_picker_cell(
                view,
                task_id,
                DateField::EndDate,
                Some(task.end_date),
                Some(task.start_date),
                false,
                widths[7],
                theme,
                cx,
            ))
        })
        .when(visible[8], |el| {
            el.child(render_multi_tag_cell(
                view,
                task_id,
                EditableField::Dependencies,
                &task.dependencies,
                widths[8],
                theme,
                cx,
            ))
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
        .w(px(18.0))
        .h_full()
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .cursor_grab()
        .text_size(px(11.0))
        .text_color(theme.text_muted)
        .hover(move |s| s.text_color(theme.text_primary))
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
                cx.listener(move |this, _event, window, cx| {
                    cx.stop_propagation();
                    this.begin_task_cell_edit(task_id, EditableField::Title, None, window, cx);
                }),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .px_1()
                    .text_size(px(12.5))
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
                                    .rounded(px(8.0))
                                    .bg(theme.surface)
                                    .border_1()
                                    .border_color(theme.border)
                                    .shadow_md()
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
                                                .h(px(22.0))
                                                .px_2()
                                                .rounded(px(5.0))
                                                .bg(theme.surface_selected)
                                                .flex()
                                                .items_center()
                                                .gap_1()
                                                .text_size(px(11.5))
                                                .text_color(theme.text_primary)
                                                .child(tag)
                                                .child(
                                                    div()
                                                        .id((field_tag, idx))
                                                        .px_0p5()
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
                    let pos = point(event.position.x - px(24.0), event.position.y + px(16.0));
                    this.begin_task_cell_edit(task_id, field, Some(pos), window, cx);
                }),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .px_1()
                    .text_size(px(12.5))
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
        DateField::TestSubmit => "date-test-submit",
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
                let pos = point(event.position.x - px(24.0), event.position.y + px(14.0));
                this.open_date_picker(task_id, field, pos, cx);
            }),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .text_size(px(12.5))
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
    let allow_clear = matches!(
        picker.field,
        DateField::ExpectedLaunch | DateField::TestSubmit
    );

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
                    .bg(theme.surface)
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
                                    .text_size(px(14.0))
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
                                    .text_size(px(13.0))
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
                                    .text_size(px(14.0))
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
                                    .text_size(px(11.0))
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
                                    .text_size(px(12.0))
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
                                        rgb(0x00FF_FFFF).into()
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
                                    .text_size(px(12.0))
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
                                        .text_size(px(12.0))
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
    let color: Hsla = rgb(priority.color_hex()).into();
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
                let pos = point(event.position.x - px(24.0), event.position.y + px(14.0));
                this.toggle_dropdown(task_id, DropdownKind::Priority, pos, cx);
            }),
        )
        .child(
            div()
                .px_2()
                .py_0p5()
                .rounded(px(5.0))
                .bg(color.opacity(0.15))
                .text_size(px(12.0))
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
                                .w(px(96.0))
                                .p_1()
                                .rounded(px(8.0))
                                .bg(theme.surface)
                                .border_1()
                                .border_color(theme.border)
                                .shadow_md()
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
                                        let opt_color: Hsla = rgb(opt.color_hex()).into();
                                        let selected = opt == priority;
                                        div()
                                            .id(("prio-item", idx))
                                            .h(px(28.0))
                                            .px_2()
                                            .rounded(px(5.0))
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .cursor_pointer()
                                            .bg(if selected {
                                                theme.surface_selected
                                            } else {
                                                theme.surface
                                            })
                                            .hover(move |s| s.bg(theme.surface_hover))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _event, _window, cx| {
                                                    cx.stop_propagation();
                                                    this.select_task_priority(task_id, opt, cx);
                                                }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(12.5))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(opt_color)
                                                    .child(opt.as_str()),
                                            )
                                            .when(selected, |s| {
                                                s.child(
                                                    div()
                                                        .text_size(px(12.0))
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

fn render_status_dropdown_cell(
    view: &WorkspaceView,
    task_id: TaskId,
    status: TaskStatus,
    width: f32,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Stateful<Div> {
    let raw_id = u64::try_from(task_id.as_i64()).unwrap_or(0);
    let color: Hsla = rgb(status.color_hex()).into();
    let open_dropdown = view
        .active_dropdown
        .filter(|d| d.task_id == task_id && d.kind == DropdownKind::Status);

    div()
        .id(("status-cell", raw_id))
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
                let pos = point(event.position.x - px(32.0), event.position.y + px(14.0));
                this.toggle_dropdown(task_id, DropdownKind::Status, pos, cx);
            }),
        )
        .child(
            div()
                .px_2()
                .py_0p5()
                .rounded(px(5.0))
                .bg(color.opacity(0.15))
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(color)
                .child(format!("{} ▾", status.label())),
        )
        .when_some(open_dropdown, |el, dropdown| {
            el.child(
                deferred(
                    anchored()
                        .position(dropdown.position)
                        .snap_to_window_with_margin(px(8.0))
                        .child(
                            div()
                                .w(px(120.0))
                                .p_1()
                                .rounded(px(8.0))
                                .bg(theme.surface)
                                .border_1()
                                .border_color(theme.border)
                                .shadow_md()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|_this, _event, _window, cx| {
                                        cx.stop_propagation();
                                    }),
                                )
                                .children(TaskStatus::ALL.into_iter().enumerate().map(
                                    |(idx, opt)| {
                                        let opt_color: Hsla = rgb(opt.color_hex()).into();
                                        let selected = opt == status;
                                        div()
                                            .id(("status-item", idx))
                                            .h(px(28.0))
                                            .px_2()
                                            .rounded(px(5.0))
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .cursor_pointer()
                                            .bg(if selected {
                                                theme.surface_selected
                                            } else {
                                                theme.surface
                                            })
                                            .hover(move |s| s.bg(theme.surface_hover))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _event, _window, cx| {
                                                    cx.stop_propagation();
                                                    this.select_task_status(task_id, opt, cx);
                                                }),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap_1p5()
                                                    .child(
                                                        div()
                                                            .size(px(7.0))
                                                            .rounded_full()
                                                            .bg(opt_color),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(12.5))
                                                            .text_color(theme.text_primary)
                                                            .child(opt.label()),
                                                    ),
                                            )
                                            .when(selected, |s| {
                                                s.child(
                                                    div()
                                                        .text_size(px(12.0))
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

fn render_blank_table_row(
    view: &WorkspaceView,
    blank_idx: usize,
    widths: [f32; 9],
    visible: [bool; 9],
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
            .hover(move |s| s.bg(theme.surface_hover.opacity(0.6)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _event, window, cx| {
                    cx.stop_propagation();
                    this.begin_blank_row_edit(blank_idx, window, cx);
                }),
            )
    };

    div()
        .id(("blank-row", blank_idx))
        .h(px(ROW_HEIGHT))
        .flex()
        .items_center()
        .border_b_1()
        .border_color(theme.grid_line)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _event, window, cx| {
                cx.stop_propagation();
                this.begin_blank_row_edit(blank_idx, window, cx);
            }),
        )
        .child(title_cell)
        .children(
            widths
                .into_iter()
                .enumerate()
                .skip(1)
                .filter(|(idx, _)| visible[*idx])
                .map(|(_, w)| empty_cell(w, theme)),
        )
}

fn render_column_picker_popover(
    position: gpui::Point<gpui::Pixels>,
    visible: [bool; 9],
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> impl IntoElement {
    deferred(
        anchored()
            .position(position)
            .snap_to_window_with_margin(px(8.0))
            .child(
                div()
                    .w(px(164.0))
                    .p_1p5()
                    .rounded(px(9.0))
                    .bg(theme.surface)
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
                            .text_size(px(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text_muted)
                            .child("选择展示字段"),
                    )
                    .children(
                        COLUMN_HEADERS
                            .iter()
                            .enumerate()
                            .skip(1)
                            .map(|(idx, label)| {
                                let is_shown = visible[idx];
                                div()
                                    .id(("col-toggle", idx))
                                    .h(px(28.0))
                                    .px_2()
                                    .rounded(px(5.0))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(theme.surface_hover))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _event, _window, cx| {
                                            cx.stop_propagation();
                                            this.toggle_column_visibility(idx, cx);
                                        }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .text_color(if is_shown {
                                                theme.text_primary
                                            } else {
                                                theme.text_muted
                                            })
                                            .child(*label),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if is_shown {
                                                theme.accent_text
                                            } else {
                                                gpui::transparent_black()
                                            })
                                            .child("✓"),
                                    )
                            }),
                    ),
            ),
    )
    .with_priority(3)
}

fn render_task_context_menu(
    menu: TaskContextMenu,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> impl IntoElement {
    let task_id = menu.task_id;
    deferred(
        anchored()
            .position(menu.position)
            .snap_to_window_with_margin(px(8.0))
            .child(
                div()
                    .w(px(140.0))
                    .p_1()
                    .rounded(px(8.0))
                    .bg(theme.surface)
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
                            .id("ctx-delete-task")
                            .h(px(28.0))
                            .px_2p5()
                            .rounded(px(5.0))
                            .flex()
                            .items_center()
                            .text_size(px(12.5))
                            .text_color(theme.danger)
                            .cursor_pointer()
                            .hover(move |s| s.bg(theme.surface_hover))
                            .active(move |s| s.bg(theme.surface_active))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _event, _window, cx| {
                                    cx.stop_propagation();
                                    this.delete_task(task_id, cx);
                                }),
                            )
                            .child("删除任务"),
                    ),
            ),
    )
    .with_priority(2)
}

fn empty_cell(width: f32, theme: Theme) -> Div {
    div()
        .w(px(width))
        .h_full()
        .flex_shrink_0()
        .border_r_1()
        .border_color(theme.grid_line)
}

fn render_empty_timeline_row(
    timeline_start: SimpleDate,
    total_days: usize,
    day_width: f32,
    today: SimpleDate,
    release_date: Option<SimpleDate>,
    theme: Theme,
) -> Div {
    let release_color: Hsla = rgb(RELEASE_MILESTONE_HEX).into();

    div()
        .h(px(ROW_HEIGHT))
        .flex()
        .children((0..total_days).map(|offset| {
            let date = timeline_start.add_days(i64::try_from(offset).unwrap_or(0));
            let is_today = date == today;
            let is_release = release_date == Some(date);
            let is_weekend = date.is_weekend();

            div()
                .relative()
                .w(px(day_width))
                .h_full()
                .flex_shrink_0()
                .when(is_weekend && !is_today && !is_release, |el| {
                    el.bg(theme.weekend_bg)
                })
                .when(is_release && !is_today, |el| {
                    el.bg(release_color.opacity(0.045))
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

fn render_timeline_header(
    timeline_start: SimpleDate,
    total_days: usize,
    day_width: f32,
    today: SimpleDate,
    release: Option<&ProjectReleaseMilestone>,
    theme: Theme,
) -> Div {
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

    let show_weekday = day_width >= 48.0;
    let release_color: Hsla = rgb(RELEASE_MILESTONE_HEX).into();
    let release_flag = release.and_then(|milestone| {
        let offset = timeline_start.days_between(milestone.date);
        if offset >= 0 && usize::try_from(offset).is_ok_and(|o| o < total_days) {
            let x = (f32_from_i64(offset) + 0.5) * day_width;
            Some((x, milestone.label.clone()))
        } else {
            None
        }
    });

    div()
        .relative()
        .h(px(HEADER_HEIGHT))
        .flex()
        .flex_col()
        .bg(theme.sidebar)
        .border_b_1()
        .border_color(theme.border)
        .child(
            div()
                .h(px(22.0))
                .flex()
                .border_b_1()
                .border_color(theme.grid_line)
                .children(month_spans.into_iter().map(|(year, month, count)| {
                    let span_width = f32_from_usize(count) * day_width;
                    div()
                        .w(px(span_width))
                        .h_full()
                        .px_2()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .border_r_1()
                        .border_color(theme.border)
                        .overflow_hidden()
                        .child(
                            div()
                                .whitespace_nowrap()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text_secondary)
                                .child(format!("{year:04}-{month:02}")),
                        )
                })),
        )
        .child(
            div()
                .flex_1()
                .flex()
                .children((0..total_days).map(|offset| {
                    let date = timeline_start.add_days(i64::try_from(offset).unwrap_or(0));
                    let is_today = date == today;
                    let is_release = release.is_some_and(|m| m.date == date);
                    let is_weekend = date.is_weekend();
                    let label = if show_weekday {
                        let wd = WEEKDAY_LABELS
                            .get(usize::from(date.weekday_monday_zero()))
                            .copied()
                            .unwrap_or("");
                        format!("{:02} {wd}", date.day())
                    } else {
                        format!("{:02}", date.day())
                    };

                    div()
                        .w(px(day_width))
                        .h_full()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(is_weekend && !is_today && !is_release, |el| {
                            el.bg(theme.weekend_bg)
                        })
                        .when(is_release && !is_today, |el| {
                            el.bg(release_color.opacity(0.08))
                        })
                        .child(
                            div()
                                .px_1()
                                .rounded_sm()
                                .whitespace_nowrap()
                                .text_size(px(11.5))
                                .font_weight(if is_today || is_release {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .bg(if is_today {
                                    theme.accent_fill
                                } else if is_release {
                                    release_color.opacity(0.16)
                                } else {
                                    gpui::transparent_black()
                                })
                                .text_color(if is_today {
                                    rgb(0x00FF_FFFF).into()
                                } else if is_release {
                                    release_color
                                } else if is_weekend {
                                    theme.text_muted
                                } else {
                                    theme.text_primary
                                })
                                .child(label),
                        )
                })),
        )
        .when_some(release_flag, |el, (x, label)| {
            el.child(
                div()
                    .absolute()
                    .top(px(2.0))
                    .left(px((x - 10.0).max(4.0)))
                    .h(px(18.0))
                    .px_1p5()
                    .rounded_full()
                    .bg(release_color)
                    .shadow_sm()
                    .flex()
                    .items_center()
                    .whitespace_nowrap()
                    .text_size(px(10.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(0x00FF_FFFF))
                    .child(label),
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
    release_date: Option<SimpleDate>,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Stateful<Div> {
    let task_id = task.id;
    let is_selected = view.selected_task_id == Some(task_id);
    let release_color: Hsla = rgb(RELEASE_MILESTONE_HEX).into();
    let color_idx = usize::try_from(task_id.as_i64().rem_euclid(6)).unwrap_or(0);
    let bar_color: Hsla = rgb(GANTT_BAR_COLORS[color_idx]).into();
    let track_color = bar_color.opacity(0.26);

    let start_offset = timeline_start.days_between(task.start_date).max(0);
    let duration = task.duration_days().max(1);
    let bar_left = f32_from_i64(start_offset) * day_width + 2.0;
    let bar_width = (f32_from_i64(duration) * day_width - 4.0).max(20.0);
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

    div()
        .id(("timeline-row", u64::try_from(task_id.as_i64()).unwrap_or(0)))
        .relative()
        .h(px(ROW_HEIGHT))
        .flex()
        .when(is_selected, |el| {
            el.bg(theme.surface_selected.opacity(0.65))
                .border_t_1()
                .border_b_1()
                .border_color(theme.accent.opacity(0.4))
        })
        .on_hover(cx.listener(move |this, is_hovered: &bool, _window, cx| {
            this.set_hovered_timeline_task(task_id, *is_hovered, cx);
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                this.dismiss_overlays(cx);
                this.select_task(task_id, cx);
                let start_x: f32 = event.position.x.into();
                this.start_timeline_pan(start_x, cx);
                cx.stop_propagation();
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                cx.stop_propagation();
                this.open_task_context_menu(task_id, event.position, cx);
            }),
        )
        .children((0..total_days).map(|offset| {
            let date = timeline_start.add_days(i64::try_from(offset).unwrap_or(0));
            let is_today = date == today;
            let is_release = release_date == Some(date);
            let is_weekend = date.is_weekend();

            div()
                .relative()
                .w(px(day_width))
                .h_full()
                .flex_shrink_0()
                .when(
                    is_weekend && !is_selected && !is_today && !is_release,
                    |el| el.bg(theme.weekend_bg),
                )
                .when(is_release && !is_selected && !is_today, |el| {
                    el.bg(release_color.opacity(0.045))
                })
                .when(is_today, |el| {
                    el.when(!is_selected, |t| t.bg(theme.accent.opacity(0.06)))
                        .child(
                            div()
                                .mx_auto()
                                .w(px(1.5))
                                .h_full()
                                .bg(theme.accent.opacity(0.6)),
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
        .child(
            div()
                .id(("gantt-bar", u64::try_from(task_id.as_i64()).unwrap_or(0)))
                .absolute()
                .top(px(7.0))
                .left(px(bar_left))
                .w(px(bar_width))
                .h(px(26.0))
                .rounded(px(6.0))
                .bg(track_color)
                .border_1()
                .border_color(bar_color.opacity(0.75))
                .overflow_hidden()
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _event, window, cx| {
                        cx.stop_propagation();
                        this.begin_task_cell_edit(task_id, EditableField::Title, None, window, cx);
                    }),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .h_full()
                        .w(px(fill_width))
                        .bg(bar_color.opacity(0.45)),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .w(px(4.0))
                        .h_full()
                        .bg(bar_color),
                )
                .child(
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
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text_primary)
                                .truncate()
                                .child(bar_label),
                        ),
                ),
        )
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
        .h(px(18.0))
        .w_full()
        .px_2()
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
        .child(
            div()
                .id("timeline-jump-today")
                .px_1p5()
                .rounded(px(4.0))
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.accent_text)
                .cursor_pointer()
                .hover(move |s| s.bg(theme.surface_hover))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _event, _window, cx| {
                        cx.stop_propagation();
                        this.jump_timeline_to_today(cx);
                    }),
                )
                .child("今天"),
        )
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
                    .bg(theme.surface)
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
                            .text_size(px(15.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text_primary)
                            .child("发现同名任务"),
                    )
                    .child(
                        div()
                            .text_size(px(13.0))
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
                                    .text_size(px(12.5))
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
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(0x00FF_FFFF))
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
    cursor: gpui::Point<gpui::Pixels>,
    theme: Theme,
) -> impl IntoElement {
    let color_idx = usize::try_from(task.id.as_i64().rem_euclid(6)).unwrap_or(0);
    let accent: Hsla = rgb(GANTT_BAR_COLORS[color_idx]).into();
    let priority_color: Hsla = rgb(task.priority.color_hex()).into();
    let status_color: Hsla = rgb(task.status.color_hex()).into();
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
        Some(d) if at_risk => format!("⚠ {}", d.format_iso()).into(),
        Some(d) => d.format_iso().into(),
        None => "未设置".into(),
    };
    let duration = task.duration_days();
    let pos = point(cursor.x + px(14.0), cursor.y + px(16.0));

    deferred(
        anchored()
            .position(pos)
            .snap_to_window_with_margin(px(12.0))
            .child(
                div()
                    .w(px(264.0))
                    .p_3()
                    .rounded(px(10.0))
                    .bg(theme.surface)
                    .border_1()
                    .border_color(theme.border)
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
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
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.text_primary)
                                    .truncate()
                                    .child(task.title.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded(px(4.0))
                                    .bg(priority_color.opacity(0.15))
                                    .text_size(px(11.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(priority_color)
                                    .child(task.priority.as_str()),
                            )
                            .child(
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded(px(4.0))
                                    .bg(status_color.opacity(0.15))
                                    .text_size(px(11.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(status_color)
                                    .child(task.status.label()),
                            ),
                    )
                    .child(
                        div()
                            .pt_1p5()
                            .border_t_1()
                            .border_color(theme.grid_line)
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(hover_meta_row(
                                "负责人",
                                assignees,
                                theme.text_primary,
                                theme,
                            ))
                            .child(hover_meta_row(
                                "外部依赖",
                                dependencies,
                                theme.text_primary,
                                theme,
                            ))
                            .child(hover_meta_row(
                                "提测日期",
                                task.test_submit_date
                                    .map_or_else(|| "未设置".into(), |d| d.format_iso().into()),
                                theme.text_primary,
                                theme,
                            ))
                            .child(hover_meta_row(
                                "排期周期",
                                format!(
                                    "{} → {} ({duration}天)",
                                    task.start_date.format_iso(),
                                    task.end_date.format_iso()
                                )
                                .into(),
                                theme.text_primary,
                                theme,
                            ))
                            .child(hover_meta_row(
                                "预计上线",
                                launch_text,
                                if at_risk {
                                    theme.danger
                                } else {
                                    theme.text_primary
                                },
                                theme,
                            )),
                    ),
            ),
    )
    .with_priority(3)
}

fn hover_meta_row(
    label: &'static str,
    value: SharedString,
    value_color: Hsla,
    theme: Theme,
) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .text_size(px(11.5))
        .child(
            div()
                .text_color(theme.text_muted)
                .flex_shrink_0()
                .child(label),
        )
        .child(
            div()
                .min_w_0()
                .text_color(value_color)
                .truncate()
                .child(value),
        )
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
