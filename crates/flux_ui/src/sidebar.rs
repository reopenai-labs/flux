use flux_core::{PROJECT_COLORS, Project, ProjectId, ProjectTaskSummary, SimpleDate};
use gpui::{
    Context, Div, FontWeight, Hsla, IntoElement, MouseButton, Render, SharedString, Stateful,
    Window, div, img, prelude::*, px, relative, rgb, svg,
};

use crate::Theme;
use crate::workspace::{DraggedProject, ProjectFormMode, SIDEBAR_RESIZABLE, WorkspaceView};

const WEEKDAY_LABELS: [&str; 7] = ["一", "二", "三", "四", "五", "六", "日"];

/// Renders the left project list sidebar panel following macOS HIG conventions.
pub(crate) fn render_sidebar(view: &WorkspaceView, cx: &mut Context<'_, WorkspaceView>) -> Div {
    let theme = *cx.global::<Theme>();
    let is_creating = matches!(
        view.project_form.as_ref().map(|f| &f.mode),
        Some(ProjectFormMode::Create)
    );

    div()
        .relative()
        .w(px(view.sidebar_width))
        .h_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .bg(theme.sidebar)
        .border_r_1()
        .border_color(theme.border)
        .child(render_sidebar_header(theme, cx))
        .child(
            div()
                .id("project-list-scroll")
                .flex_1()
                .overflow_y_scroll()
                .px_2p5()
                .py_2()
                .flex()
                .flex_col()
                .gap_1p5()
                .when(is_creating, |el| {
                    el.child(render_expanded_project_card(view, theme, cx))
                })
                .when(view.projects.is_empty() && !is_creating, |el| {
                    el.child(
                        div()
                            .px_3()
                            .py_6()
                            .text_size(px(13.0))
                            .text_color(theme.text_muted)
                            .child("暂无项目，点击上方「+ 新建」创建。"),
                    )
                })
                .children(
                    view.projects
                        .iter()
                        .map(|project| render_project_row(view, project, theme, cx)),
                ),
        )
        .when(SIDEBAR_RESIZABLE, |el| {
            el.child(
                div()
                    .id("sidebar-resize-handle")
                    .absolute()
                    .top_0()
                    .right(px(-3.0))
                    .w(px(6.0))
                    .h_full()
                    .cursor_col_resize()
                    .hover(move |s| s.bg(theme.accent.opacity(0.45)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &gpui::MouseDownEvent, _window, cx| {
                            cx.stop_propagation();
                            let start_x: f32 = event.position.x.into();
                            this.start_sidebar_resize(start_x, cx);
                        }),
                    ),
            )
        })
}

fn render_sidebar_header(theme: Theme, cx: &mut Context<'_, WorkspaceView>) -> Div {
    div()
        .h(px(52.0))
        .px_3()
        .flex()
        .items_center()
        .justify_between()
        .border_b_1()
        .border_color(theme.border)
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(img("app-icon.png").size(px(22.0)).rounded_md())
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_primary)
                        .child("Flux"),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .child(
                    div()
                        .id("new-project-btn")
                        .h(px(28.0))
                        .px_2p5()
                        .rounded(px(7.0))
                        .bg(theme.surface)
                        .border_1()
                        .border_color(theme.border)
                        .flex()
                        .items_center()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_primary)
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.surface_hover))
                        .active(move |s| s.bg(theme.surface_active))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _event, window, cx| {
                                cx.stop_propagation();
                                this.open_create_project_form(window, cx);
                            }),
                        )
                        .child("+ 新建"),
                )
                .child(
                    div()
                        .id("sidebar-collapse-btn")
                        .size(px(28.0))
                        .rounded(px(7.0))
                        .flex()
                        .items_center()
                        .justify_center()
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
                ),
        )
}

