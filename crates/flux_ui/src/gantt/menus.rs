use super::layout::COLUMN_HEADERS;
use crate::Theme;
use crate::workspace::{
    ColumnHeaderContextMenu, DateCellMenu, GroupContextMenu, TaskContextMenu, WorkspaceView,
};
use flux_core::{
    CalendarSpanKind, CivilDate, DayKind, GROUP_COLORS, OverrideEffect, ProjectId, StageKey, Task,
    TaskId, TaskPriority, WorkScope,
};
use gpui::{
    Context, Div, FontWeight, Hsla, IntoElement, MouseButton, SharedString, Stateful, Window,
    anchored, deferred, div, prelude::*, px, rgb,
};

pub(super) fn render_header_context_menu(
    menu: ColumnHeaderContextMenu,
    popover_gen: u64,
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
        .on_mouse_down_out(cx.listener(move |this, _event, window, cx| {
            this.schedule_popover_dismiss_on_outside_click(popover_gen, false, window, cx);
        }))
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
            move |this, window, cx| {
                this.auto_fit_single_column(col_idx, window, cx);
            },
        ))
        .child(context_menu_action(
            "hdr-ctx-auto-fit-all",
            "自动适应所有列宽".into(),
            theme.text_primary,
            theme,
            cx,
            |this, window, cx| {
                this.auto_fit_column_widths(window, cx);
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
                        this.set_header_context_menu(None);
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
pub(super) enum OverrideAction {
    Add {
        effect: OverrideEffect,
        start: CivilDate,
        end: CivilDate,
        note: String,
    },
    Delete(i64),
}

pub(super) struct OverrideMenuItem {
    pub(super) id: u64,
    pub(super) text: String,
    pub(super) dot: Hsla,
    pub(super) color: Hsla,
    pub(super) action: OverrideAction,
}

#[allow(clippy::too_many_lines)]
pub(super) fn build_override_menu_items(
    view: &WorkspaceView,
    project_id: ProjectId,
    task_id: TaskId,
    date: CivilDate,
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

pub(super) fn render_override_menu_rows(
    view: &WorkspaceView,
    project_id: ProjectId,
    task_id: TaskId,
    date: CivilDate,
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
                        this.set_context_menu(None);
                        this.set_date_cell_menu(None);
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

#[allow(clippy::too_many_lines)]
pub(super) fn render_date_cell_menu(
    view: &WorkspaceView,
    menu: DateCellMenu,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> gpui::AnyElement {
    let Some(task) = view.tasks.iter().find(|task| task.id == menu.task_id) else {
        return div().into_any_element();
    };
    let stages = task.stages.clone();
    let project_id = task.project_id;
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
    .into_any_element()
}

pub(super) fn context_menu_action(
    id: impl Into<gpui::ElementId>,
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
                this.set_context_menu(None);
                action(this, window, cx);
                cx.notify();
            }),
        )
        .child(label)
}

#[allow(clippy::too_many_lines)]
pub(super) fn render_task_context_menu(
    view: &WorkspaceView,
    menu: TaskContextMenu,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> gpui::AnyElement {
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

    // Multi-selection context menu in the data table:
    // - All selected tasks are the entire membership of one group -> dissolve only.
    // - All selected tasks belong to one group with other members remaining -> leave group only.
    // - Otherwise -> combine into a new group.
    if multi_count >= 2 {
        let selected_tasks: Vec<&Task> = view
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
            .on_mouse_down_out(cx.listener({
                let popover_gen = view.popover_gen;
                move |this, _event, window, cx| {
                    this.schedule_popover_dismiss_on_outside_click(popover_gen, false, window, cx);
                }
            }))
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
        } else if view
            .selected_task_ids
            .iter()
            .filter(|id| {
                view.tasks
                    .iter()
                    .find(|t| t.id == **id)
                    .is_some_and(flux_core::Task::is_scheduled)
            })
            .count()
            >= 2
        {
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
                    .child(format!("组合为分组 ({multi_count})")),
            );
        }

        panel = panel
            .child(div().h(px(1.0)).mx_1().my_0p5().bg(theme.grid_line))
            .child(context_menu_action(
                "ctx-multi-delete-tasks",
                format!("删除选中的任务 ({multi_count})").into(),
                theme.danger,
                theme,
                cx,
                move |this, window, cx| {
                    this.request_delete_selected_tasks(window, cx);
                },
            ));

        return deferred(
            anchored()
                .position(position)
                .snap_to_window_with_margin(px(8.0))
                .child(panel),
        )
        .with_priority(2)
        .into_any_element();
    }

    let Some(task_ref) = task else {
        return div().into_any_element();
    };
    let task = Some(task_ref);

    let task_group_id = task.and_then(|t| t.group_id);
    let task_links: Vec<flux_core::TaskLink> = task.map_or_default(|t| t.links.clone());
    let title: SharedString = task.map_or_default(|task| task.title.clone()).into();
    let clicked_stage = menu.clicked_stage_id.and_then(|sid| {
        task.and_then(|t| t.stages.iter().find(|s| s.id == sid))
            .map(|s| (s.id, s.stage_key.label()))
    });
    let today = CivilDate::today();
    let wait_targets: Vec<(flux_core::StageId, &'static str)> = if !menu.from_timeline {
        Vec::new()
    } else if let Some(wait_sid) = menu.clicked_wait_stage_id {
        task.and_then(|t| t.stages.iter().find(|s| s.id == wait_sid))
            .map_or_default(|s| vec![(s.id, s.stage_key.label())])
    } else if let Some(stage_sid) = menu.clicked_stage_id {
        task.and_then(|t| t.stages.iter().find(|s| s.id == stage_sid))
            .filter(|s| has_real_wait(s, today))
            .map_or_default(|s| vec![(s.id, s.stage_key.label())])
    } else {
        task.filter(|t| t.status != flux_core::TaskStatus::Done)
            .map_or_default(|t| {
                t.stages
                    .iter()
                    .rev()
                    .filter(|s| has_real_wait(s, today))
                    .map(|s| (s.id, s.stage_key.label()))
                    .collect()
            })
    };
    let planned_on_date: Vec<(flux_core::StageId, &'static str)> = if menu.from_timeline {
        task.map_or_default(|t| {
            t.stages
                .iter()
                .filter(|s| !s.skipped && s.planned_end == Some(date))
                .map(|s| (s.id, s.stage_key.label()))
                .collect()
        })
    } else {
        Vec::new()
    };

    let override_section = menu.from_timeline.then(|| {
        let project_id = task.map_or_else(
            || view.selected_project_id.unwrap_or(ProjectId(0)),
            |task| task.project_id,
        );
        render_override_menu_rows(view, project_id, task_id, date, theme, cx)
    });
    let mut panel = div()
        .id("task-context-menu-panel")
        .w(px(if menu.from_timeline { 268.0 } else { 204.0 }))
        .max_h(px(480.0))
        .overflow_y_scroll()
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
                this.schedule_popover_dismiss_on_outside_click(popover_gen, false, window, cx);
            }
        }))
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
        let label: SharedString = format!("编辑「{wait_stage_label}」等待信息…").into();
        let item_id = ("ctx-edit-wait", idx);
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

    if menu.from_timeline {
        for (idx, (stage_id, stage_label)) in planned_on_date.iter().copied().enumerate() {
            panel = panel.child(context_menu_action(
                ("ctx-clear-delivery", idx),
                format!("删除「{stage_label}」本日期望交付").into(),
                theme.danger,
                theme,
                cx,
                move |this, _window, cx| {
                    this.set_stage_planned_end(task_id, stage_id, None, cx);
                    this.clear_all_popovers();
                    cx.notify();
                },
            ));
        }
        let delivery_label: SharedString = if planned_on_date.is_empty() {
            "设置本日期望交付…".into()
        } else {
            "调整本日期望交付…".into()
        };
        panel = panel.child(context_menu_action(
            "ctx-set-delivery",
            delivery_label,
            theme.text_primary,
            theme,
            cx,
            move |this, _window, cx| {
                this.open_date_cell_menu(task_id, date, position, cx);
            },
        ));
    }

    panel = panel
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
        .when(!task_links.is_empty(), |el| {
            let total = task_links.len();
            let mut el = el.child(div().h(px(1.0)).mx_1().my_0p5().bg(theme.grid_line));
            if total == 1 {
                let link = &task_links[0];
                let url = link.url.clone();
                let label = format!("打开链接 · {}", link.display_title());
                el = el.child(render_context_link_row(
                    ("ctx-open-link", 0_usize),
                    label,
                    url,
                    theme,
                    cx,
                ));
            } else {
                el = el.child(
                    div()
                        .px_2()
                        .py_1()
                        .text_size(theme.font_px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_muted)
                        .child("关联链接"),
                );
                let visible_count = if total > 5 { 4 } else { total };
                for (idx, link) in task_links.iter().take(visible_count).enumerate() {
                    el = el.child(render_context_link_row(
                        ("ctx-open-link", idx),
                        link.display_title(),
                        link.url.clone(),
                        theme,
                        cx,
                    ));
                }
                if total > 5 {
                    el = el.child(context_menu_action(
                        "ctx-open-all-links",
                        format!("在详情抽屉查看全部 ({total})…").into(),
                        theme.text_secondary,
                        theme,
                        cx,
                        move |this, window, cx| {
                            this.open_task_links_in_inspector(task_id, false, window, cx);
                        },
                    ));
                }
            }
            el
        })
        .when(!menu.from_timeline, |el| {
            let is_backlog = task.is_some_and(flux_core::Task::is_in_backlog);
            let can_return_backlog =
                task.is_some_and(|t| !t.is_in_backlog() && t.status != flux_core::TaskStatus::Done);
            el.when(is_backlog, |el| {
                el.child(context_menu_action(
                    "ctx-schedule-backlog-task",
                    "关联里程碑…".into(),
                    theme.accent_text,
                    theme,
                    cx,
                    move |this, window, cx| {
                        this.open_release_picker(task_id, position, window, cx);
                    },
                ))
            })
            .when(can_return_backlog, |el| {
                el.child(context_menu_action(
                    "ctx-return-to-backlog",
                    "移入规划事项".into(),
                    theme.text_primary,
                    theme,
                    cx,
                    move |this, _window, cx| {
                        this.move_task_to_backlog(task_id, cx);
                    },
                ))
            })
            .child(context_menu_action(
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
    .into_any_element()
}

fn has_real_wait(stage: &flux_core::TaskStage, today: CivilDate) -> bool {
    if stage.skipped || stage.stage_key == flux_core::StageKey::Release {
        return false;
    }
    stage.state() == flux_core::StageState::Waiting
        || stage.wait_calendar_days(today) > 0
        || stage
            .wait_reason
            .as_deref()
            .is_some_and(|r| !r.trim().is_empty())
}

fn render_context_link_row(
    id: (&'static str, usize),
    label: String,
    url: String,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> gpui::Stateful<Div> {
    div()
        .id(id)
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
                .truncate()
                .text_size(theme.font_px(12.5))
                .text_color(theme.text_primary)
                .child(label),
        )
        .child(
            gpui::svg()
                .path("external-link.svg")
                .size(px(11.0))
                .flex_shrink_0()
                .text_color(theme.text_muted),
        )
}

#[allow(clippy::too_many_lines)]
pub(super) fn render_group_context_menu(
    view: &WorkspaceView,
    menu: GroupContextMenu,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> gpui::AnyElement {
    let group_id = menu.group_id;
    let position = menu.position;
    let Some(group) = view.task_groups.iter().find(|g| g.id == group_id) else {
        return div().into_any_element();
    };
    let title: SharedString = {
        let name = group.name.trim();
        if name.is_empty() {
            "未命名分组".into()
        } else {
            name.to_string().into()
        }
    };
    let current_color = group.color_hex;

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
        .on_mouse_down_out(cx.listener({
            let popover_gen = view.popover_gen;
            move |this, _event, window, cx| {
                this.schedule_popover_dismiss_on_outside_click(popover_gen, false, window, cx);
            }
        }))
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
            "重命名分组…".into(),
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
                                .size(px(20.0))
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
    .into_any_element()
}

pub(super) fn filter_chip(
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
                this.bump_filter_version();
                action(this, cx);
                cx.notify();
            }),
        )
        .child(label)
}

#[allow(clippy::too_many_lines)]
pub(super) fn render_filter_popover(
    view: &WorkspaceView,
    position: gpui::Point<gpui::Pixels>,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> impl IntoElement {
    let assignees = view.all_assignees();
    let priority = view.filter_priority;
    let stage = view.filter_stage;
    let assignee = view.filter_assignee.clone();
    let release_filter = view.filter_release;
    let risky_only = view.filter_risky_only;

    let mut release_chips: Vec<Stateful<Div>> = Vec::new();
    release_chips.push(filter_chip(
        ("filter-release", 0),
        "全部".into(),
        release_filter.is_none(),
        theme,
        cx,
        |this, _cx| this.filter_release = None,
    ));
    release_chips.push(filter_chip(
        ("filter-release", 1),
        "未分配".into(),
        release_filter == Some(crate::workspace::ReleaseFilter::Unassigned),
        theme,
        cx,
        |this, _cx| this.filter_release = Some(crate::workspace::ReleaseFilter::Unassigned),
    ));
    let mut sorted_releases: Vec<&flux_core::ProjectRelease> =
        view.project_releases.iter().collect();
    sorted_releases.sort_by(|a, b| {
        a.released
            .cmp(&b.released)
            .then_with(|| a.release_date.is_none().cmp(&b.release_date.is_none()))
            .then_with(|| {
                if a.released {
                    b.release_date.cmp(&a.release_date)
                } else {
                    a.release_date.cmp(&b.release_date)
                }
            })
            .then_with(|| a.id.cmp(&b.id))
    });
    for (idx, rel) in sorted_releases.into_iter().enumerate() {
        let rid = rel.id;
        let label = if rel.released {
            format!("{} ✓", rel.version)
        } else {
            rel.version.clone()
        };
        release_chips.push(filter_chip(
            ("filter-release", idx + 2),
            label,
            release_filter == Some(crate::workspace::ReleaseFilter::Release(rid)),
            theme,
            cx,
            move |this, _cx| {
                this.filter_release = Some(crate::workspace::ReleaseFilter::Release(rid));
            },
        ));
    }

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
            .is_some_and(|current| flux_core::member_name_eq(current, name));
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
                    .when(view.filter_progress.is_some(), |el| {
                        el.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_size(theme.font_px(11.0))
                                        .text_color(theme.text_muted)
                                        .child("快捷筛选"),
                                )
                                .child(div().flex().flex_wrap().gap_1().when_some(
                                    view.filter_progress,
                                    |el, bucket| {
                                        el.child(filter_chip(
                                            ("filter-quick-progress", bucket.index()),
                                            format!("{} ×", bucket.label()),
                                            true,
                                            theme,
                                            cx,
                                            |this, _cx| this.filter_progress = None,
                                        ))
                                    },
                                )),
                        )
                    })
                    .when(!view.project_releases.is_empty(), |el| {
                        el.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_size(theme.font_px(11.0))
                                        .text_color(theme.text_muted)
                                        .child("所属里程碑"),
                                )
                                .child(div().flex().flex_wrap().gap_1().children(release_chips)),
                        )
                    })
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
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(theme.font_px(11.0))
                                    .text_color(theme.text_muted)
                                    .child("状态"),
                            )
                            .child(div().flex().flex_wrap().gap_1().child(filter_chip(
                                ("filter-risky", 0),
                                "仅延期".into(),
                                risky_only,
                                theme,
                                cx,
                                WorkspaceView::toggle_delayed_filter,
                            ))),
                    ),
            ),
    )
    .with_priority(4)
}
