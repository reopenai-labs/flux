use super::date_picker::{DatePickerCellProps, render_date_picker_cell};
use super::layout::{
    COLUMN_HEADERS, DragColumnPreview, DragGroupPreview, DragTaskPreview, GROUP_HEADER_HEIGHT,
    GROUP_MARGIN_Y, ROW_HEIGHT, group_box_height,
};
use crate::Theme;
use crate::workspace::{
    ActiveDropdown, CellEditTarget, DateField, DraggedColumn, DraggedGroup, DraggedTask,
    DropdownKind, EditableField, WorkspaceView,
};
use flux_core::{StageState, Task, TaskGroup, TaskId, TaskPriority, format_assignees};
use gpui::{
    Context, Div, FontWeight, Hsla, IntoElement, MouseButton, SharedString, Stateful, anchored,
    deferred, div, point, prelude::*, px, rgb,
};
use std::sync::Arc;

pub(super) fn render_table_horizontal_scrollbar(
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

pub(super) fn render_table_header_row(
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

#[allow(clippy::too_many_lines)]
pub(super) fn render_table_group_box(
    view: &WorkspaceView,
    group: &TaskGroup,
    tasks: &[&Task],
    widths: [f32; 8],
    visible: [bool; 8],
    multi_drag_payload: Option<&DraggedTask>,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let group_id = group.id;
    let raw_gid = u64::try_from(group_id.as_i64()).unwrap_or(0);
    let group_color: Hsla = rgb(group.color_hex).into();
    let box_height = group_box_height(tasks.len());
    let first_task_id = tasks.first().map(|t| t.id);
    let is_editing = view
        .group_name_edit()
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
            if let Some(edit) = view.group_name_edit() {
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
            render_task_table_row(
                view,
                task,
                widths,
                visible,
                is_last,
                multi_drag_payload,
                theme,
                cx,
            )
        }))
}

#[allow(clippy::too_many_lines)]
pub(super) fn render_task_table_row(
    view: &WorkspaceView,
    task: &Task,
    widths: [f32; 8],
    visible: [bool; 8],
    hide_bottom_border: bool,
    multi_drag_payload: Option<&DraggedTask>,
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
        multi_drag_payload.cloned().unwrap_or_else(|| DraggedTask {
            task_ids: Arc::from(vec![task_id]),
            title: title_text.clone(),
        })
    } else {
        DraggedTask {
            task_ids: Arc::from(vec![task_id]),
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
                        DatePickerCellProps {
                            task_id,
                            field: DateField::ExpectedLaunch,
                            selected_date: task.expected_launch_date,
                            min_date: None,
                            is_danger: at_risk,
                            width: widths[4],
                            theme,
                        },
                        cx,
                    )
                    .into_any_element(),
                    5 => render_date_picker_cell(
                        view,
                        DatePickerCellProps {
                            task_id,
                            field: DateField::StartDate,
                            selected_date: Some(task.start_date),
                            min_date: None,
                            is_danger: false,
                            width: widths[5],
                            theme,
                        },
                        cx,
                    )
                    .into_any_element(),
                    6 => render_date_picker_cell(
                        view,
                        DatePickerCellProps {
                            task_id,
                            field: DateField::EndDate,
                            selected_date: Some(task.end_date),
                            min_date: Some(task.start_date),
                            is_danger: false,
                            width: widths[6],
                            theme,
                        },
                        cx,
                    )
                    .into_any_element(),
                    _ => render_multi_tag_cell(
                        view,
                        task_id,
                        EditableField::Remarks,
                        &task.remarks,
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

pub(super) fn render_title_cell_with_drag_handle(
    view: &WorkspaceView,
    task_id: TaskId,
    width: f32,
    display_text: SharedString,
    drag_payload: DraggedTask,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let raw_id = u64::try_from(task_id.as_i64()).unwrap_or(0);
    let active_input = view.active_cell_edit().and_then(|edit| {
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
                        this.begin_task_cell_edit(task_id, EditableField::Title, window, cx);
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

#[allow(clippy::too_many_lines)]
pub(super) fn render_multi_tag_cell(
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
        EditableField::Remarks => "remarks",
        EditableField::Title => "title",
    };

    let active_edit = view.active_cell_edit().and_then(|edit| {
        if edit.target == CellEditTarget::Existing(task_id, field) {
            Some(edit.input.clone())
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

    if let Some(input) = active_edit {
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
                        this.begin_task_cell_edit(task_id, field, window, cx);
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

#[allow(clippy::too_many_lines)]
pub(super) fn render_priority_dropdown_cell(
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
        .active_dropdown()
        .copied()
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

pub(super) fn render_stage_dropdown_cell(
    view: &WorkspaceView,
    task: &Task,
    width: f32,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Stateful<Div> {
    let task_id = task.id;
    let raw_id = u64::try_from(task_id.as_i64()).unwrap_or(0);
    let color: Hsla = theme.task_stage_pair(task).text;
    let label: SharedString = task.stage_display_label().into();
    let open_dropdown = view
        .active_dropdown()
        .copied()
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

#[allow(clippy::too_many_lines)]
pub(super) fn render_stage_menu(
    task: &Task,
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

pub(super) fn stage_menu_section(title: &'static str, theme: Theme) -> Div {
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

pub(super) fn stage_menu_item(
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

pub(super) fn render_blank_table_row(
    view: &WorkspaceView,
    blank_idx: usize,
    widths: [f32; 8],
    visible: [bool; 8],
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Stateful<Div> {
    let active_input = view.active_cell_edit().and_then(|edit| {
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

pub(super) fn empty_cell(width: f32, theme: Theme) -> Div {
    div()
        .w(px(width))
        .h_full()
        .flex_shrink_0()
        .border_r_1()
        .border_color(theme.grid_line)
}
