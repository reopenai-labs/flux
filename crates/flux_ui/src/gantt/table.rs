use super::date_picker::{DatePickerCellProps, render_date_picker_cell};
use super::layout::{
    COLUMN_HEADERS, DragColumnPreview, DragGroupPreview, DragTaskPreview, GROUP_HEADER_HEIGHT,
    GROUP_MARGIN_Y, H_SCROLLBAR_HEIGHT, H_SCROLLBAR_THUMB_HEIGHT, ROW_HEIGHT, VisibleGroupRows,
    group_box_height,
};
use super::stage_popover::render_stage_menu;
use crate::Theme;
use crate::text_input::TextInput;
use crate::workspace::{
    CellEditTarget, DateField, DraggedColumn, DraggedGroup, DraggedTask, DropdownKind,
    EditableField, WorkspaceView,
};
use flux_core::{Task, TaskGroup, TaskId, TaskLink, TaskPriority, format_assignees};
use gpui::{
    Context, Div, Entity, FontWeight, Hsla, IntoElement, MouseButton, SharedString, Stateful,
    anchored, deferred, div, point, prelude::*, px, rgb,
};
use std::sync::Arc;

/// Pre-indexed per-frame lookup tables shared across all visible table rows
/// to eliminate per-row linear release scans and departed-member cloning.
pub(super) struct TableRowLookup<'a> {
    pub(super) releases_by_id:
        std::collections::HashMap<flux_core::ProjectReleaseId, &'a flux_core::ProjectRelease>,
    pub(super) departed_members: Vec<&'a str>,
}

impl<'a> TableRowLookup<'a> {
    pub(super) fn new(view: &'a WorkspaceView) -> Self {
        let releases_by_id = view
            .project_releases
            .iter()
            .map(|release| (release.id, release))
            .collect();
        let departed_members = view
            .project_members
            .iter()
            .filter(|member| member.status == flux_core::MemberStatus::Departed)
            .map(|member| member.name.as_str())
            .collect();
        Self {
            releases_by_id,
            departed_members,
        }
    }
}

#[allow(clippy::too_many_lines)]
fn render_release_cell(
    lookup: &TableRowLookup<'_>,
    task: &Task,
    width: f32,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Stateful<Div> {
    let task_id = task.id;
    let raw_id = u64::try_from(task_id.as_i64()).unwrap_or(0);
    let today = flux_core::CivilDate::today();
    let release = task
        .release_id
        .and_then(|rid| lookup.releases_by_id.get(&rid).copied());

    let badge: gpui::AnyElement = if let Some(rel) = release {
        if rel.released || task.status == flux_core::TaskStatus::Done {
            let rel_tokens = theme.release_flag_released;
            let text_label = if rel.released {
                format!("{} ✓", rel.version)
            } else {
                rel.version.clone()
            };
            div()
                .max_w_full()
                .h(px(21.0))
                .px_1p5()
                .rounded(px(4.0))
                .bg(rel_tokens.bg)
                .border_1()
                .border_color(rel_tokens.pole.opacity(0.32))
                .flex()
                .items_center()
                .gap_0p5()
                .text_size(theme.font_px(11.0))
                .text_color(rel_tokens.text)
                .child(div().min_w_0().truncate().child(text_label))
                .into_any_element()
        } else if let Some(overdue) = task.release_overdue_days(rel.release_date) {
            // Overdue milestone: opaque surface pill + danger border/text for >= 4.5:1 even on selected rows.
            div()
                .max_w_full()
                .h(px(21.0))
                .px_1p5()
                .rounded(px(4.0))
                .bg(theme.surface)
                .border_1()
                .border_color(theme.danger_text.opacity(0.65))
                .flex()
                .items_center()
                .gap_0p5()
                .text_size(theme.font_px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.danger_text)
                .child(div().min_w_0().truncate().child(rel.version.clone()))
                .child(div().flex_shrink_0().child(format!("(+{overdue}d)")))
                .into_any_element()
        } else if task.status != flux_core::TaskStatus::Done
            && let Some(days) = rel.release_date.and_then(|d| {
                let delta = today.days_between(d);
                (0..=super::layout::EXPECTED_NEAR_DAYS)
                    .contains(&delta)
                    .then_some(delta)
            })
        {
            // Near-due (0..=3d): opaque surface pill + rose outline so contrast stays >= 4.5:1 on selected rows.
            let up_tokens = theme.release_flag_upcoming;
            let countdown = if days == 0 {
                "· 今".to_string()
            } else {
                format!("· {days}d")
            };
            div()
                .max_w_full()
                .h(px(21.0))
                .px_1p5()
                .rounded(px(4.0))
                .bg(theme.surface)
                .border_1()
                .border_color(up_tokens.pole.opacity(0.65))
                .flex()
                .items_center()
                .gap_0p5()
                .text_size(theme.font_px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(up_tokens.text)
                .child(div().min_w_0().truncate().child(rel.version.clone()))
                .child(div().flex_shrink_0().child(countdown))
                .into_any_element()
        } else {
            // Regular upcoming (>3d or undated): low-saturation neutral gray pill.
            div()
                .max_w_full()
                .h(px(21.0))
                .px_1p5()
                .rounded(px(4.0))
                .bg(theme.surface)
                .border_1()
                .border_color(theme.border)
                .flex()
                .items_center()
                .text_size(theme.font_px(11.0))
                .text_color(theme.text_secondary)
                .child(div().min_w_0().truncate().child(rel.version.clone()))
                .into_any_element()
        }
    } else {
        div()
            .text_size(theme.font_px(12.0))
            .text_color(theme.text_muted)
            .child("—")
            .into_any_element()
    };

    div()
        .id(("release-cell", raw_id))
        .w(px(width))
        .h_full()
        .flex_shrink_0()
        .px_2()
        .border_r_1()
        .border_color(theme.grid_line)
        .flex()
        .items_center()
        .overflow_hidden()
        .cursor_pointer()
        .hover(move |s| s.bg(theme.surface_hover.opacity(0.6)))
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
                    return;
                }
                let pos = point(event.position.x - px(24.0), event.position.y + px(14.0));
                this.open_release_picker(task_id, pos, window, cx);
            }),
        )
        .child(badge)
}

