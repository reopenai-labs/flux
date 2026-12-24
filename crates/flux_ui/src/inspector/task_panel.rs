use std::sync::Arc;

use flux_core::{
    GROUP_COLORS, MemberStatus, StageState, Task, TaskGroup, TaskId, TaskPriority, TaskStatus,
    format_assignees,
};
use gpui::{
    AnyElement, Context, Div, Focusable, FontFeatures, FontWeight, Hsla, MouseButton, SharedString,
    Window, div, prelude::*, px, rgb, svg,
};

use crate::Theme;
use crate::workspace::{DateField, MarkdownTarget, WorkspaceView};

use super::{
    compose_task_space_url, compute_notes_height_bounds, render_inline_markdown_section,
    render_inspector_close_button,
};

#[allow(clippy::cast_precision_loss)]
fn estimate_task_other_sections_height(view: &WorkspaceView, task: &Task) -> f32 {
    let header_h = 74.0;
    let props_h = 186.0
        + if view.inspector_group_picker_open {
            (view.task_groups.len() + 1) as f32 * 28.0 + 14.0
        } else {
            0.0
        };
    let links_rows = task.links.len();
    let adding_h = if view.inspector_adding_link || view.inspector_link_edit_index.is_some() {
        98.0
    } else {
        0.0
    };
    let links_body_h = if links_rows == 0 {
        22.0
    } else {
        (links_rows as f32) * 35.0 - 6.0
    };
    let links_h = 57.0 + links_body_h + adding_h;
    let notes_chrome_h = 70.0;
    let stages_h = 36.0 + (task.stages.len() as f32) * 32.0;
    header_h + props_h + links_h + notes_chrome_h + stages_h + 16.0
}

fn tabular_nums() -> FontFeatures {
    static TNUM: std::sync::LazyLock<FontFeatures> =
        std::sync::LazyLock::new(|| FontFeatures(Arc::new(vec![("tnum".to_string(), 1)])));
    TNUM.clone()
}

pub(crate) fn render_task_panel(
    view: &mut WorkspaceView,
    _window: &mut Window,
    body_viewport_h: f32,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> (Div, Option<Div>, bool) {
    if let Some(group_id) = view.selected_group_id
        && let Some(group) = view
            .task_groups
            .iter()
            .find(|group| group.id == group_id)
            .cloned()
    {
        let (body, footer) = render_group_state(view, &group, theme, cx);
        return (body, footer, true);
    }
    let selected_ids: Vec<TaskId> = view
        .selected_task_ids
        .iter()
        .copied()
        .filter(|id| view.tasks.iter().any(|task| task.id == *id))
        .collect();
    if selected_ids.len() >= 2 {
        let tasks: Vec<Task> = view
            .tasks
            .iter()
            .filter(|task| selected_ids.contains(&task.id))
            .cloned()
            .collect();
        let (body, footer) = render_multi_state(view, &tasks, theme, cx);
        return (body, footer, true);
    }
    if let Some(task_id) = view
        .selected_task_id
        .or_else(|| selected_ids.first().copied())
        && let Some(task) = view.tasks.iter().find(|task| task.id == task_id).cloned()
    {
        return render_single_task(view, &task, body_viewport_h, theme, cx);
    }
    (render_empty_task_state(theme, cx), None, false)
}

fn render_empty_task_state(theme: Theme, cx: &mut Context<'_, WorkspaceView>) -> Div {
    div()
        .w_full()
        .flex_1()
        .flex()
        .flex_col()
        .child(
            div()
                .w_full()
                .flex()
                .justify_end()
                .child(render_inspector_close_button(theme, cx)),
        )
        .child(
            div()
                .w_full()
                .py(px(72.0))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2p5()
                .child(
                    svg()
                        .path("inspector-task.svg")
                        .size(px(24.0))
                        .text_color(theme.text_muted),
                )
                .child(
                    div()
                        .text_size(theme.font_px(12.5))
                        .text_color(theme.text_muted)
                        .child("选择任务查看详情"),
                ),
        )
}

// ── State B: Single Task ──────────────────────────────────────────────────────

fn render_single_task(
    view: &mut WorkspaceView,
    task: &Task,
    body_viewport_h: f32,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> (Div, Option<Div>, bool) {
    let task_id = task.id;
    let description = task.description.clone();
    let other_h = estimate_task_other_sections_height(view, task);
    let notes_bounds = compute_notes_height_bounds(body_viewport_h, other_h);
    let effective_notes_h = if view.inspector_desc_resized {
        view.inspector_desc_height
            .clamp(notes_bounds.0, notes_bounds.1)
    } else {
        notes_bounds.0
    };
    let needs_scroll = other_h + effective_notes_h > body_viewport_h + 1.0;
    let today = flux_core::CivilDate::today();
    let delay_info =
        crate::gantt::task_delay_info(task, &view.project_releases, today, &view.calendar);
    let mut panel = div().flex().flex_col().w_full();
    panel = panel.child(render_task_header(view, task, theme, cx));
    panel = panel.child(render_task_properties(
        view,
        task,
        delay_info.as_ref(),
        theme,
        cx,
    ));
    panel = panel.child(render_task_links(view, task, theme, cx));
    panel = panel.child(render_inline_markdown_section(
        view,
        MarkdownTarget::Task(task_id),
        &description,
        "添加备注…",
        notes_bounds,
        theme,
        cx,
    ));
    panel = panel.child(render_task_stages(task, delay_info.as_ref(), theme, cx));
    if let Some(error) = view.inspector_error.clone() {
        panel = panel.child(
            div()
                .pb_2()
                .text_size(theme.font_px(11.5))
                .text_color(theme.danger)
                .child(error),
        );
    }
    (
        panel,
        Some(render_task_footer(view, task_id, theme, cx)),
        needs_scroll,
    )
}

fn render_task_header(
    view: &WorkspaceView,
    task: &Task,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let task_id = task.id;
    let segmented_priority = render_segmented_priority(
        Some(task.priority),
        "inspector-priority",
        move |this, priority, cx| this.select_task_priority(task_id, priority, cx),
        theme,
        cx,
    );

    let stage_label: String = task.stage_display_label();
    let stage_color = theme.task_stage_pair(task).text;
    let stage_chip = div()
        .id("inspector-stage-chip")
        .h(px(24.0))
        .px_2()
        .rounded(px(6.0))
        .bg(stage_color.opacity(0.12))
        .flex()
        .items_center()
        .gap_1p5()
        .cursor_pointer()
        .hover(move |s| s.bg(stage_color.opacity(0.20)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                cx.stop_propagation();
                this.toggle_dropdown(
                    task_id,
                    crate::workspace::DropdownKind::Stage,
                    gpui::point(event.position.x - px(260.0), event.position.y + px(18.0)),
                    window,
                    cx,
                );
            }),
        )
        .child(div().size(px(6.5)).rounded_full().bg(stage_color))
        .child(
            div()
                .text_size(theme.font_px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(stage_color)
                .child(stage_label),
        );

    div()
        .w_full()
        .pb(px(12.0))
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap_1p5()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(view.inspector_task_title_input.clone()),
                )
                .child(render_inspector_close_button(theme, cx)),
        )
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(segmented_priority)
                .child(stage_chip),
        )
}

