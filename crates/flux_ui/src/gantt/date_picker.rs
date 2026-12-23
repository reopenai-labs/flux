use super::layout::WEEKDAY_LABELS;
use crate::Theme;
use crate::workspace::{
    ActiveDatePicker, DateField, DatePickerTarget, StageEditState, StageEditorDateField,
    WorkspaceView,
};
use flux_core::{CivilDate, TaskId};
use gpui::{
    Context, Div, FontWeight, IntoElement, MouseButton, SharedString, Stateful, anchored, deferred,
    div, point, prelude::*, px,
};

#[derive(Clone, Copy)]
pub(super) struct DatePickerCellProps {
    pub(super) task_id: TaskId,
    pub(super) field: DateField,
    pub(super) selected_date: Option<CivilDate>,
    pub(super) is_danger: bool,
    pub(super) width: f32,
    pub(super) theme: Theme,
}

pub(super) fn render_date_picker_cell(
    _view: &WorkspaceView,
    props: DatePickerCellProps,
    cx: &mut Context<'_, WorkspaceView>,
) -> Stateful<Div> {
    let DatePickerCellProps {
        task_id,
        field,
        selected_date,
        is_danger,
        width,
        theme,
    } = props;
    let raw_id = u64::try_from(task_id.as_i64()).unwrap_or(0);
    let id_prefix = match field {
        DateField::StartDate => "date-start",
        DateField::EndDate => "date-end",
    };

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
}

pub(super) fn render_active_task_date_picker(
    view: &WorkspaceView,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Option<gpui::AnyElement> {
    let picker = view.active_date_picker().copied()?;
    let (selected_date, min_date) = match picker.target {
        DatePickerTarget::TaskField { task_id, field } => {
            let task = view.tasks.iter().find(|task| task.id == task_id)?;
            match field {
                DateField::StartDate => (task.start_date(), None),
                DateField::EndDate => (task.end_date(), task.start_date()),
            }
        }
        DatePickerTarget::ProjectRelease { release_id, .. } => {
            let release = view.project_releases.iter().find(|r| r.id == release_id)?;
            (release.release_date, None)
        }
        DatePickerTarget::ProjectReleaseDraft { .. } => (view.inspector_new_release_date, None),
        DatePickerTarget::ReleasePickerDraft => {
            let selected = view
                .release_picker
                .as_ref()
                .and_then(|p| p.new_release_date);
            (selected, None)
        }
        DatePickerTarget::TimelineReleaseEditorDraft => {
            let selected = view
                .timeline_release_editor
                .as_ref()
                .and_then(|e| e.release_date);
            (selected, None)
        }
        DatePickerTarget::PublishDialogDraft => {
            let selected = view
                .publish_release_dialog
                .as_ref()
                .and_then(|d| d.new_release_date);
            (selected, None)
        }
    };
    Some(
        render_calendar_popover(
            picker,
            view.popover_gen,
            selected_date,
            min_date,
            &[],
            theme,
            cx,
        )
        .into_any_element(),
    )
}

#[derive(Clone, Copy)]
enum CalendarPickerTarget {
    TaskField,
    ProjectRelease { release_id: i64 },
    ProjectReleaseDraft,
    Stage { field: StageEditorDateField },
}

impl CalendarPickerTarget {
    fn key_base(self) -> usize {
        match self {
            Self::Stage {
                field: StageEditorDateField::End,
            } => 100,
            Self::ProjectReleaseDraft => 200,
            Self::ProjectRelease { release_id } => 10_000_usize.saturating_add(
                usize::try_from(release_id.max(0))
                    .unwrap_or(0)
                    .saturating_mul(64),
            ),
            _ => 0,
        }
    }

    fn day_tag(self) -> &'static str {
        match self {
            Self::TaskField { .. } => "cal-day",
            Self::ProjectRelease { .. } => "release-cal-day",
            Self::ProjectReleaseDraft => "release-draft-cal-day",
            Self::Stage { .. } => "stage-cal-day",
        }
    }

    fn prev_tag(self) -> &'static str {
        match self {
            Self::TaskField { .. } => "cal-prev-month",
            Self::ProjectRelease { .. } | Self::ProjectReleaseDraft => "release-cal-prev",
            Self::Stage { .. } => "stage-cal-prev",
        }
    }

    fn next_tag(self) -> &'static str {
        match self {
            Self::TaskField { .. } => "cal-next-month",
            Self::ProjectRelease { .. } | Self::ProjectReleaseDraft => "release-cal-next",
            Self::Stage { .. } => "stage-cal-next",
        }
    }

    fn today_tag(self) -> &'static str {
        match self {
            Self::TaskField => "cal-today-btn",
            Self::ProjectRelease { .. } | Self::ProjectReleaseDraft => "release-cal-today",
            Self::Stage { .. } => "stage-cal-today",
        }
    }

    fn clear_tag(self) -> &'static str {
        match self {
            Self::TaskField => "cal-clear-btn",
            Self::ProjectRelease { .. } | Self::ProjectReleaseDraft => "release-cal-clear",
            Self::Stage { .. } => "stage-cal-clear",
        }
    }

    fn shift_month(
        self,
        this: &mut WorkspaceView,
        delta: i32,
        cx: &mut Context<'_, WorkspaceView>,
    ) {
        match self {
            Self::TaskField | Self::ProjectRelease { .. } | Self::ProjectReleaseDraft => {
                this.shift_date_picker_month(delta, cx);
            }
            Self::Stage { .. } => this.shift_stage_editor_picker_month(delta, cx),
        }
    }

    fn pick(
        self,
        this: &mut WorkspaceView,
        date: Option<CivilDate>,
        window: &mut gpui::Window,
        cx: &mut Context<'_, WorkspaceView>,
    ) {
        match self {
            Self::TaskField | Self::ProjectRelease { .. } | Self::ProjectReleaseDraft => {
                this.pick_date_picker_date(date, Some(window), cx);
            }
            Self::Stage { field } => this.pick_stage_editor_date(field, date, cx),
        }
    }
}