pub(super) fn render_table_horizontal_scrollbar(
    view: &WorkspaceView,
    pane_width: f32,
    total_cols_width: f32,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let track_w = (pane_width - 8.0).max(40.0);
    let safe_total = if total_cols_width.is_finite() && total_cols_width > 0.0 {
        total_cols_width
    } else {
        pane_width.max(1.0)
    };
    let thumb_w = ((pane_width / safe_total) * track_w).clamp(32.0, track_w);
    let max_scroll = (safe_total - pane_width).max(1.0);
    let current_scroll = (-f32::from(view.table_h_scroll.offset().x)).clamp(0.0, max_scroll);
    let thumb_left = (current_scroll / max_scroll) * (track_w - thumb_w);

    div()
        .h(px(H_SCROLLBAR_HEIGHT))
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
            div()
                .relative()
                .w(px(track_w))
                .h(px(H_SCROLLBAR_THUMB_HEIGHT))
                .child(
                    div()
                        .id("table-h-scrollbar-thumb")
                        .absolute()
                        .top_0()
                        .left(px(thumb_left))
                        .w(px(thumb_w))
                        .h(px(H_SCROLLBAR_THUMB_HEIGHT))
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
    let last_visible_col = order.into_iter().rev().find(|&col_idx| visible[col_idx]);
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
                                .right(if last_visible_col == Some(col_idx) {
                                    px(0.0)
                                } else {
                                    px(-3.0)
                                })
                                .w(px(6.0))
                                .h_full()
                                .cursor_col_resize()
                                .hover(move |s| s.bg(theme.accent.opacity(0.45)))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(
                                        move |this, event: &gpui::MouseDownEvent, window, cx| {
                                            cx.stop_propagation();
                                            if event.click_count >= 2 {
                                                this.auto_fit_single_column(col_idx, window, cx);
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

#[allow(clippy::too_many_lines, clippy::too_many_arguments)]
pub(super) fn render_table_group_box(
    view: &WorkspaceView,
    lookup: &TableRowLookup<'_>,
    group: &TaskGroup,
    tasks: &[&Task],
    group_rows: VisibleGroupRows,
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
        "未命名分组".into()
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
            cx.listener(|_this, _event, _window, cx| {
                cx.stop_propagation();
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
        .flex_shrink_0()
        .pr_2()
        .flex()
        .items_center()
        .gap_1()
        .bg(group_color.opacity(0.055))
        .border_b_1()
        .border_color(group_color.opacity(0.14))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _event, window, cx| {
                cx.stop_propagation();
                this.select_group(group_id, cx);
                window.focus(&this.focus_handle, cx);
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                cx.stop_propagation();
                this.open_group_context_menu(group_id, event.position, cx);
            }),
        )
        .when(cx.has_active_drag(), |el| {
            el.when_some(first_task_id, |el, target_tid| {
                let g_raw = u64::try_from(group_id.as_i64()).unwrap_or(0);
                // Top 45%: full-width drop line places dragged tasks OUTSIDE above the group.
                // Bottom 55%: indented group-colored line inserts dragged tasks INSIDE at the top.
                el.child(
                    div()
                        .id(("group-drop-outside-above", g_raw))
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .h(px(14.0))
                        .drag_over::<DraggedGroup>(move |style, _, _, _| {
                            style.border_t_2().border_color(theme.accent)
                        })
                        .drag_over::<DraggedTask>(move |style, _, _, _| {
                            style.border_t_2().border_color(theme.accent)
                        })
                        .on_drop(
                            cx.listener(move |this, dragged: &DraggedGroup, _window, cx| {
                                this.reorder_group(dragged.group_id, target_tid, false, cx);
                            }),
                        )
                        .on_drop(
                            cx.listener(move |this, dragged: &DraggedTask, _window, cx| {
                                this.move_tasks_to_target_with_group(
                                    &dragged.task_ids,
                                    target_tid,
                                    false,
                                    crate::workspace::DropGroupPolicy::Ungroup,
                                    cx,
                                );
                            }),
                        ),
                )
                .child(
                    div()
                        .id(("group-drop-inside-top", g_raw))
                        .absolute()
                        .bottom_0()
                        .left(px(12.0))
                        .right_0()
                        .h(px(18.0))
                        .drag_over::<DraggedTask>(move |style, _, _, _| {
                            style.border_b_2().border_color(group_color)
                        })
                        .on_drop(
                            cx.listener(move |this, dragged: &DraggedTask, _window, cx| {
                                this.move_tasks_to_target_with_group(
                                    &dragged.task_ids,
                                    target_tid,
                                    false,
                                    crate::workspace::DropGroupPolicy::Join(group_id),
                                    cx,
                                );
                            }),
                        ),
                )
            })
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
                        .px_1p5()
                        .rounded_full()
                        .bg(group_color.opacity(if theme.is_dark { 0.16 } else { 0.10 }))
                        .border_1()
                        .border_color(group_color.opacity(0.45))
                        .text_size(theme.font_px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_primary)
                        .child(format!("{}", tasks.len())),
                )
                .into_any_element()
        });

    let last_task_selected = tasks
        .last()
        .is_some_and(|task| view.is_task_selected(task.id));
    div()
        .my(px(GROUP_MARGIN_Y))
        .h(px(box_height))
        .w_full()
        .flex_shrink_0()
        .relative()
        .rounded_l(px(4.0))
        .overflow_hidden()
        .bg(group_color.opacity(0.018))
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
        .when(group_rows.top_spacer > 0.0, |el| {
            el.child(div().w_full().h(px(group_rows.top_spacer)).flex_shrink_0())
        })
        .children(
            tasks[group_rows.start..group_rows.end]
                .iter()
                .enumerate()
                .map(|(rel_idx, task)| {
                    let is_last = group_rows.start + rel_idx + 1 == tasks.len();
                    render_task_table_row(
                        view,
                        lookup,
                        task,
                        widths,
                        visible,
                        is_last,
                        multi_drag_payload,
                        theme,
                        cx,
                    )
                }),
        )
        .when(group_rows.bottom_spacer > 0.0, |el| {
            el.child(
                div()
                    .w_full()
                    .h(px(group_rows.bottom_spacer))
                    .flex_shrink_0(),
            )
        })
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(1.0))
                .bg(frame_border),
        )
        .child(
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .h(px(1.0))
                .bg(if last_task_selected {
                    theme.accent.opacity(0.4)
                } else {
                    frame_border
                }),
        )
}

#[allow(clippy::too_many_lines, clippy::too_many_arguments)]
pub(super) fn render_task_table_row(
    view: &WorkspaceView,
    lookup: &TableRowLookup<'_>,
    task: &Task,
    widths: [f32; 8],
    visible: [bool; 8],
    hide_bottom_border: bool,
    multi_drag_payload: Option<&DraggedTask>,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Stateful<Div> {
    let task_id = task.id;
    let task_start_date = task
        .start_date()
        .unwrap_or_else(flux_core::CivilDate::today);
    let raw_id = u64::try_from(task_id.as_i64()).unwrap_or(0);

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

    let today = flux_core::CivilDate::today();
    let delay_info = super::task_delay_info(task, &view.project_releases, today, &view.calendar);
    let is_past_end = delay_info
        .as_ref()
        .is_some_and(|info| info.past_end_days.is_some());

    let is_dragging = cx.has_active_drag();
    let tier = task.lifecycle_tier(&view.project_releases, today);
    let base_opacity = match tier {
        flux_core::TaskLifecycleTier::Active => 1.0,
        flux_core::TaskLifecycleTier::CoolingOff => 0.78,
        flux_core::TaskLifecycleTier::Historical => {
            let fade = view.history_fade_in.get(&task_id).map_or(1.0, |started| {
                let t = (started.elapsed().as_secs_f32() / 0.115).clamp(0.0, 1.0);
                1.0 - (1.0 - t) * (1.0 - t)
            });
            0.72 * fade
        }
    };
    let _ = base_opacity;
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
            cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                this.click_task_row(task_id, event.modifiers.platform, event.modifiers.shift, cx);
                window.focus(&this.focus_handle, cx);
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
                        &task.links,
                        delay_info.as_ref(),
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
                    2 => {
                        render_assignees_cell(lookup, task, widths[2], theme, cx).into_any_element()
                    }
                    3 => render_stage_dropdown_cell(view, task, widths[3], theme, cx)
                        .into_any_element(),
                    4 => render_release_cell(lookup, task, widths[4], theme, cx).into_any_element(),
                    5 => render_date_picker_cell(
                        view,
                        DatePickerCellProps {
                            task_id,
                            field: DateField::StartDate,
                            selected_date: task.start_date(),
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
                            selected_date: task.end_date(),
                            is_danger: is_past_end,
                            width: widths[6],
                            theme,
                        },
                        cx,
                    )
                    .into_any_element(),
                    7 => {
                        let preview: SharedString = if task.description.trim().is_empty() {
                            "—".into()
                        } else {
                            view.markdown_cache
                                .get_or_parse(
                                    crate::markdown::MarkdownEntityKey::Task(task_id),
                                    &task.description,
                                )
                                .first_line
                                .clone()
                        };
                        div()
                            .w(px(widths[7]))
                            .h_full()
                            .flex_shrink_0()
                            .px_2()
                            .border_r_1()
                            .border_color(theme.grid_line)
                            .flex()
                            .items_center()
                            .overflow_hidden()
                            .child(
                                div()
                                    .w_full()
                                    .text_size(theme.font_px(12.0))
                                    .text_color(if task.description.trim().is_empty() {
                                        theme.text_muted
                                    } else {
                                        theme.text_secondary
                                    })
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(preview),
                            )
                            .into_any_element()
                    }
                    _ => div().into_any_element(),
                }),
        )
        .when(is_dragging, |el| {
            let half_h = ROW_HEIGHT * 0.5;
            let in_group_last_row = hide_bottom_border && task.group_id.is_some();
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
            .when(in_group_last_row, |el| {
                // Split the bottom half of the last grouped row into an indented
                // inner-bottom zone and a full-bleed outer-below exit zone.
                el.child(
                    div()
                        .id(("task-drop-inside-bottom", raw_id))
                        .absolute()
                        .bottom(px(10.0))
                        .left(px(12.0))
                        .right_0()
                        .h(px(10.0))
                        .drag_over::<DraggedTask>(move |style, _, _, _| {
                            style.border_b_2().border_color(theme.accent)
                        })
                        .on_drop(
                            cx.listener(move |this, dragged: &DraggedTask, _window, cx| {
                                this.move_tasks_to_target(&dragged.task_ids, task_id, true, cx);
                            }),
                        ),
                )
                .child(
                    div()
                        .id(("task-drop-outside-below", raw_id))
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .h(px(10.0))
                        .drag_over::<DraggedTask>(move |style, _, _, _| {
                            style.border_b_2().border_color(theme.accent)
                        })
                        .drag_over::<DraggedGroup>(move |style, _, _, _| {
                            style.border_b_2().border_color(theme.accent)
                        })
                        .on_drop(
                            cx.listener(move |this, dragged: &DraggedTask, _window, cx| {
                                this.move_tasks_to_target_with_group(
                                    &dragged.task_ids,
                                    task_id,
                                    true,
                                    crate::workspace::DropGroupPolicy::Ungroup,
                                    cx,
                                );
                            }),
                        )
                        .on_drop(
                            cx.listener(move |this, dragged: &DraggedGroup, _window, cx| {
                                this.reorder_group(dragged.group_id, task_id, true, cx);
                            }),
                        ),
                )
            })
            .when(!in_group_last_row, |el| {
                el.child(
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
        })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_title_cell_with_drag_handle(
    view: &WorkspaceView,
    task_id: TaskId,
    width: f32,
    display_text: SharedString,
    links: &[TaskLink],
    delay_info: Option<&super::TaskDelayInfo>,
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
    let drag_handle = render_drag_handle(task_id, raw_id, drag_payload, theme, cx);
    let content_area = render_title_content(
        task_id,
        raw_id,
        width,
        display_text,
        links,
        delay_info,
        active_input,
        theme,
        cx,
    );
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

fn render_drag_handle(
    task_id: TaskId,
    raw_id: u64,
    drag_payload: DraggedTask,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> gpui::Stateful<Div> {
    div()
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
            cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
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
                window.focus(&this.focus_handle, cx);
            }),
        )
        .on_drag(drag_payload, |dragged, _, _, cx| {
            let title = dragged.title.clone();
            cx.new(|_| DragTaskPreview { title })
        })
        .child("⋮⋮")
}

#[allow(clippy::too_many_arguments)]
fn render_title_content(
    task_id: TaskId,
    raw_id: u64,
    width: f32,
    display_text: SharedString,
    links: &[TaskLink],
    delay_info: Option<&super::TaskDelayInfo>,
    active_input: Option<Entity<TextInput>>,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Stateful<Div> {
    let content_area = div()
        .id(("title-cell", raw_id))
        .flex_1()
        .min_w_0()
        .h_full()
        .pr_1p5()
        .flex()
        .items_center();
    if let Some(input) = active_input {
        return content_area
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_this, _event, _window, cx| {
                    cx.stop_propagation();
                }),
            )
            .child(input);
    }
    let first_link = (width >= 96.0).then(|| links.first().cloned()).flatten();
    content_area
        .cursor_text()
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
                    window.focus(&this.focus_handle, cx);
                } else {
                    this.begin_task_cell_edit(task_id, EditableField::Title, window, cx);
                }
            }),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .w_full()
                .min_w_0()
                .px_1()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(theme.font_px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_primary)
                        .truncate()
                        .child(display_text),
                )
                .when_some(first_link, |el, link| {
                    el.child(render_title_link_pill(
                        task_id,
                        &link,
                        links.len(),
                        raw_id,
                        theme,
                        cx,
                    ))
                })
                .when_some(delay_info, |el, info| {
                    el.child(render_title_delay_badge(raw_id, info, theme))
                }),
        )
}