fn render_segmented_priority(
    active_priority: Option<TaskPriority>,
    id_prefix: &'static str,
    on_select: impl Fn(&mut WorkspaceView, TaskPriority, &mut Context<'_, WorkspaceView>)
    + Copy
    + 'static,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    div()
        .h(px(24.0))
        .p(px(2.0))
        .rounded(px(6.0))
        .bg(theme.surface)
        .border_1()
        .border_color(theme.grid_line)
        .flex()
        .items_center()
        .gap(px(2.0))
        .children(TaskPriority::ALL.into_iter().map(|priority| {
            let active = active_priority == Some(priority);
            let color = theme.priority_pair(priority).text;
            div()
                .id((id_prefix, u64::from(priority.as_str().as_bytes()[1])))
                .h(px(18.0))
                .px_2()
                .rounded(px(4.0))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .text_size(theme.font_px(11.0))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if active { color } else { theme.text_muted })
                .when(active, |el| el.bg(theme.surface_elevated).shadow_sm())
                .when(!active, |el| {
                    el.hover(move |s| s.text_color(theme.text_primary))
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _event, _window, cx| {
                        cx.stop_propagation();
                        on_select(this, priority, cx);
                    }),
                )
                .child(priority.as_str())
        }))
}

fn render_property_row(label: &'static str, value: AnyElement, theme: Theme) -> Div {
    div()
        .w_full()
        .min_h(px(28.0))
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .w(px(64.0))
                .flex_shrink_0()
                .text_size(theme.font_px(12.0))
                .text_color(theme.text_muted)
                .child(label),
        )
        .child(div().flex_1().min_w_0().child(value))
}

#[allow(clippy::too_many_lines)]
fn render_task_properties(
    view: &WorkspaceView,
    task: &Task,
    delay_info: Option<&crate::gantt::TaskDelayInfo>,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let task_id = task.id;
    let assignee_btn = render_task_assignee_button(view, task, theme, cx);
    let group_btn = render_task_group_dropdown(view, task, theme, cx);
    let release_btn = render_task_release_button(view, task, delay_info, theme, cx);
    let is_backlog = task.is_in_backlog();
    let can_return_backlog = !is_backlog && task.status != flux_core::TaskStatus::Done;
    let past_end_days = delay_info.and_then(|info| info.past_end_days);
    let start_btn = render_date_field_button(
        task_id,
        DateField::StartDate,
        task.start_date(),
        None,
        theme,
        cx,
    );
    let end_btn = render_date_field_button(
        task_id,
        DateField::EndDate,
        task.end_date(),
        past_end_days,
        theme,
        cx,
    );

    div()
        .w_full()
        .py(px(14.0))
        .border_t_1()
        .border_color(theme.grid_line)
        .flex()
        .flex_col()
        .when(is_backlog, |el| {
            el.child(
                div()
                    .pb_2()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(theme.font_px(11.5))
                            .text_color(theme.text_muted)
                            .child("位于规划事项（关联里程碑后自动排期）"),
                    )
                    .child(
                        div()
                            .id("inspector-schedule-backlog-btn")
                            .h(px(24.0))
                            .px_2p5()
                            .rounded(px(5.0))
                            .bg(theme.accent_fill)
                            .text_size(theme.font_px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.on_accent)
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .hover(move |s| s.bg(theme.accent_fill_hover))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                                    cx.stop_propagation();
                                    this.open_release_picker(task_id, ev.position, window, cx);
                                }),
                            )
                            .child("关联里程碑"),
                    ),
            )
        })
        .when(can_return_backlog, |el| {
            el.child(
                div().pb_2().flex().justify_end().child(
                    div()
                        .id("inspector-return-backlog-btn")
                        .h(px(22.0))
                        .px_2()
                        .rounded(px(5.0))
                        .bg(theme.sidebar)
                        .border_1()
                        .border_color(theme.border)
                        .text_size(theme.font_px(11.0))
                        .text_color(theme.text_secondary)
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.surface_hover))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _ev, _window, cx| {
                                cx.stop_propagation();
                                this.move_task_to_backlog(task_id, cx);
                            }),
                        )
                        .child("移入规划事项"),
                ),
            )
        })
        .gap_1()
        .child(render_property_row("负责人", assignee_btn, theme))
        .child(render_property_row("分组", group_btn, theme))
        .child(render_property_row("所属里程碑", release_btn, theme))
        .child(render_property_row("开始日期", start_btn, theme))
        .child(render_property_row("结束日期", end_btn, theme))
}

fn render_task_release_button(
    view: &WorkspaceView,
    task: &Task,
    delay_info: Option<&crate::gantt::TaskDelayInfo>,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> AnyElement {
    let task_id = task.id;
    let release = task
        .release_id
        .and_then(|rid| view.project_releases.iter().find(|r| r.id == rid));
    let launch_at_risk = delay_info.is_some_and(|info| info.launch_at_risk);
    let ready_to_ship_overdue_note = delay_info
        .filter(|info| info.ready_to_ship_milestone_overdue)
        .map(|info| {
            info.release_overdue_days.map_or_else(
                || "所属里程碑已逾期尚未发布".to_string(),
                |days| format!("所属里程碑已逾期 {days} 天尚未发布"),
            )
        });
    let (label, color): (SharedString, Hsla) = if let Some(rel) = release {
        if rel.released {
            let suffix = rel
                .release_date
                .map_or_else(String::new, |d| format!(" · {}", d.format_iso()));
            (format!("{} ✓{suffix}", rel.version).into(), theme.success)
        } else if launch_at_risk
            && let Some(overdue) = delay_info.and_then(|info| info.release_overdue_days)
        {
            (
                format!("⚠ {} (+{overdue}d)", rel.version).into(),
                theme.danger,
            )
        } else {
            let suffix = rel
                .release_date
                .map_or_else(String::new, |d| format!(" · {}", d.format_iso()));
            (
                format!("{}{suffix}", rel.version).into(),
                theme.text_primary,
            )
        }
    } else {
        ("未分配".into(), theme.text_muted)
    };

    let button = div()
        .id("inspector-task-release-btn")
        .w_full()
        .h(px(28.0))
        .px_2()
        .rounded(px(6.0))
        .flex()
        .items_center()
        .justify_between()
        .gap_1p5()
        .cursor_pointer()
        .text_size(theme.font_px(12.5))
        .font_features(tabular_nums())
        .text_color(color)
        .hover(move |s| s.bg(theme.surface_hover))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                cx.stop_propagation();
                let pos = gpui::point(event.position.x - px(160.0), event.position.y + px(14.0));
                this.open_release_picker(task_id, pos, window, cx);
            }),
        )
        .child(div().min_w_0().truncate().child(label))
        .child(
            gpui::svg()
                .path("chevron-down.svg")
                .size(px(12.0))
                .flex_shrink_0()
                .text_color(theme.text_muted),
        );

    if let Some(note) = ready_to_ship_overdue_note {
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(button)
            .child(
                div()
                    .px_2()
                    .text_size(theme.font_px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.danger)
                    .child(note),
            )
            .into_any_element()
    } else {
        button.into_any_element()
    }
}