pub(crate) fn render_calendar_popover(
    picker: ActiveDatePicker,
    popover_gen: u64,
    selected_date: Option<CivilDate>,
    min_date: Option<CivilDate>,
    occupied_dates: &[(CivilDate, String)],
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> impl IntoElement {
    let (allow_clear, target) = match picker.target {
        DatePickerTarget::TaskField { .. } => (false, CalendarPickerTarget::TaskField),
        DatePickerTarget::ProjectRelease { release_id, .. } => (
            true,
            CalendarPickerTarget::ProjectRelease {
                release_id: release_id.as_i64(),
            },
        ),
        DatePickerTarget::ProjectReleaseDraft { .. }
        | DatePickerTarget::ReleasePickerDraft
        | DatePickerTarget::TimelineReleaseEditorDraft
        | DatePickerTarget::PublishDialogDraft => (true, CalendarPickerTarget::ProjectReleaseDraft),
    };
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
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_this, _event, _window, cx| {
                            cx.stop_propagation();
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|_this, _event, _window, cx| {
                            cx.stop_propagation();
                        }),
                    )
                    .on_mouse_down_out(cx.listener(move |this, _event, window, cx| {
                        this.schedule_popover_dismiss_on_outside_click(
                            popover_gen,
                            true,
                            window,
                            cx,
                        );
                    }))
                    .child(render_calendar_grid(
                        target,
                        picker.view_month,
                        selected_date,
                        min_date,
                        allow_clear,
                        occupied_dates,
                        theme,
                        cx,
                    )),
            ),
    )
    .with_priority(6)
}

#[allow(clippy::too_many_lines)]
#[allow(clippy::too_many_arguments)]
fn render_calendar_grid(
    target: CalendarPickerTarget,
    view_month: CivilDate,
    selected_date: Option<CivilDate>,
    min_date: Option<CivilDate>,
    allow_clear: bool,
    occupied_dates: &[(CivilDate, String)],
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let view_month = view_month.first_of_month();
    let leading_days = i64::from(view_month.weekday_monday_zero());
    let grid_start = view_month.add_days(-leading_days);
    let today = CivilDate::today();
    let today_disabled = min_date.is_some_and(|min| today < min);
    let key_base = target.key_base();
    let today_tag = target.today_tag();
    let clear_tag = target.clear_tag();
    let weeks: Vec<Vec<CivilDate>> = (0..6)
        .map(|week| {
            (0..7)
                .map(|day| grid_start.add_days(week * 7 + day))
                .collect()
        })
        .collect();

    div()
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
                        .id((target.prev_tag(), key_base))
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
                                target.shift_month(this, -1, cx);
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
                        .id((target.next_tag(), key_base))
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
                                target.shift_month(this, 1, cx);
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
                    let is_selected = selected_date == Some(day);
                    let is_today = day == today;
                    let occupied_by = occupied_dates
                        .iter()
                        .find(|(occupied, _)| *occupied == day)
                        .map(|(_, version)| version.clone());
                    let is_disabled =
                        min_date.is_some_and(|min| day < min) || occupied_by.is_some();
                    let cell_key = key_base + w_idx * 7 + d_idx;
                    let day_tag = target.day_tag();
                    div()
                        .id((day_tag, cell_key))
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
                                    cx.listener(move |this, _event, window, cx| {
                                        cx.stop_propagation();
                                        target.pick(this, Some(day), window, cx);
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
                        .id((today_tag, key_base))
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
                                    cx.listener(move |this, _event, window, cx| {
                                        cx.stop_propagation();
                                        target.pick(this, Some(today), window, cx);
                                    }),
                                )
                        })
                        .child("今天"),
                )
                .when(allow_clear, |el| {
                    el.child(
                        div()
                            .id((clear_tag, key_base))
                            .h(px(24.0))
                            .px_2()
                            .flex()
                            .items_center()
                            .rounded(px(5.0))
                            .text_size(theme.font_px(12.0))
                            .text_color(theme.text_muted)
                            .cursor_pointer()
                            .hover(move |s| s.bg(theme.surface_hover).text_color(theme.danger_text))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _event, window, cx| {
                                    cx.stop_propagation();
                                    target.pick(this, None, window, cx);
                                }),
                            )
                            .child("清除"),
                    )
                }),
        )
}

pub(super) fn render_stage_editor_date_field(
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

pub(super) fn render_stage_editor_calendar(
    editor: &StageEditState,
    field: StageEditorDateField,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let selected = match field {
        StageEditorDateField::Start => editor.start_date,
        StageEditorDateField::End => editor.end_date,
    };
    let min_date = match field {
        StageEditorDateField::End => editor.start_date,
        StageEditorDateField::Start => None,
    };
    let allow_clear = matches!(field, StageEditorDateField::End);
    div()
        .w_full()
        .p_2()
        .rounded(px(8.0))
        .bg(theme.background)
        .border_1()
        .border_color(theme.border)
        .child(render_calendar_grid(
            CalendarPickerTarget::Stage { field },
            editor.picker_month,
            selected,
            min_date,
            allow_clear,
            &[],
            theme,
            cx,
        ))
}