fn render_title_delay_badge(
    raw_id: u64,
    info: &super::TaskDelayInfo,
    theme: Theme,
) -> Stateful<Div> {
    let tooltip_text: SharedString = info.tooltip_summary().into();
    let label = info
        .headline_days()
        .map_or_else(|| "!".to_string(), |days| format!("{days}d"));
    div()
        .id(("task-delay-badge", raw_id))
        .flex_shrink_0()
        .h(px(16.0))
        .min_w(px(24.0))
        .px(px(5.0))
        .rounded(px(4.0))
        .bg(theme.danger.opacity(0.88))
        .flex()
        .items_center()
        .justify_center()
        .text_size(theme.font_px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.on_accent)
        .whitespace_nowrap()
        .tooltip(move |_window, cx| {
            let text = tooltip_text.clone();
            cx.new(|_| LinkBadgeTooltip { text, theme }).into()
        })
        .child(label)
}

struct LinkBadgeTooltip {
    text: SharedString,
    theme: Theme,
}

impl gpui::Render for LinkBadgeTooltip {
    fn render(
        &mut self,
        _window: &mut gpui::Window,
        _cx: &mut Context<'_, Self>,
    ) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded(px(6.0))
            .bg(self.theme.surface_elevated)
            .border_1()
            .border_color(self.theme.border)
            .shadow_md()
            .text_size(self.theme.font_px(11.0))
            .text_color(self.theme.text_primary)
            .whitespace_nowrap()
            .child(self.text.clone())
    }
}