#[allow(clippy::too_many_lines)]
fn render_task_assignee_button(
    view: &WorkspaceView,
    task: &Task,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> AnyElement {
    let task_id = task.id;
    let has_departed = task.status != TaskStatus::Done
        && task.assignees.iter().any(|name| {
            view.project_members.iter().any(|member| {
                member.status == MemberStatus::Departed
                    && flux_core::member_name_eq(&member.name, name)
            })
        });
    let first_initial = task
        .assignees
        .first()
        .and_then(|name| name.chars().next())
        .map(|ch| ch.to_uppercase().to_string());
    let display = if task.assignees.is_empty() {
        "未分配".to_string()
    } else {
        format_assignees(&task.assignees)
    };
    let is_empty = task.assignees.is_empty();

    div()
        .id("inspector-assignee-trigger")
        .group("assignee-trigger-group")
        .w_full()
        .h(px(28.0))
        .px_2()
        .rounded(px(6.0))
        .flex()
        .items_center()
        .justify_between()
        .gap_1p5()
        .cursor_pointer()
        .hover(move |s| s.bg(theme.surface_hover))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                cx.stop_propagation();
                this.open_assignee_picker(
                    task_id,
                    gpui::point(event.position.x - px(160.0), event.position.y + px(14.0)),
                    window,
                    cx,
                );
            }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap_1p5()
                .when_some(first_initial, |el, initial| {
                    el.child(
                        div()
                            .size(px(16.0))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(theme.accent.opacity(0.14))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(theme.font_px(10.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.accent_text)
                            .child(initial),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(theme.font_px(12.5))
                        .text_color(if is_empty {
                            theme.text_muted
                        } else {
                            theme.text_primary
                        })
                        .child(display),
                )
                .when(has_departed, |el| {
                    el.child(
                        div()
                            .px_1()
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(theme.warning.fill.opacity(0.14))
                            .text_size(theme.font_px(10.0))
                            .text_color(theme.warning.text)
                            .child("已离职"),
                    )
                }),
        )
        .child(
            svg()
                .path("chevron-down.svg")
                .size(px(12.0))
                .flex_shrink_0()
                .text_color(theme.text_muted)
                .group_hover("assignee-trigger-group", move |s| {
                    s.text_color(theme.text_secondary)
                }),
        )
        .into_any_element()
}

#[allow(clippy::too_many_lines)]
fn render_task_group_dropdown(
    view: &WorkspaceView,
    task: &Task,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> AnyElement {
    let task_id = task.id;
    let current_group = task
        .group_id
        .and_then(|gid| view.task_groups.iter().find(|g| g.id == gid))
        .cloned();
    let open = view.inspector_group_picker_open;
    let groups = view.task_groups.clone();

    let mut wrapper = div().relative().w_full().flex().flex_col().gap_1().child(
        div()
            .id("inspector-group-trigger")
            .group("group-trigger-group")
            .w_full()
            .h(px(28.0))
            .px_2()
            .rounded(px(6.0))
            .flex()
            .items_center()
            .justify_between()
            .gap_1p5()
            .cursor_pointer()
            .hover(move |s| s.bg(theme.surface_hover))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _event, _window, cx| {
                    cx.stop_propagation();
                    let next = !this.inspector_group_picker_open;
                    this.dismiss_inspector_transient_state(cx);
                    this.inspector_group_picker_open = next;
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
                    .when_some(current_group.as_ref(), |el, group| {
                        let color: Hsla = rgb(group.color_hex).into();
                        el.child(div().size(px(8.0)).rounded_full().bg(color))
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(theme.font_px(12.5))
                            .text_color(if current_group.is_some() {
                                theme.text_primary
                            } else {
                                theme.text_muted
                            })
                            .child(current_group.as_ref().map_or_else(
                                || "无分组".to_string(),
                                |g| {
                                    if g.name.trim().is_empty() {
                                        "未命名分组".to_string()
                                    } else {
                                        g.name.clone()
                                    }
                                },
                            )),
                    ),
            )
            .child(
                svg()
                    .path("chevron-down.svg")
                    .size(px(12.0))
                    .flex_shrink_0()
                    .text_color(theme.text_muted)
                    .group_hover("group-trigger-group", move |s| {
                        s.text_color(theme.text_secondary)
                    }),
            ),
    );

    if open {
        let mut menu = div()
            .w_full()
            .p_1()
            .rounded(px(8.0))
            .bg(theme.surface_elevated)
            .border_1()
            .border_color(theme.border)
            .shadow_md()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_this, _event, _window, cx| cx.stop_propagation()),
            )
            .on_mouse_down_out(cx.listener({
                let popover_gen = view.popover_gen;
                move |this, _event, window, cx| {
                    this.schedule_popover_dismiss_on_outside_click(popover_gen, false, window, cx);
                }
            }))
            .child(
                div()
                    .id("inspector-group-opt-none")
                    .h(px(26.0))
                    .px_2()
                    .rounded(px(5.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .text_size(theme.font_px(12.0))
                    .text_color(theme.text_secondary)
                    .hover(move |s| s.bg(theme.surface_hover))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _event, _window, cx| {
                            cx.stop_propagation();
                            this.inspector_group_picker_open = false;
                            this.move_task_to_group(task_id, None, cx);
                        }),
                    )
                    .child("无分组")
                    .when(task.group_id.is_none(), |el| {
                        el.child(
                            div()
                                .text_size(theme.font_px(11.0))
                                .text_color(theme.accent_text)
                                .child("✓"),
                        )
                    }),
            );

        for group in groups {
            let gid = group.id;
            let selected = task.group_id == Some(gid);
            let color: Hsla = rgb(group.color_hex).into();
            menu = menu.child(
                div()
                    .id((
                        "inspector-group-opt",
                        u64::try_from(gid.as_i64()).unwrap_or(0),
                    ))
                    .h(px(26.0))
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
                        cx.listener(move |this, _event, _window, cx| {
                            cx.stop_propagation();
                            this.inspector_group_picker_open = false;
                            this.move_task_to_group(task_id, Some(gid), cx);
                        }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(div().size(px(8.0)).rounded_full().bg(color))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(theme.font_px(12.0))
                                    .text_color(theme.text_primary)
                                    .child(if group.name.trim().is_empty() {
                                        "未命名分组".to_string()
                                    } else {
                                        group.name
                                    }),
                            ),
                    )
                    .when(selected, |el| {
                        el.child(
                            div()
                                .text_size(theme.font_px(11.0))
                                .text_color(theme.accent_text)
                                .child("✓"),
                        )
                    }),
            );
        }

        wrapper = wrapper.child(menu);
    }

    wrapper.into_any_element()
}

fn render_date_field_button(
    task_id: TaskId,
    field: DateField,
    value: Option<flux_core::CivilDate>,
    overdue_days: Option<i64>,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> AnyElement {
    let id_tag = match field {
        DateField::StartDate => "inspector-date-start",
        DateField::EndDate => "inspector-date-end",
    };
    let text: SharedString = match value {
        Some(date) => date.format_iso().into(),
        None => "未设置".into(),
    };
    let text_color = if overdue_days.is_some() {
        theme.danger
    } else if value.is_some() {
        theme.text_primary
    } else {
        theme.text_muted
    };

    let group_tag = match field {
        DateField::StartDate => "date-start-group",
        DateField::EndDate => "date-end-group",
    };

    div()
        .id(id_tag)
        .group(group_tag)
        .w_full()
        .h(px(28.0))
        .px_2()
        .rounded(px(6.0))
        .flex()
        .items_center()
        .justify_between()
        .gap_1p5()
        .cursor_pointer()
        .text_size(theme.font_px(12.5))
        .font_features(tabular_nums())
        .text_color(text_color)
        .hover(move |s| s.bg(theme.surface_hover))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                cx.stop_propagation();
                let pos = gpui::point(event.position.x - px(180.0), event.position.y + px(14.0));
                this.open_date_picker(task_id, field, pos, cx);
            }),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .min_w_0()
                .child(div().whitespace_nowrap().child(text))
                .when_some(overdue_days, |el, days| {
                    el.child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_size(theme.font_px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.danger)
                            .child(format!("逾期 {days} 天")),
                    )
                }),
        )
        .child(
            svg()
                .path("settings-calendar.svg")
                .size(px(12.0))
                .flex_shrink_0()
                .text_color(theme.text_muted)
                .opacity(0.0)
                .group_hover(group_tag, |s| s.opacity(0.65)),
        )
        .into_any_element()
}