fn render_project_row(
    view: &WorkspaceView,
    project: &Project,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Stateful<Div> {
    let project_id = project.id;
    let is_editing = matches!(
        view.project_form.as_ref().map(|f| &f.mode),
        Some(ProjectFormMode::Edit(id)) if *id == project_id
    );
    if is_editing {
        return render_expanded_project_card(view, theme, cx);
    }

    let is_selected = view.selected_project_id == Some(project_id);
    let accent: Hsla = rgb(project.color_hex).into();
    let name: SharedString = project.name.clone().into();
    let desc: SharedString = project.description.clone().into();
    let drag_payload = DraggedProject {
        project_id,
        name: name.clone(),
        color_hex: project.color_hex,
    };
    let summary = view
        .project_summaries
        .get(&project_id)
        .copied()
        .unwrap_or_default();

    let version_badge = format_version_badge(&project.current_version, &project.next_version);
    let release_badge = project.next_release_date.map(format_release_countdown);

    div()
        .id((
            "project-row",
            u64::try_from(project_id.as_i64()).unwrap_or(0),
        ))
        .w_full()
        .h(px(132.0))
        .flex_shrink_0()
        .px_2p5()
        .py_2()
        .rounded(px(9.0))
        .border_1()
        .border_color(if is_selected {
            theme.accent.opacity(0.35)
        } else {
            gpui::transparent_black()
        })
        .flex()
        .flex_col()
        .justify_between()
        .cursor_grab()
        .bg(if is_selected {
            theme.surface_selected
        } else {
            theme.surface.opacity(0.55)
        })
        .hover(move |style| {
            if is_selected {
                style.bg(theme.surface_selected)
            } else {
                style.bg(theme.surface_hover)
            }
        })
        .active(move |style| style.bg(theme.surface_active))
        .on_drag(drag_payload, |dragged, _, _, cx| {
            let name = dragged.name.clone();
            let color_hex = dragged.color_hex;
            cx.new(|_| DragProjectPreview { name, color_hex })
        })
        .drag_over::<DraggedProject>(move |style, _, _, _| {
            style.border_t_2().border_color(theme.accent)
        })
        .on_drop(
            cx.listener(move |this, dragged: &DraggedProject, _window, cx| {
                this.reorder_project(dragged.project_id, project_id, cx);
            }),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _event, _window, cx| {
                this.select_project(project_id, cx);
            }),
        )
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
                        .gap_2()
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .size(px(10.0))
                                .rounded_full()
                                .flex_shrink_0()
                                .bg(accent),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(13.0))
                                .font_weight(if is_selected {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(theme.text_primary)
                                .truncate()
                                .child(name),
                        ),
                )
                .child(render_project_row_actions(project_id, theme, cx)),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .h(px(16.0))
                .pl(px(18.0))
                .text_size(px(11.5))
                .text_color(if project.description.is_empty() {
                    theme.text_muted.opacity(0.5)
                } else {
                    theme.text_muted
                })
                .truncate()
                .child(if project.description.is_empty() {
                    SharedString::from("暂无简介")
                } else {
                    desc
                }),
        )
        .child(
            div()
                .w_full()
                .h(px(20.0))
                .pl(px(18.0))
                .overflow_hidden()
                .flex()
                .items_center()
                .child(if let Some(ver) = version_badge {
                    div()
                        .px_1p5()
                        .py_0p5()
                        .rounded(px(4.0))
                        .bg(theme.surface)
                        .border_1()
                        .border_color(theme.border)
                        .text_size(px(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_secondary)
                        .whitespace_nowrap()
                        .child(ver)
                } else {
                    div()
                        .px_1p5()
                        .py_0p5()
                        .rounded(px(4.0))
                        .bg(theme.surface.opacity(0.65))
                        .border_1()
                        .border_color(theme.border.opacity(0.6))
                        .text_size(px(10.5))
                        .text_color(theme.text_muted.opacity(0.6))
                        .whitespace_nowrap()
                        .child("未设置版本")
                }),
        )
        .child(
            div()
                .w_full()
                .h(px(20.0))
                .pl(px(18.0))
                .overflow_hidden()
                .flex()
                .items_center()
                .child(if let Some((label, tone)) = release_badge {
                    let color = match tone {
                        ReleaseTone::Overdue => theme.danger,
                        ReleaseTone::Soon => rgb(0x00D9_7706).into(),
                        ReleaseTone::Normal => theme.accent_text,
                    };
                    div()
                        .px_1p5()
                        .py_0p5()
                        .rounded(px(4.0))
                        .bg(color.opacity(0.12))
                        .text_size(px(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(color)
                        .whitespace_nowrap()
                        .child(label)
                } else {
                    div()
                        .px_1p5()
                        .py_0p5()
                        .rounded(px(4.0))
                        .bg(theme.surface.opacity(0.65))
                        .border_1()
                        .border_color(theme.border.opacity(0.6))
                        .text_size(px(10.5))
                        .text_color(theme.text_muted.opacity(0.6))
                        .whitespace_nowrap()
                        .child("未设置发布日期")
                }),
        )
        .child(render_project_progress_footer(summary, accent, theme))
}

fn render_project_progress_footer(summary: ProjectTaskSummary, accent: Hsla, theme: Theme) -> Div {
    #[allow(clippy::cast_precision_loss)]
    let ratio = if summary.total_tasks > 0 {
        (summary.done_tasks as f32 / summary.total_tasks as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let progress_label = if summary.total_tasks > 0 {
        format!("{}/{} 已完成", summary.done_tasks, summary.total_tasks)
    } else {
        "暂无任务".to_string()
    };

    div()
        .pl(px(18.0))
        .pt_0p5()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .w_full()
                .h(px(3.0))
                .rounded_full()
                .bg(theme.border)
                .overflow_hidden()
                .child(div().h_full().w(relative(ratio)).rounded_full().bg(accent)),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .text_size(px(10.5))
                .text_color(if summary.total_tasks > 0 {
                    theme.text_muted
                } else {
                    theme.text_muted.opacity(0.6)
                })
                .child(progress_label)
                .when(summary.open_p0_tasks > 0, |el| {
                    el.child(
                        div()
                            .px_1()
                            .rounded(px(3.0))
                            .bg(theme.danger.opacity(0.14))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.danger)
                            .child(format!("P0 ×{}", summary.open_p0_tasks)),
                    )
                }),
        )
}

#[derive(Clone, Copy)]
enum ReleaseTone {
    Overdue,
    Soon,
    Normal,
}

fn format_version_badge(current: &str, next: &str) -> Option<String> {
    let current = current.trim();
    let next = next.trim();
    match (current.is_empty(), next.is_empty()) {
        (true, true) => None,
        (false, true) => Some(format!("当前 {current}")),
        (true, false) => Some(format!("下版 {next}")),
        (false, false) => Some(format!("{current} → {next}")),
    }
}

fn format_release_countdown(release_date: SimpleDate) -> (String, ReleaseTone) {
    let diff = SimpleDate::today().days_between(release_date);
    let date_str = release_date.format_iso();
    if diff < 0 {
        (
            format!("⚠ {date_str} · 逾期{}天", -diff),
            ReleaseTone::Overdue,
        )
    } else if diff == 0 {
        (format!("{date_str} · 今日发布"), ReleaseTone::Soon)
    } else if diff <= 3 {
        (format!("{date_str} · 剩{diff}天"), ReleaseTone::Soon)
    } else {
        (format!("{date_str} · 剩{diff}天"), ReleaseTone::Normal)
    }
}

fn render_project_row_actions(
    project_id: ProjectId,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Stateful<Div> {
    let raw_id = u64::try_from(project_id.as_i64()).unwrap_or(0);

    div()
        .id(("edit-project", raw_id))
        .h(px(20.0))
        .px_1p5()
        .flex_shrink_0()
        .flex()
        .items_center()
        .rounded(px(4.0))
        .text_size(px(11.0))
        .text_color(theme.text_secondary)
        .cursor_pointer()
        .hover(move |s| s.bg(theme.surface).text_color(theme.text_primary))
        .active(move |s| s.bg(theme.surface_active))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _event, window, cx| {
                cx.stop_propagation();
                this.open_edit_project_form(project_id, window, cx);
            }),
        )
        .child("编辑")
}

struct DragProjectPreview {
    name: SharedString,
    color_hex: u32,
}

impl Render for DragProjectPreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let accent: Hsla = rgb(self.color_hex).into();
        div()
            .px_3()
            .py_1p5()
            .rounded(px(8.0))
            .bg(theme.surface)
            .border_1()
            .border_color(theme.accent)
            .shadow_md()
            .flex()
            .items_center()
            .gap_2()
            .child(div().size(px(9.0)).rounded_full().bg(accent))
            .child(
                div()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text_primary)
                    .child(self.name.clone()),
            )
    }
}