fn render_title_link_pill(
    task_id: TaskId,
    first_link: &TaskLink,
    total_links: usize,
    raw_id: u64,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> gpui::Stateful<Div> {
    let group_name: SharedString = format!("title-link-icon-group-{raw_id}").into();
    if total_links <= 1 {
        let tooltip_text: SharedString = format!("{} ↗", first_link.display_title()).into();
        let url = first_link.url.clone();
        div()
            .id(("task-link-pill", raw_id))
            .group(group_name.clone())
            .flex_shrink_0()
            .size(px(20.0))
            .rounded(px(4.0))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |s| s.bg(theme.surface_hover))
            .tooltip(move |_window, cx| {
                cx.new(|_| LinkBadgeTooltip {
                    text: tooltip_text.clone(),
                    theme,
                })
                .into()
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _event, _window, cx| {
                    cx.stop_propagation();
                    crate::markdown::open_validated_url(this, &url, cx);
                }),
            )
            .child(
                gpui::svg()
                    .path("link.svg")
                    .size(px(12.0))
                    .flex_shrink_0()
                    .text_color(theme.text_muted)
                    .group_hover(group_name, move |s| s.text_color(theme.text_primary)),
            )
    } else {
        let tooltip_text: SharedString = format!("{total_links} 个关联链接").into();
        div()
            .id(("task-link-pill", raw_id))
            .group(group_name.clone())
            .flex_shrink_0()
            .h(px(20.0))
            .px_1()
            .rounded(px(4.0))
            .flex()
            .items_center()
            .gap_0p5()
            .cursor_pointer()
            .hover(move |s| s.bg(theme.surface_hover))
            .tooltip(move |_window, cx| {
                cx.new(|_| LinkBadgeTooltip {
                    text: tooltip_text.clone(),
                    theme,
                })
                .into()
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                    cx.stop_propagation();
                    let pos = point(event.position.x - px(40.0), event.position.y + px(14.0));
                    this.open_task_links_popover(task_id, pos, cx);
                }),
            )
            .child(
                gpui::svg()
                    .path("link.svg")
                    .size(px(12.0))
                    .flex_shrink_0()
                    .text_color(theme.text_muted)
                    .group_hover(group_name.clone(), move |s| {
                        s.text_color(theme.text_primary)
                    }),
            )
            .child(
                div()
                    .text_size(theme.font_px(10.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text_muted)
                    .group_hover(group_name, move |s| s.text_color(theme.text_primary))
                    .child(format!("{total_links}")),
            )
    }
}