#[allow(clippy::too_many_lines)]
fn render_task_links(
    view: &WorkspaceView,
    task: &Task,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let links = task.links.clone();
    let corrupted = task.links_raw_corrupted.is_some();
    let adding = view.inspector_adding_link || view.inspector_link_edit_index.is_some();
    let task_space_url = view
        .selected_project()
        .map_or_else(String::new, |p| p.task_space_url.clone());
    let has_valid_space =
        !task_space_url.is_empty() && flux_core::validate_external_url(&task_space_url).is_ok();
    let single_line_mode = has_valid_space
        && !view.inspector_link_custom_mode
        && view.inspector_link_edit_index.is_none();

    let mut section = div()
        .w_full()
        .py(px(14.0))
        .border_t_1()
        .border_color(theme.grid_line)
        .flex()
        .flex_col()
        .gap_1p5()
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .text_size(theme.font_px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text_muted)
                                .child("关联链接"),
                        )
                        .when(!links.is_empty(), |el| {
                            el.child(
                                div()
                                    .text_size(theme.font_px(11.0))
                                    .text_color(theme.text_muted)
                                    .font_features(tabular_nums())
                                    .child(format!("{}", links.len())),
                            )
                        }),
                )
                .when(!corrupted, |el| {
                    el.child(
                        div()
                            .id("inspector-toggle-add-link")
                            .size(px(22.0))
                            .rounded(px(5.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .text_size(theme.font_px(15.0))
                            .text_color(theme.text_muted)
                            .hover(move |s| {
                                s.bg(theme.surface_hover).text_color(theme.text_primary)
                            })
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _event, window, cx| {
                                    cx.stop_propagation();
                                    if this.inspector_adding_link
                                        || this.inspector_link_edit_index.is_some()
                                    {
                                        this.cancel_task_link_edit(cx);
                                    } else {
                                        this.dismiss_inspector_transient_state(cx);
                                        this.inspector_adding_link = true;
                                        this.inspector_link_custom_mode = false;
                                        let handle = this
                                            .inspector_link_title_input
                                            .read(cx)
                                            .focus_handle(cx);
                                        window.focus(&handle, cx);
                                        cx.notify();
                                    }
                                }),
                            )
                            .child("+"),
                    )
                }),
        );

    if corrupted {
        section = section.child(
            div()
                .text_size(theme.font_px(11.5))
                .text_color(theme.warning.text)
                .child("单据数据格式异常，已锁定只读"),
        );
    }

    if links.is_empty() && !adding {
        section = section.child(
            div()
                .py_0p5()
                .text_size(theme.font_px(12.0))
                .text_color(theme.text_muted)
                .child("暂无"),
        );
    } else {
        for (index, link) in links.iter().enumerate() {
            let url = link.url.clone();
            let display_title = link.display_title();
            let link_group: SharedString = format!("link-row-group-{index}").into();
            section = section.child(
                div()
                    .id(("inspector-link-row", index))
                    .group(link_group.clone())
                    .relative()
                    .w_full()
                    .h(px(29.0))
                    .pl_1p5()
                    .pr(px(5.0))
                    .rounded(px(6.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_1p5()
                    .cursor_pointer()
                    .hover(move |s| s.bg(theme.surface_hover))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _event, _window, cx| {
                            cx.stop_propagation();
                            crate::markdown::open_validated_url(this, &url, cx);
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
                                svg()
                                    .path("link.svg")
                                    .size(px(13.0))
                                    .flex_shrink_0()
                                    .text_color(theme.accent_text),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(theme.font_px(12.5))
                                    .text_color(theme.text_primary)
                                    .child(display_title),
                            ),
                    )
                    .child(
                        svg()
                            .path("external-link.svg")
                            .size(px(11.5))
                            .flex_shrink_0()
                            .text_color(theme.text_muted),
                    )
                    .when(!corrupted, |el| {
                        el.child(
                            div()
                                .absolute()
                                .right(px(22.0))
                                .top(px(3.0))
                                .bottom(px(3.0))
                                .px_1()
                                .rounded(px(5.0))
                                .bg(theme.surface_hover)
                                .flex()
                                .items_center()
                                .gap_0p5()
                                .opacity(0.0)
                                .group_hover(link_group, |s| s.opacity(1.0))
                                .child(
                                    div()
                                        .id(("inspector-link-edit", index))
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded(px(4.0))
                                        .cursor_pointer()
                                        .text_size(theme.font_px(11.0))
                                        .text_color(theme.text_secondary)
                                        .hover(move |s| {
                                            s.bg(theme.surface).text_color(theme.text_primary)
                                        })
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _event, window, cx| {
                                                cx.stop_propagation();
                                                this.start_task_link_edit(index, window, cx);
                                            }),
                                        )
                                        .child("编辑"),
                                )
                                .child(
                                    div()
                                        .id(("inspector-link-delete", index))
                                        .size(px(20.0))
                                        .rounded(px(4.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .text_size(theme.font_px(13.0))
                                        .text_color(theme.text_muted)
                                        .hover(move |s| {
                                            s.bg(theme.danger.opacity(0.12))
                                                .text_color(theme.danger)
                                        })
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _event, _window, cx| {
                                                cx.stop_propagation();
                                                this.delete_task_link(index, cx);
                                            }),
                                        )
                                        .child("×"),
                                ),
                        )
                    }),
            );
        }
    }

    if adding && !corrupted {
        let title_focused = view.inspector_link_title_input.read(cx).is_focused_cached();
        let url_focused = view.inspector_link_url_input.read(cx).is_focused_cached();
        let any_focused = title_focused || url_focused;
        let has_err = view.inspector_link_error.is_some();
        let card_border = if has_err {
            theme.danger
        } else if any_focused {
            theme.accent
        } else {
            theme.border
        };

        let mut form = div().w_full().pt_1().flex().flex_col().gap_1p5();
        if single_line_mode {
            let raw_val = view
                .inspector_link_title_input
                .read(cx)
                .value()
                .trim()
                .to_string();
            let preview_url = if raw_val.is_empty() {
                None
            } else if raw_val.to_ascii_lowercase().starts_with("http://")
                || raw_val.to_ascii_lowercase().starts_with("https://")
            {
                Some(raw_val)
            } else {
                Some(compose_task_space_url(&task_space_url, &raw_val))
            };
            let can_submit = preview_url
                .as_deref()
                .is_some_and(|url| flux_core::validate_external_url(url).is_ok());
            form = form.child(
                div()
                    .w_full()
                    .h(px(30.0))
                    .px_2p5()
                    .rounded(px(8.0))
                    .bg(theme.surface)
                    .border_1()
                    .border_color(card_border)
                    .flex()
                    .items_center()
                    .gap_2()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_this, _event, _window, cx| cx.stop_propagation()),
                    )
                    .child(
                        svg()
                            .path("link.svg")
                            .size(px(13.0))
                            .flex_shrink_0()
                            .text_color(if any_focused {
                                theme.accent_text
                            } else {
                                theme.text_muted
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(view.inspector_link_title_input.clone()),
                    )
                    .child(
                        div()
                            .id("inspector-link-quick-submit")
                            .size(px(20.0))
                            .flex_shrink_0()
                            .rounded(px(4.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(theme.font_px(12.0))
                            .text_color(if can_submit {
                                theme.accent_text
                            } else {
                                theme.text_muted.opacity(0.4)
                            })
                            .when(can_submit, |el| {
                                el.cursor_pointer()
                                    .hover(move |s| s.bg(theme.surface_hover))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _event, _window, cx| {
                                            cx.stop_propagation();
                                            this.submit_link_from_inspector(cx);
                                        }),
                                    )
                            })
                            .child("↵"),
                    ),
            );
            if let Some(url) = preview_url {
                form = form.child(
                    div()
                        .w_full()
                        .px_0p5()
                        .truncate()
                        .text_size(theme.font_px(11.0))
                        .text_color(theme.text_muted)
                        .child(format!("↗ {url}")),
                );
            }
            form = form.child(
                div()
                    .w_full()
                    .px_0p5()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .id("inspector-link-custom-toggle")
                            .cursor_pointer()
                            .text_size(theme.font_px(11.0))
                            .text_color(theme.text_muted)
                            .hover(move |s| s.text_color(theme.accent_text))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _event, window, cx| {
                                    cx.stop_propagation();
                                    this.inspector_link_custom_mode = true;
                                    let handle =
                                        this.inspector_link_url_input.read(cx).focus_handle(cx);
                                    window.focus(&handle, cx);
                                    cx.notify();
                                }),
                            )
                            .child("自定义链接"),
                    )
                    .child(
                        div()
                            .id("inspector-link-cancel")
                            .cursor_pointer()
                            .text_size(theme.font_px(11.0))
                            .text_color(theme.text_muted)
                            .hover(move |s| s.text_color(theme.text_primary))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _event, _window, cx| {
                                    cx.stop_propagation();
                                    this.cancel_task_link_edit(cx);
                                }),
                            )
                            .child("取消"),
                    ),
            );
        } else {
            let raw_url = view
                .inspector_link_url_input
                .read(cx)
                .value()
                .trim()
                .to_string();
            let can_submit =
                !raw_url.is_empty() && flux_core::validate_external_url(&raw_url).is_ok();
            // Apple HIG Grouped Inset Card: single rounded container with an inset hairline divider.
            form = form
                .child(
                    div()
                        .w_full()
                        .rounded(px(8.0))
                        .bg(theme.surface)
                        .border_1()
                        .border_color(card_border)
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|_this, _event, _window, cx| cx.stop_propagation()),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(30.0))
                                .px_2p5()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .w(px(30.0))
                                        .flex_shrink_0()
                                        .text_size(theme.font_px(11.5))
                                        .text_color(theme.text_muted)
                                        .child("名称"),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(view.inspector_link_title_input.clone()),
                                ),
                        )
                        .child(div().mx_2p5().h(px(1.0)).bg(theme.grid_line))
                        .child(
                            div()
                                .w_full()
                                .h(px(30.0))
                                .px_2p5()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .w(px(30.0))
                                        .flex_shrink_0()
                                        .text_size(theme.font_px(11.5))
                                        .text_color(theme.text_muted)
                                        .child("链接"),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(view.inspector_link_url_input.clone()),
                                )
                                .child(
                                    div()
                                        .id("inspector-link-save-custom")
                                        .size(px(20.0))
                                        .flex_shrink_0()
                                        .rounded(px(4.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(theme.font_px(12.0))
                                        .text_color(if can_submit {
                                            theme.accent_text
                                        } else {
                                            theme.text_muted.opacity(0.4)
                                        })
                                        .when(can_submit, |el| {
                                            el.cursor_pointer()
                                                .hover(move |s| s.bg(theme.surface_hover))
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|this, _event, _window, cx| {
                                                        cx.stop_propagation();
                                                        this.submit_link_from_inspector(cx);
                                                    }),
                                                )
                                        })
                                        .child("↵"),
                                ),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .px_0p5()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(theme.font_px(11.0))
                                .text_color(theme.text_muted)
                                .child("回车保存 · Esc 取消"),
                        )
                        .child(
                            div()
                                .id("inspector-link-cancel-custom")
                                .cursor_pointer()
                                .text_size(theme.font_px(11.0))
                                .text_color(theme.text_muted)
                                .hover(move |s| s.text_color(theme.text_primary))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _event, _window, cx| {
                                        cx.stop_propagation();
                                        this.cancel_task_link_edit(cx);
                                    }),
                                )
                                .child("取消"),
                        ),
                );
        }
        if let Some(err) = view.inspector_link_error.clone() {
            form = form.child(
                div()
                    .text_size(theme.font_px(11.0))
                    .text_color(theme.danger)
                    .child(err),
            );
        }
        section = section.child(form);
    }

    section
}