fn render_expanded_project_card(
    view: &WorkspaceView,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Stateful<Div> {
    let Some(form) = &view.project_form else {
        return div().id("project-card-empty");
    };

    let (card_id, title) = match form.mode {
        ProjectFormMode::Create => (("project-card-expanded", 0_u64), "新建项目"),
        ProjectFormMode::Edit(id) => (
            (
                "project-card-expanded",
                u64::try_from(id.as_i64()).unwrap_or(0),
            ),
            "编辑项目",
        ),
    };
    let selected_color = form.color_hex;
    let accent: Hsla = rgb(selected_color).into();
    let release_date = form.next_release_date;
    let picker_month = form.release_picker_month;
    let picker_open = picker_month.is_some();

    div()
        .id(card_id)
        .w_full()
        .p_2p5()
        .rounded(px(9.0))
        .bg(theme.surface)
        .border_1()
        .border_color(theme.accent.opacity(0.45))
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
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().size(px(10.0)).rounded_full().bg(accent))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text_primary)
                                .child(title),
                        ),
                )
                .child(
                    div()
                        .id("collapse-project-form-btn")
                        .px_1p5()
                        .py_0p5()
                        .rounded(px(4.0))
                        .text_size(px(11.0))
                        .text_color(theme.text_muted)
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.surface_hover).text_color(theme.text_primary))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _event, _window, cx| {
                                cx.stop_propagation();
                                this.close_project_form(cx);
                            }),
                        )
                        .child("收起"),
                ),
        )
        .child(render_form_field(
            "项目名称",
            form.name_input.clone(),
            theme,
        ))
        .child(render_form_field(
            "项目描述",
            form.desc_input.clone(),
            theme,
        ))
        .child(render_form_field(
            "当前版本",
            form.current_version_input.clone(),
            theme,
        ))
        .child(render_form_field(
            "下个版本",
            form.next_version_input.clone(),
            theme,
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_muted)
                        .child("下个版本发布日期"),
                )
                .child(
                    div()
                        .id("project-release-date-btn")
                        .w_full()
                        .h(px(30.0))
                        .px_2p5()
                        .rounded(px(6.0))
                        .bg(theme.background)
                        .border_1()
                        .border_color(if picker_open {
                            theme.accent
                        } else {
                            theme.border
                        })
                        .flex()
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.surface_hover))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _event, _window, cx| {
                                cx.stop_propagation();
                                this.toggle_project_release_picker(cx);
                            }),
                        )
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(if release_date.is_some() {
                                    theme.text_primary
                                } else {
                                    theme.text_muted
                                })
                                .child(release_date.map_or_else(
                                    || "选择发布日期…".to_string(),
                                    SimpleDate::format_iso,
                                )),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(theme.text_muted)
                                .child(if picker_open { "▴" } else { "▾" }),
                        ),
                )
                .when_some(picker_month, |el, view_month| {
                    el.child(render_inline_release_calendar(
                        view_month,
                        release_date,
                        theme,
                        cx,
                    ))
                }),
        )
        .child(div().flex().items_center().gap_2().py_0p5().children(
            PROJECT_COLORS.iter().copied().map(|hex| {
                let is_active = hex == selected_color;
                let swatch: Hsla = rgb(hex).into();
                div()
                    .id(("project-color", u64::from(hex)))
                    .size(px(20.0))
                    .rounded_full()
                    .bg(swatch)
                    .cursor_pointer()
                    .when(is_active, |el| {
                        el.border_2().border_color(theme.text_primary)
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _event, _window, cx| {
                            this.set_project_form_color(hex, cx);
                        }),
                    )
            }),
        ))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .pt_1()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .id("save-project-btn")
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
                                        this.submit_project_form(cx);
                                    }),
                                )
                                .child("保存"),
                        )
                        .child(
                            div()
                                .id("cancel-project-btn")
                                .h(px(28.0))
                                .px_2p5()
                                .flex()
                                .items_center()
                                .rounded(px(7.0))
                                .border_1()
                                .border_color(theme.border)
                                .text_size(px(12.5))
                                .text_color(theme.text_secondary)
                                .cursor_pointer()
                                .hover(move |s| s.bg(theme.surface_hover))
                                .active(move |s| s.bg(theme.surface_active))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _event, _window, cx| {
                                        this.close_project_form(cx);
                                    }),
                                )
                                .child("取消"),
                        ),
                )
                .when_some(
                    match form.mode {
                        ProjectFormMode::Edit(id) => Some(id),
                        ProjectFormMode::Create => None,
                    },
                    |el, edit_id| {
                        el.child(
                            div()
                                .id("delete-project-btn")
                                .h(px(28.0))
                                .px_2()
                                .flex()
                                .items_center()
                                .rounded(px(7.0))
                                .text_size(px(12.5))
                                .text_color(theme.danger)
                                .cursor_pointer()
                                .hover(move |s| s.bg(theme.surface_hover))
                                .active(move |s| s.bg(theme.surface_active))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _event, _window, cx| {
                                        this.delete_project(edit_id, cx);
                                    }),
                                )
                                .child("删除"),
                        )
                    },
                ),
        )
}