#[allow(clippy::too_many_lines)]
pub(super) fn render_task_links_popover(
    view: &WorkspaceView,
    popover: crate::workspace::TaskLinksPopover,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Option<gpui::AnyElement> {
    let task = view.tasks.iter().find(|t| t.id == popover.task_id)?;
    let task_id = task.id;
    let links = task.links.clone();
    if links.is_empty() {
        return None;
    }

    let mut list = div().flex().flex_col().gap(px(2.0));
    for (idx, link) in links.into_iter().enumerate() {
        let title = link.display_title();
        let url = link.url;
        list = list.child(
            div()
                .id(("task-links-pop-row", idx))
                .w_full()
                .h(px(28.0))
                .px_2()
                .rounded(px(5.0))
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .cursor_pointer()
                .hover(move |s| s.bg(theme.surface_hover))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _event, window, cx| {
                        cx.stop_propagation();
                        this.clear_all_popovers();
                        crate::markdown::open_validated_url(this, &url, cx);
                        window.focus(&this.focus_handle, cx);
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            gpui::svg()
                                .path("link.svg")
                                .size(px(12.0))
                                .flex_shrink_0()
                                .text_color(theme.accent_text),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(theme.font_px(12.0))
                                .text_color(theme.text_primary)
                                .child(title),
                        ),
                )
                .child(
                    gpui::svg()
                        .path("external-link.svg")
                        .size(px(11.0))
                        .flex_shrink_0()
                        .text_color(theme.text_muted),
                ),
        );
    }

    Some(
        gpui::deferred(
            gpui::anchored()
                .position(popover.position)
                .snap_to_window_with_margin(px(8.0))
                .child(
                    div()
                        .id("task-links-popover")
                        .w(px(240.0))
                        .p_1p5()
                        .rounded(px(9.0))
                        .bg(theme.surface_elevated)
                        .border_1()
                        .border_color(theme.border)
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|_this, _event, _window, cx| cx.stop_propagation()),
                        )
                        .on_mouse_down_out(cx.listener({
                            let popover_gen = view.popover_gen;
                            move |this, _event, window, cx| {
                                this.schedule_popover_dismiss_on_outside_click(
                                    popover_gen,
                                    false,
                                    window,
                                    cx,
                                );
                            }
                        }))
                        .child(list)
                        .child(div().h(px(1.0)).mx_1().bg(theme.grid_line))
                        .child(
                            div()
                                .id("task-links-pop-manage")
                                .w_full()
                                .h(px(26.0))
                                .px_2()
                                .rounded(px(5.0))
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .text_size(theme.font_px(11.5))
                                .text_color(theme.text_muted)
                                .hover(move |s| {
                                    s.bg(theme.surface_hover).text_color(theme.text_primary)
                                })
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _event, window, cx| {
                                        cx.stop_propagation();
                                        this.open_task_links_in_inspector(
                                            task_id, true, window, cx,
                                        );
                                    }),
                                )
                                .child("+ 管理 / 添加链接…"),
                        ),
                ),
        )
        .with_priority(3)
        .into_any_element(),
    )
}