#[allow(clippy::too_many_lines)]
fn render_task_stages(
    task: &Task,
    delay_info: Option<&crate::gantt::TaskDelayInfo>,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let task_id = task.id;
    let mut section = div()
        .w_full()
        .pt(px(14.0))
        .border_t_1()
        .border_color(theme.grid_line)
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .pb_0p5()
                .text_size(theme.font_px(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_muted)
                .child("交付进度"),
        );

    for stage in &task.stages {
        let stage_id = stage.id;
        let raw_id = u64::try_from(stage_id.as_i64()).unwrap_or(0);
        let state = stage.state();
        let is_ready_to_ship =
            stage.stage_key == flux_core::StageKey::Release && state == StageState::Waiting;
        let dot_color = match state {
            StageState::Done => theme.success,
            StageState::InProgress => theme.stage_pair(stage.stage_key).text,
            StageState::Blocked => theme.danger,
            StageState::Waiting if is_ready_to_ship => theme.success,
            StageState::Waiting => theme.warning.fill,
            StageState::Skipped | StageState::NotStarted => theme.border,
        };
        let summary: SharedString = match (state, stage.started_date(), stage.completed_date()) {
            (StageState::Skipped, _, _) => "已跳过".into(),
            (StageState::Blocked, _, _) => "阻塞中".into(),
            (_, Some(s), Some(e)) => format!("{} → {}", s.format_short(), e.format_short()).into(),
            (_, Some(s), None) => format!("{} 起", s.format_short()).into(),
            (StageState::Waiting, _, _) if is_ready_to_ship => "待上线".into(),
            (StageState::Waiting, _, _) => "等待中".into(),
            _ => "未开始".into(),
        };
        let summary_color = match state {
            StageState::Done | StageState::InProgress => theme.text_secondary,
            StageState::Blocked => theme.danger,
            StageState::Waiting if is_ready_to_ship => theme.success_text,
            StageState::Waiting => theme.warning.text,
            StageState::Skipped | StageState::NotStarted => theme.text_muted,
        };

        let skipped = state == StageState::Skipped;
        let stage_overdue_days = delay_info.and_then(|info| {
            info.overdue_stages
                .iter()
                .find(|&&(sid, _, _)| sid == stage_id)
                .map(|&(_, _, days)| days)
        });
        section = section.child(
            div()
                .id(("inspector-stage-row", raw_id))
                .w_full()
                .h(px(28.0))
                .px_1p5()
                .rounded(px(6.0))
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .cursor_pointer()
                .when(skipped, |el| el.opacity(0.45))
                .hover(move |s| s.bg(theme.surface_hover))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _event, window, cx| {
                        cx.stop_propagation();
                        this.open_stage_editor(task_id, stage_id, window, cx);
                    }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .size(px(7.0))
                                .flex_shrink_0()
                                .rounded_full()
                                .bg(dot_color),
                        )
                        .child(
                            div()
                                .w(px(56.0))
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .text_size(theme.font_px(12.5))
                                .text_color(if skipped {
                                    theme.text_muted
                                } else {
                                    theme.text_primary
                                })
                                .when(skipped, gpui::Styled::line_through)
                                .child(stage.stage_key.label()),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap_1p5()
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(theme.font_px(11.5))
                                .font_features(tabular_nums())
                                .text_color(summary_color)
                                .child(summary),
                        )
                        .when_some(stage_overdue_days, |el, late| {
                            el.child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .text_size(theme.font_px(11.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .font_features(tabular_nums())
                                    .text_color(theme.danger)
                                    .child(format!("逾期 {late}d")),
                            )
                        }),
                ),
        );
    }

    section
}