fn render_form_field(
    label: &'static str,
    input: gpui::Entity<crate::text_input::TextInput>,
    theme: Theme,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child(label),
        )
        .child(input)
}

fn render_inline_release_calendar(
    view_month: SimpleDate,
    selected: Option<SimpleDate>,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let first = view_month.first_of_month();
    let offset = i64::from(first.weekday_monday_zero());
    let grid_start = first.add_days(-offset);
    let today = SimpleDate::today();

    div()
        .w_full()
        .mt_1()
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
                        .id("release-cal-prev")
                        .size(px(22.0))
                        .rounded(px(5.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(13.0))
                        .text_color(theme.text_secondary)
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.surface_hover).text_color(theme.text_primary))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _event, _window, cx| {
                                cx.stop_propagation();
                                this.shift_project_release_month(-1, cx);
                            }),
                        )
                        .child("‹"),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_primary)
                        .child(format!("{:04}-{:02}", first.year(), first.month())),
                )
                .child(
                    div()
                        .id("release-cal-next")
                        .size(px(22.0))
                        .rounded(px(5.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(13.0))
                        .text_color(theme.text_secondary)
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.surface_hover).text_color(theme.text_primary))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _event, _window, cx| {
                                cx.stop_propagation();
                                this.shift_project_release_month(1, cx);
                            }),
                        )
                        .child("›"),
                ),
        )
        .child(div().flex().children(WEEKDAY_LABELS.iter().map(|label| {
            div()
                .flex_1()
                .h(px(18.0))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(10.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child(*label)
        })))
        .children((0..6_i64).map(|week| {
            div().flex().children((0..7_i64).map(|dow| {
                let idx = week * 7 + dow;
                let day = grid_start.add_days(idx);
                let in_month = day.month() == first.month() && day.year() == first.year();
                let is_selected = selected == Some(day);
                let is_today = day == today;

                div()
                    .id(("release-cal-day", u64::try_from(idx).unwrap_or(0)))
                    .flex_1()
                    .h(px(24.0))
                    .rounded(px(5.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(11.0))
                    .cursor_pointer()
                    .when(is_selected, |el| {
                        el.bg(theme.accent_fill)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(0x00FF_FFFF))
                    })
                    .when(!is_selected && is_today, |el| {
                        el.border_1()
                            .border_color(theme.accent)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.accent_text)
                    })
                    .when(!is_selected && !is_today, |el| {
                        el.text_color(if in_month {
                            theme.text_primary
                        } else {
                            theme.text_muted.opacity(0.45)
                        })
                    })
                    .when(!is_selected, |el| {
                        el.hover(move |s| s.bg(theme.surface_hover))
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _event, _window, cx| {
                            cx.stop_propagation();
                            this.pick_project_release_date(Some(day), cx);
                        }),
                    )
                    .child(format!("{}", day.day()))
            }))
        }))
        .child(
            div()
                .pt_1()
                .border_t_1()
                .border_color(theme.border)
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .id("release-cal-today")
                        .px_1p5()
                        .py_0p5()
                        .rounded(px(4.0))
                        .text_size(px(11.0))
                        .text_color(theme.accent_text)
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.surface_hover))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _event, _window, cx| {
                                cx.stop_propagation();
                                this.pick_project_release_date(Some(today), cx);
                            }),
                        )
                        .child("今天"),
                )
                .child(
                    div()
                        .id("release-cal-clear")
                        .px_1p5()
                        .py_0p5()
                        .rounded(px(4.0))
                        .text_size(px(11.0))
                        .text_color(theme.text_muted)
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.surface_hover).text_color(theme.text_primary))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _event, _window, cx| {
                                cx.stop_propagation();
                                this.pick_project_release_date(None, cx);
                            }),
                        )
                        .child("清除"),
                ),
        )
}