#[allow(clippy::too_many_lines)]
fn render_assignees_cell(
    lookup: &TableRowLookup<'_>,
    task: &Task,
    width: f32,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Stateful<Div> {
    let task_id = task.id;
    let raw_id = u64::try_from(task_id.as_i64()).unwrap_or(0);
    let display_text: SharedString = if task.assignees.is_empty() {
        "".into()
    } else {
        format_assignees(&task.assignees).into()
    };
    let has_departed = task.status != flux_core::TaskStatus::Done
        && task.assignees.iter().any(|name| {
            lookup
                .departed_members
                .iter()
                .any(|item| flux_core::member_name_eq(item, name))
        });
    div()
        .id(("assignees", raw_id))
        .relative()
        .w(px(width))
        .h_full()
        .px_1p5()
        .flex_shrink_0()
        .flex()
        .items_center()
        .border_r_1()
        .border_color(theme.grid_line)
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
                    this.open_assignee_picker(
                        task_id,
                        point(event.position.x, event.position.y + px(18.0)),
                        window,
                        cx,
                    );
                }
            }),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .px_1()
                .flex()
                .items_center()
                .gap_1()
                .text_size(theme.font_px(13.0))
                .text_color(if task.assignees.is_empty() {
                    theme.text_muted
                } else {
                    theme.text_primary
                })
                .child(div().min_w_0().truncate().child(display_text))
                .when(has_departed, |el| {
                    el.child(
                        div()
                            .flex_shrink_0()
                            .px_1()
                            .rounded(px(3.0))
                            .bg(theme.surface_hover)
                            .text_size(theme.font_px(10.0))
                            .text_color(theme.text_muted)
                            .child("离职"),
                    )
                }),
        )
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
                    let pos = point(event.position.x - px(24.0), event.position.y + px(14.0));
                    this.toggle_dropdown(task_id, DropdownKind::Priority, pos, window, cx);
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
                                .on_mouse_down_out(cx.listener({
                                    let popover_gen = view.popover_gen;
                                    move |this, _event, window, cx| {
                                        this.schedule_popover_dismiss_on_outside_click(
                                            popover_gen,
                                            false,
                                            window,
                                            cx,
                                        );
                                    }
                                }))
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
                .with_priority(2),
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
    let lifecycle = task.lifecycle();
    let color: Hsla = theme.task_stage_pair(task).text;
    let label: SharedString = task.stage_display_label().into();
    let (pill_bg, pill_border, dot_prefix) = match lifecycle {
        flux_core::TaskLifecycle::NotStarted => (theme.surface_hover, theme.border, None),
        flux_core::TaskLifecycle::WaitingForStage(_) => {
            (theme.surface, color.opacity(0.60), Some("○"))
        }
        flux_core::TaskLifecycle::Blocked(_) => (
            theme.danger.opacity(0.14),
            theme.danger.opacity(0.55),
            Some("⊗"),
        ),
        flux_core::TaskLifecycle::ActiveStage(_) => (
            theme.opaque_tint_on_light(color, 0.10, 0.15),
            color.opacity(0.28),
            Some("●"),
        ),
        flux_core::TaskLifecycle::ReadyToShip | flux_core::TaskLifecycle::Shipped { .. } => (
            theme.opaque_tint_on_light(theme.stage_release.fill, 0.10, 0.15),
            theme.stage_release.text.opacity(0.35),
            Some("●"),
        ),
    };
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
                    let pos = point(event.position.x - px(36.0), event.position.y + px(14.0));
                    this.toggle_dropdown(task_id, DropdownKind::Stage, pos, window, cx);
                }
            }),
        )
        .child(
            div()
                .px_2()
                .py_0p5()
                .rounded(px(5.0))
                .bg(pill_bg)
                .border_1()
                .border_color(pill_border)
                .flex()
                .items_center()
                .gap_1()
                .text_size(theme.font_px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(color)
                .whitespace_nowrap()
                .when_some(dot_prefix, |el, dot| {
                    el.child(div().text_size(theme.font_px(10.0)).child(dot))
                })
                .child(format!("{label} ▾")),
        )
        .when_some(open_dropdown, |el, dropdown| {
            el.child(render_stage_menu(view, task, dropdown, theme, cx))
        })
}