fn render_task_footer(
    view: &WorkspaceView,
    task_id: TaskId,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .id("inspector-delete-task")
                .px_2()
                .py_1()
                .rounded(px(5.0))
                .cursor_pointer()
                .text_size(theme.font_px(12.0))
                .text_color(theme.text_muted)
                .hover(move |s| s.bg(theme.danger.opacity(0.10)).text_color(theme.danger))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _event, window, cx| {
                        cx.stop_propagation();
                        this.request_delete_task(task_id, window, cx);
                    }),
                )
                .child("删除任务"),
        )
        .child(super::render_save_feedback(view, theme))
}

// ── State C: Single Group ─────────────────────────────────────────────────────

#[allow(clippy::too_many_lines)]
fn render_group_state(
    view: &WorkspaceView,
    group: &TaskGroup,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> (Div, Option<Div>) {
    let group_id = group.id;
    let group_color: Hsla = rgb(group.color_hex).into();
    let group_tasks: Vec<Task> = view
        .tasks
        .iter()
        .filter(|task| task.group_id == Some(group_id))
        .cloned()
        .collect();
    let earliest = group_tasks.iter().filter_map(Task::start_date).min();
    let latest = group_tasks.iter().filter_map(Task::end_date).max();

    let mut panel = div().flex().flex_col().w_full();

    // Header
    panel = panel.child(
        div()
            .w_full()
            .pb(px(12.0))
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .size(px(10.0))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(group_color),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(view.inspector_group_name_input.clone()),
                    )
                    .child(render_inspector_close_button(theme, cx)),
            )
            .child(div().flex().items_center().gap_1p5().children(
                GROUP_COLORS.iter().copied().map(|hex| {
                    let active = hex == group.color_hex;
                    let swatch: Hsla = rgb(hex).into();
                    div()
                        .id(("inspector-group-color", u64::from(hex)))
                        .size(px(16.0))
                        .rounded_full()
                        .bg(swatch)
                        .cursor_pointer()
                        .when(active, |el| el.border_2().border_color(theme.text_primary))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _event, _window, cx| {
                                cx.stop_propagation();
                                this.set_group_color(group_id, hex, cx);
                            }),
                        )
                }),
            )),
    );

    // 3-column compact stats
    panel = panel.child(
        div()
            .w_full()
            .py(px(12.0))
            .border_t_1()
            .border_color(theme.grid_line)
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(render_stat_cell(
                "任务数",
                format!("{}", group_tasks.len()),
                theme,
            ))
            .child(render_stat_cell(
                "最早开始",
                earliest.map_or_else(|| "—".into(), flux_core::CivilDate::format_short),
                theme,
            ))
            .child(render_stat_cell(
                "最晚结束",
                latest.map_or_else(|| "—".into(), flux_core::CivilDate::format_short),
                theme,
            )),
    );

    // Schedule shift
    panel = panel.child(render_schedule_shift_section(
        view,
        move |this, delta, workdays, cx| this.shift_group_schedule(group_id, delta, workdays, cx),
        theme,
        cx,
    ));
    if let Some(err) = &view.inspector_error {
        panel = panel.child(
            div()
                .pb_2()
                .text_size(theme.font_px(11.5))
                .text_color(theme.danger)
                .child(err.clone()),
        );
    }

    let visible_group_count = view
        .visible_tasks()
        .iter()
        .filter(|task| task.group_id == Some(group_id))
        .count();
    let group_list_label = if view.filters_active() && visible_group_count != group_tasks.len() {
        format!(
            "组内任务（可见 {visible_group_count} / 共 {} 项）",
            group_tasks.len()
        )
    } else {
        "组内任务".to_string()
    };

    // Group task list
    let mut list = div()
        .w_full()
        .py(px(14.0))
        .border_t_1()
        .border_color(theme.grid_line)
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(theme.font_px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_muted)
                        .child(group_list_label),
                )
                .child(
                    div()
                        .id("inspector-group-select-all")
                        .px_1p5()
                        .py_0p5()
                        .rounded(px(4.0))
                        .cursor_pointer()
                        .text_size(theme.font_px(11.5))
                        .text_color(theme.accent_text)
                        .hover(move |s| s.bg(theme.surface_hover))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _event, _window, cx| {
                                cx.stop_propagation();
                                this.select_group_tasks(group_id, cx);
                            }),
                        )
                        .child("全选"),
                ),
        );
    for task in &group_tasks {
        let tid = task.id;
        list = list.child(
            div()
                .id((
                    "inspector-group-task",
                    u64::try_from(tid.as_i64()).unwrap_or(0),
                ))
                .w_full()
                .h(px(28.0))
                .px_1p5()
                .rounded(px(6.0))
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .cursor_pointer()
                .hover(move |s| s.bg(theme.surface_hover))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _event, _window, cx| {
                        cx.stop_propagation();
                        this.select_task(tid, cx);
                    }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(theme.font_px(12.5))
                        .text_color(theme.text_primary)
                        .child(task.title.clone()),
                )
                .child(
                    div()
                        .text_size(theme.font_px(11.0))
                        .font_features(tabular_nums())
                        .text_color(theme.text_muted)
                        .child(task.end_date().map_or_else(
                            || "规划事项".to_string(),
                            flux_core::CivilDate::format_short,
                        )),
                ),
        );
    }
    panel = panel.child(list);

    // Footer
    let footer = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .id("inspector-dissolve-group")
                .px_2()
                .py_1()
                .rounded(px(5.0))
                .cursor_pointer()
                .text_size(theme.font_px(12.0))
                .text_color(theme.text_muted)
                .hover(move |s| s.bg(theme.danger.opacity(0.10)).text_color(theme.danger))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _event, _window, cx| {
                        cx.stop_propagation();
                        this.dissolve_group(group_id, cx);
                    }),
                )
                .child("解散分组"),
        )
        .child(super::render_save_feedback(view, theme));
    (panel, Some(footer))
}