/// Renders a clean blank quick-add row anchored at the end of the active iteration section.
pub(super) fn render_active_quick_add_row(
    view: &WorkspaceView,
    row_idx: usize,
    widths: [f32; 8],
    visible: [bool; 8],
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Stateful<Div> {
    let active_input = view.active_cell_edit().and_then(|edit| {
        if edit.target == CellEditTarget::NewRowTitle(row_idx) {
            Some(edit.input.clone())
        } else {
            None
        }
    });

    let title_cell = div()
        .id(("active-quick-add-title-cell", row_idx))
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
                    this.begin_blank_row_edit(row_idx, window, cx);
                }),
            )
    };

    let mut title_cell_opt = Some(title_cell);
    div()
        .id(("active-quick-add-row", row_idx))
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
            cx.listener(|this, _event, window, cx| {
                cx.stop_propagation();
                if this.active_cell_edit().is_some() {
                    this.commit_cell_edit(cx);
                }
                if this.group_name_edit().is_some() {
                    this.commit_group_name_edit(cx);
                }
                this.dismiss_overlays(cx);
                window.focus(&this.focus_handle, cx);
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

/// Renders one of the two blank quick-add rows at the bottom of the expanded Backlog section.
pub(super) fn render_backlog_quick_add_row(
    view: &WorkspaceView,
    row_idx: usize,
    widths: [f32; 8],
    visible: [bool; 8],
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Stateful<Div> {
    let active_input = view.active_cell_edit().and_then(|edit| {
        if edit.target == CellEditTarget::NewBacklogRowTitle(row_idx) {
            Some(edit.input.clone())
        } else {
            None
        }
    });

    let title_cell = div()
        .id(("backlog-quick-add-title-cell", row_idx))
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
                    this.begin_backlog_row_edit(row_idx, window, cx);
                }),
            )
    };

    let mut title_cell_opt = Some(title_cell);
    div()
        .id(("backlog-quick-add-row", row_idx))
        .h(px(ROW_HEIGHT))
        .flex_shrink_0()
        .flex()
        .items_center()
        .border_b_1()
        .border_color(theme.grid_line)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _event, window, cx| {
                cx.stop_propagation();
                if this.active_cell_edit().is_some() {
                    this.commit_cell_edit(cx);
                }
                if this.group_name_edit().is_some() {
                    this.commit_group_name_edit(cx);
                }
                this.dismiss_overlays(cx);
                window.focus(&this.focus_handle, cx);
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

/// Renders a non-interactive static filler row used only to pad the table viewport height.
pub(super) fn render_blank_table_row(
    view: &WorkspaceView,
    blank_idx: usize,
    widths: [f32; 8],
    visible: [bool; 8],
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Stateful<Div> {
    div()
        .id(("blank-row", blank_idx))
        .h(px(ROW_HEIGHT))
        .flex_shrink_0()
        .flex()
        .items_center()
        .border_b_1()
        .border_color(theme.grid_line)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _event, window, cx| {
                cx.stop_propagation();
                if this.active_cell_edit().is_some() {
                    this.commit_cell_edit(cx);
                }
                if this.group_name_edit().is_some() {
                    this.commit_group_name_edit(cx);
                }
                this.dismiss_overlays(cx);
                window.focus(&this.focus_handle, cx);
            }),
        )
        .children(
            view.col_order
                .into_iter()
                .filter(|&col_idx| visible[col_idx])
                .map(|col_idx| empty_cell(widths[col_idx], theme)),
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