fn render_stat_cell(label: &'static str, value: String, theme: Theme) -> Div {
    div()
        .flex_1()
        .flex()
        .flex_col()
        .gap_0p5()
        .child(
            div()
                .text_size(theme.font_px(11.0))
                .text_color(theme.text_muted)
                .child(label),
        )
        .child(
            div()
                .text_size(theme.font_px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .font_features(tabular_nums())
                .text_color(theme.text_primary)
                .child(value),
        )
}

// ── State D: Multi-selection Batch ────────────────────────────────────────────

#[allow(clippy::too_many_lines)]
fn render_multi_state(
    view: &WorkspaceView,
    tasks: &[Task],
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> (Div, Option<Div>) {
    let count = tasks.len();
    let task_ids: Vec<TaskId> = tasks.iter().map(|t| t.id).collect();
    let common_priority = tasks
        .first()
        .map(|t| t.priority)
        .filter(|&p| tasks.iter().all(|t| t.priority == p));

    let common_assignees: Vec<String> = tasks.first().map_or_else(Vec::new, |first| {
        first
            .assignees
            .iter()
            .filter(|name| {
                tasks.iter().all(|t| {
                    t.assignees
                        .iter()
                        .any(|a| flux_core::member_name_eq(a, name))
                })
            })
            .cloned()
            .collect()
    });

    let mut panel = div().flex().flex_col().w_full();

    // Header
    panel = panel.child(
        div()
            .w_full()
            .pb(px(12.0))
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(theme.font_px(15.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text_primary)
                    .child(format!("已选 {count} 项任务")),
            )
            .child(render_inspector_close_button(theme, cx)),
    );

    // Batch priority
    panel = panel.child(
        div()
            .w_full()
            .py(px(12.0))
            .border_t_1()
            .border_color(theme.grid_line)
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(theme.font_px(12.0))
                    .text_color(theme.text_muted)
                    .child("优先级"),
            )
            .child(render_segmented_priority(
                common_priority,
                "inspector-batch-priority",
                WorkspaceView::batch_set_priority,
                theme,
                cx,
            )),
    );

    // Batch assignees
    let mut assignees_section = div()
        .w_full()
        .py(px(12.0))
        .border_t_1()
        .border_color(theme.grid_line)
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .text_size(theme.font_px(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_muted)
                .child("负责人"),
        );
    if !common_assignees.is_empty() {
        assignees_section = assignees_section.child(div().flex().flex_wrap().gap_1().children(
            common_assignees.into_iter().enumerate().map(|(i, name)| {
                let remove_name = name.clone();
                div()
                    .id(("batch-assignee-chip", i))
                    .h(px(22.0))
                    .px_2()
                    .rounded(px(5.0))
                    .bg(theme.surface)
                    .border_1()
                    .border_color(theme.grid_line)
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_size(theme.font_px(11.5))
                    .text_color(theme.text_primary)
                    .child(name)
                    .child(
                        div()
                            .id(("batch-assignee-remove", i))
                            .cursor_pointer()
                            .text_color(theme.text_muted)
                            .hover(move |s| s.text_color(theme.danger))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _event, _window, cx| {
                                    cx.stop_propagation();
                                    this.batch_remove_common_assignee(&remove_name, cx);
                                }),
                            )
                            .child("×"),
                    )
            }),
        ));
    }
    assignees_section = assignees_section.child(
        div()
            .w_full()
            .flex()
            .items_center()
            .gap_1p5()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(view.inspector_batch_assignee_input.clone()),
            )
            .child(
                div()
                    .id("inspector-batch-assignee-add")
                    .h(px(28.0))
                    .px_2p5()
                    .rounded(px(6.0))
                    .bg(theme.surface)
                    .border_1()
                    .border_color(theme.border)
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(theme.font_px(12.0))
                    .text_color(theme.text_primary)
                    .hover(move |s| s.bg(theme.surface_hover))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _event, _window, cx| {
                            cx.stop_propagation();
                            this.submit_batch_assignee_add(cx);
                        }),
                    )
                    .child("追加"),
            ),
    );
    panel = panel.child(assignees_section);

    // Batch group dropdown
    panel = panel.child(render_batch_group_section(view, theme, cx));

    // Batch schedule shift
    panel = panel.child(render_schedule_shift_section(
        view,
        move |this, delta, workdays, cx| {
            this.shift_tasks_schedule(&task_ids, delta, workdays, cx);
        },
        theme,
        cx,
    ));

    // Selected task compact list
    let mut selected_list = div()
        .w_full()
        .py(px(12.0))
        .border_t_1()
        .border_color(theme.grid_line)
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_size(theme.font_px(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_muted)
                .child("已选清单"),
        );
    for task in tasks {
        selected_list = selected_list.child(
            div()
                .h(px(24.0))
                .px_1p5()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(theme.font_px(12.0))
                        .text_color(theme.text_secondary)
                        .child(task.title.clone()),
                )
                .child(
                    div()
                        .text_size(theme.font_px(11.0))
                        .font_features(tabular_nums())
                        .text_color(theme.text_muted)
                        .child(task.end_date().map_or_else(
                            || "规划事项".to_string(),
                            flux_core::CivilDate::format_short,
                        )),
                ),
        );
    }
    panel = panel.child(selected_list);

    // Footer
    if let Some(err) = &view.inspector_error {
        panel = panel.child(
            div()
                .pb_2()
                .text_size(theme.font_px(11.5))
                .text_color(theme.danger)
                .child(err.clone()),
        );
    }
    let footer = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .id("inspector-batch-delete")
                .px_2()
                .py_1()
                .rounded(px(5.0))
                .cursor_pointer()
                .text_size(theme.font_px(12.0))
                .text_color(theme.text_muted)
                .hover(move |s| s.bg(theme.danger.opacity(0.10)).text_color(theme.danger))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _event, window, cx| {
                        cx.stop_propagation();
                        this.request_delete_selected_tasks(window, cx);
                    }),
                )
                .child(format!("删除 {count} 项任务")),
        )
        .child(
            div()
                .id("inspector-batch-group-create")
                .px_2()
                .py_1()
                .rounded(px(5.0))
                .cursor_pointer()
                .text_size(theme.font_px(12.0))
                .text_color(theme.accent_text)
                .hover(move |s| s.bg(theme.surface_hover))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _event, window, cx| {
                        cx.stop_propagation();
                        this.group_selected_tasks(window, cx);
                    }),
                )
                .child("新建分组"),
        );
    (panel, Some(footer))
}

fn render_batch_group_section(
    view: &WorkspaceView,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let groups = view.task_groups.clone();
    let mut row = div()
        .w_full()
        .py(px(12.0))
        .border_t_1()
        .border_color(theme.grid_line)
        .flex()
        .flex_col()
        .gap_1p5()
        .child(
            div()
                .text_size(theme.font_px(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_muted)
                .child("移动到分组"),
        );

    let mut chips = div().flex().flex_wrap().gap_1().child(
        div()
            .id("batch-group-none")
            .h(px(24.0))
            .px_2()
            .rounded(px(5.0))
            .bg(theme.surface)
            .border_1()
            .border_color(theme.grid_line)
            .flex()
            .items_center()
            .cursor_pointer()
            .text_size(theme.font_px(11.5))
            .text_color(theme.text_secondary)
            .hover(move |s| s.bg(theme.surface_hover))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _event, _window, cx| {
                    cx.stop_propagation();
                    this.move_selected_tasks_to_group(None, cx);
                }),
            )
            .child("移出分组"),
    );

    for group in groups {
        let gid = group.id;
        let color: Hsla = rgb(group.color_hex).into();
        chips = chips.child(
            div()
                .id(("batch-group-opt", u64::try_from(gid.as_i64()).unwrap_or(0)))
                .h(px(24.0))
                .px_2()
                .rounded(px(5.0))
                .bg(theme.surface)
                .border_1()
                .border_color(theme.grid_line)
                .flex()
                .items_center()
                .gap_1p5()
                .cursor_pointer()
                .hover(move |s| s.bg(theme.surface_hover))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _event, _window, cx| {
                        cx.stop_propagation();
                        this.move_selected_tasks_to_group(Some(gid), cx);
                    }),
                )
                .child(div().size(px(7.0)).rounded_full().bg(color))
                .child(
                    div()
                        .text_size(theme.font_px(11.5))
                        .text_color(theme.text_primary)
                        .child(group.name),
                ),
        );
    }

    row = row.child(chips);
    row
}

#[allow(clippy::too_many_lines)]
fn render_schedule_shift_section(
    view: &WorkspaceView,
    on_shift: impl Fn(&mut WorkspaceView, i64, bool, &mut Context<'_, WorkspaceView>) + Clone + 'static,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let workdays = view.inspector_shift_workdays;
    let mode_toggle = div()
        .h(px(22.0))
        .p(px(2.0))
        .rounded(px(5.0))
        .bg(theme.surface)
        .border_1()
        .border_color(theme.grid_line)
        .flex()
        .items_center()
        .gap(px(2.0))
        .child(
            div()
                .id("shift-mode-workdays")
                .h(px(16.0))
                .px_1p5()
                .rounded(px(3.5))
                .flex()
                .items_center()
                .cursor_pointer()
                .text_size(theme.font_px(10.5))
                .text_color(if workdays {
                    theme.text_primary
                } else {
                    theme.text_muted
                })
                .when(workdays, |el| el.bg(theme.surface_elevated))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _event, _window, cx| {
                        cx.stop_propagation();
                        this.inspector_shift_workdays = true;
                        cx.notify();
                    }),
                )
                .child("工作日"),
        )
        .child(
            div()
                .id("shift-mode-calendar")
                .h(px(16.0))
                .px_1p5()
                .rounded(px(3.5))
                .flex()
                .items_center()
                .cursor_pointer()
                .text_size(theme.font_px(10.5))
                .text_color(if workdays {
                    theme.text_muted
                } else {
                    theme.text_primary
                })
                .when(!workdays, |el| el.bg(theme.surface_elevated))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _event, _window, cx| {
                        cx.stop_propagation();
                        this.inspector_shift_workdays = false;
                        cx.notify();
                    }),
                )
                .child("自然日"),
        );

    let quick_deltas: [(i64, &'static str); 4] = [(-5, "-5"), (-1, "-1"), (1, "+1"), (5, "+5")];
    let quick_row = div().w_full().flex().items_center().gap_1().children(
        quick_deltas
            .into_iter()
            .enumerate()
            .map(|(idx, (delta, label))| {
                let cb = on_shift.clone();
                div()
                    .id(("shift-delta-btn", idx))
                    .flex_1()
                    .h(px(26.0))
                    .rounded(px(5.0))
                    .bg(theme.surface)
                    .border_1()
                    .border_color(theme.grid_line)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_size(theme.font_px(11.5))
                    .font_features(tabular_nums())
                    .text_color(theme.text_primary)
                    .hover(move |s| s.bg(theme.surface_hover))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _event, _window, cx| {
                            cx.stop_propagation();
                            cb(this, delta, workdays, cx);
                        }),
                    )
                    .child(label)
            }),
    );

    div()
        .w_full()
        .py(px(14.0))
        .border_t_1()
        .border_color(theme.grid_line)
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(theme.font_px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_muted)
                        .child("排期平移"),
                )
                .child(mode_toggle),
        )
        .child(quick_row)
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap_1p5()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(view.inspector_batch_shift_input.clone()),
                )
                .child(
                    div()
                        .id("inspector-shift-apply")
                        .h(px(28.0))
                        .px_2p5()
                        .rounded(px(6.0))
                        .bg(theme.surface)
                        .border_1()
                        .border_color(theme.border)
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .text_size(theme.font_px(12.0))
                        .text_color(theme.text_primary)
                        .hover(move |s| s.bg(theme.surface_hover))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _event, _window, cx| {
                                cx.stop_propagation();
                                this.submit_batch_shift(cx);
                            }),
                        )
                        .child("应用"),
                ),
        )
}
