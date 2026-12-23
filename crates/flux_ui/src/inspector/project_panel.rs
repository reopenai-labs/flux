use std::sync::Arc;

use flux_core::{MemberStatus, PROJECT_COLORS, ProjectMember};
use gpui::{
    Context, Div, Focusable, FontFeatures, FontWeight, Hsla, MouseButton, div, prelude::*, px, rgb,
    svg,
};

use crate::Theme;
use crate::workspace::{MarkdownTarget, WorkspaceView};

use super::{
    compute_notes_height_bounds, render_inline_markdown_section, render_inspector_close_button,
};

// 6 member rows (6 * 29 + 5 * 2 gap + 8 padding + 2 border).
const MEMBERS_LIST_HEIGHT: f32 = 194.0;

fn estimate_project_other_sections_height(view: &WorkspaceView) -> f32 {
    let header_h =
        40.0 + if view.inspector_color_picker_open {
            36.0
        } else {
            0.0
        } + if view.inspector_project_name_error.is_some() {
            18.0
        } else {
            0.0
        };
    let basic_h = 90.0
        + if view.inspector_task_space_error.is_some() {
            18.0
        } else {
            0.0
        };
    let notes_chrome_h = 62.0;
    let members_h = 54.0
        + MEMBERS_LIST_HEIGHT
        + if view.inspector_adding_member {
            38.0
        } else {
            0.0
        };
    header_h + basic_h + notes_chrome_h + members_h + 16.0
}

fn tabular_nums() -> FontFeatures {
    static TNUM: std::sync::LazyLock<FontFeatures> =
        std::sync::LazyLock::new(|| FontFeatures(Arc::new(vec![("tnum".to_string(), 1)])));
    TNUM.clone()
}

pub(crate) fn render_project_panel(
    view: &mut WorkspaceView,
    window: &gpui::Window,
    body_viewport_h: f32,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> (Div, Option<Div>, bool) {
    let Some(project) = view.selected_project().cloned() else {
        return (
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .py_12()
                .gap_2()
                .child(
                    div()
                        .w_full()
                        .flex()
                        .justify_end()
                        .child(render_inspector_close_button(theme, cx)),
                )
                .child(
                    div()
                        .text_size(theme.font_px(12.5))
                        .text_color(theme.text_muted)
                        .child("选择项目查看详情"),
                ),
            None,
            false,
        );
    };
    let project_id = project.id;
    let description = project.description.clone();
    let other_h = estimate_project_other_sections_height(view);
    let notes_bounds = compute_notes_height_bounds(body_viewport_h, other_h);
    let effective_notes_h = if view.inspector_desc_resized {
        view.inspector_desc_height
            .clamp(notes_bounds.0, notes_bounds.1)
    } else {
        notes_bounds.0
    };
    let needs_scroll = other_h + effective_notes_h > body_viewport_h + 1.0;
    let mut panel = div().flex().flex_col().w_full();
    panel = panel.child(render_project_header(view, &project, theme, cx));
    panel = panel.child(render_basic_properties(view, &project, theme, cx));
    panel = panel.child(render_inline_markdown_section(
        view,
        MarkdownTarget::Project(project_id),
        &description,
        "添加项目备注…",
        notes_bounds,
        theme,
        cx,
    ));
    panel = panel.child(render_members_section(view, window, theme, cx));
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
        Some(render_project_footer(view, project_id, theme, cx)),
        needs_scroll,
    )
}

#[allow(clippy::too_many_lines)]
fn render_project_header(
    view: &WorkspaceView,
    project: &flux_core::Project,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let color: Hsla = rgb(project.color_hex).into();
    let selected_color = project.color_hex;
    let picker_open = view.inspector_color_picker_open;

    let color_trigger = div()
        .id("inspector-project-color-trigger")
        .relative()
        .size(px(22.0))
        .flex_shrink_0()
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(move |s| s.bg(theme.surface_hover))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _event, _window, cx| {
                cx.stop_propagation();
                let next = !this.inspector_color_picker_open;
                this.dismiss_inspector_transient_state(cx);
                this.inspector_color_picker_open = next;
                cx.notify();
            }),
        )
        .child(
            div()
                .size(px(14.0))
                .rounded_full()
                .border_1()
                .border_color(color.opacity(0.35))
                .flex()
                .items_center()
                .justify_center()
                .child(div().size(px(10.0)).rounded_full().bg(color)),
        );

    let mut header = div()
        .relative()
        .w_full()
        .pb(px(12.0))
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap_1p5()
                .child(color_trigger)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(view.inspector_project_name_input.clone()),
                )
                .child(render_inspector_close_button(theme, cx)),
        );

    if let Some(err) = view.inspector_project_name_error.clone() {
        header = header.child(
            div()
                .pl(px(28.0))
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_size(theme.font_px(11.0))
                        .text_color(theme.danger)
                        .child(err),
                )
                .child(
                    div()
                        .id("inspector-discard-project-name")
                        .px_1p5()
                        .py_0p5()
                        .rounded(px(4.0))
                        .text_size(theme.font_px(10.5))
                        .text_color(theme.text_secondary)
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.surface_hover).text_color(theme.text_primary))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _event, _window, cx| {
                                cx.stop_propagation();
                                this.discard_inspector_project_draft(cx);
                            }),
                        )
                        .child("放弃修改"),
                ),
        );
    }

    if picker_open {
        header = header.child(
            div()
                .mt_1()
                .px_2()
                .py_1p5()
                .rounded(px(8.0))
                .bg(theme.surface_elevated)
                .border_1()
                .border_color(theme.border)
                .shadow_md()
                .flex()
                .items_center()
                .gap_2()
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
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_this, _event, _window, cx| cx.stop_propagation()),
                )
                .children(PROJECT_COLORS.iter().copied().map(|hex| {
                    let is_active = hex == selected_color;
                    let swatch: Hsla = rgb(hex).into();
                    div()
                        .id(("inspector-project-color", u64::from(hex)))
                        .size(px(18.0))
                        .rounded_full()
                        .bg(swatch)
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(is_active, |el| {
                            el.border_2().border_color(theme.text_primary)
                        })
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _event, _window, cx| {
                                cx.stop_propagation();
                                this.inspector_color_picker_open = false;
                                this.set_project_color_from_inspector(hex, cx);
                            }),
                        )
                })),
        );
    }

    header
}

#[allow(clippy::too_many_lines)]
fn render_basic_properties(
    view: &WorkspaceView,
    project: &flux_core::Project,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let raw_space = view
        .inspector_project_task_space_input
        .read(cx)
        .value()
        .trim()
        .to_string();
    let valid_space_url = if raw_space.is_empty() {
        None
    } else {
        flux_core::validate_external_url(&raw_space).ok()
    };
    let can_open = valid_space_url.is_some();

    let open_btn = div()
        .id("inspector-open-task-space")
        .size(px(24.0))
        .flex_shrink_0()
        .rounded(px(5.0))
        .flex()
        .items_center()
        .justify_center()
        .when(can_open, |el| {
            let url = valid_space_url.clone().unwrap_or_default();
            el.cursor_pointer()
                .hover(move |s| s.bg(theme.surface_hover))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |_this, _event, _window, cx| {
                        cx.stop_propagation();
                        cx.open_url(&url);
                    }),
                )
        })
        .child(
            svg()
                .path("external-link.svg")
                .size(px(13.0))
                .text_color(if can_open {
                    theme.accent_text
                } else {
                    theme.text_muted.opacity(0.45)
                }),
        );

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
                .h(px(28.0))
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .w(px(64.0))
                        .flex_shrink_0()
                        .text_size(theme.font_px(12.0))
                        .text_color(theme.text_muted)
                        .child("当前里程碑"),
                )
                .child(
                    div()
                        .id("project-current-milestone-readonly")
                        .flex_1()
                        .min_w_0()
                        .h(px(24.0))
                        .px_2()
                        .rounded(px(5.0))
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.surface_hover))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _event, _window, cx| {
                                cx.stop_propagation();
                                this.open_releases_drawer(None, cx);
                            }),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(theme.font_px(12.5))
                                .text_color(if project.current_version.trim().is_empty() {
                                    theme.text_muted
                                } else {
                                    theme.text_primary
                                })
                                .child(if project.current_version.trim().is_empty() {
                                    "自动跟随已上线里程碑".to_string()
                                } else {
                                    project.current_version.clone()
                                }),
                        ),
                ),
        )
        .child(
            div()
                .w_full()
                .h(px(28.0))
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .w(px(64.0))
                        .flex_shrink_0()
                        .text_size(theme.font_px(12.0))
                        .text_color(theme.text_muted)
                        .child("任务空间"),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(view.inspector_project_task_space_input.clone()),
                        )
                        .child(open_btn),
                ),
        );

    if let Some(err) = view.inspector_task_space_error.clone() {
        section = section.child(
            div()
                .pl(px(72.0))
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_size(theme.font_px(11.0))
                        .text_color(theme.danger)
                        .child(err),
                )
                .child(
                    div()
                        .id("inspector-discard-task-space")
                        .px_1p5()
                        .py_0p5()
                        .rounded(px(4.0))
                        .text_size(theme.font_px(10.5))
                        .text_color(theme.text_secondary)
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.surface_hover).text_color(theme.text_primary))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _event, _window, cx| {
                                cx.stop_propagation();
                                this.discard_inspector_project_draft(cx);
                            }),
                        )
                        .child("放弃修改"),
                ),
        );
    }

    section
}

#[allow(clippy::too_many_lines)]
fn render_members_section(
    view: &WorkspaceView,
    window: &gpui::Window,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let raw_query = view
        .inspector_member_search_input
        .read(cx)
        .value()
        .trim()
        .to_string();
    let query_lower = raw_query.to_lowercase();
    let has_query = !query_lower.is_empty();
    let all_active_count = view
        .project_members
        .iter()
        .filter(|member| member.status == MemberStatus::Active)
        .count();
    let active_members: Vec<ProjectMember> = view
        .project_members
        .iter()
        .filter(|member| {
            member.status == MemberStatus::Active
                && (!has_query || member.name.to_lowercase().contains(&query_lower))
        })
        .cloned()
        .collect();
    let departed_members: Vec<ProjectMember> = view
        .project_members
        .iter()
        .filter(|member| {
            member.status == MemberStatus::Departed
                && (!has_query || member.name.to_lowercase().contains(&query_lower))
        })
        .cloned()
        .collect();
    let adding = view.inspector_adding_member;
    let departed_expanded = view.inspector_departed_expanded || has_query;
    let search_focused = view
        .inspector_member_search_input
        .read(cx)
        .focus_handle(cx)
        .is_focused(window);
    let show_search = view.project_members.len() > 5 || has_query || search_focused;

    let header_row = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .flex_shrink_0()
                .child(
                    div()
                        .text_size(theme.font_px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_muted)
                        .child("成员"),
                )
                .when(all_active_count > 0, |el| {
                    el.child(
                        div()
                            .text_size(theme.font_px(11.0))
                            .font_features(tabular_nums())
                            .text_color(theme.text_muted)
                            .child(format!("{all_active_count}")),
                    )
                }),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .when(show_search, |el| {
                    el.child(
                        div()
                            .w(px(if search_focused { 132.0 } else { 116.0 }))
                            .h(px(22.0))
                            .px_1p5()
                            .rounded(px(5.0))
                            .bg(if search_focused {
                                theme.surface
                            } else {
                                theme.surface.opacity(0.65)
                            })
                            .border_1()
                            .border_color(if search_focused {
                                theme.accent
                            } else {
                                theme.grid_line
                            })
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .gap_1()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|_this, _event, _window, cx| cx.stop_propagation()),
                            )
                            .child(
                                svg()
                                    .path("search.svg")
                                    .size(px(11.0))
                                    .flex_shrink_0()
                                    .text_color(theme.text_muted),
                            )
                            // Three-part flex layout: icon — clipped flexible input — shrink-proof clear button.
                            .child(
                                div()
                                    .flex()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .child(view.inspector_member_search_input.clone()),
                            )
                            .when(has_query, |inner| {
                                inner.child(
                                    div()
                                        .id("inspector-member-search-clear")
                                        .size(px(15.0))
                                        .flex_shrink_0()
                                        .rounded(px(3.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .text_size(theme.font_px(11.0))
                                        .text_color(theme.text_muted)
                                        .hover(move |s| {
                                            s.bg(theme.surface_hover).text_color(theme.text_primary)
                                        })
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _event, _window, cx| {
                                                cx.stop_propagation();
                                                clear_member_search(this, cx);
                                            }),
                                        )
                                        .child("×"),
                                )
                            }),
                    )
                })
                .child(
                    div()
                        .id("inspector-toggle-add-member")
                        .size(px(22.0))
                        .rounded(px(5.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .text_size(theme.font_px(15.0))
                        .text_color(theme.text_muted)
                        .hover(move |s| s.bg(theme.surface_hover).text_color(theme.text_primary))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _event, window, cx| {
                                cx.stop_propagation();
                                this.inspector_adding_member = !this.inspector_adding_member;
                                if this.inspector_adding_member {
                                    let handle =
                                        this.inspector_new_member_input.read(cx).focus_handle(cx);
                                    window.focus(&handle, cx);
                                }
                                cx.notify();
                            }),
                        )
                        .child("+"),
                ),
        );

    let mut section = div()
        .w_full()
        .pt(px(14.0))
        .border_t_1()
        .border_color(theme.grid_line)
        .flex()
        .flex_col()
        .gap_1p5()
        .child(header_row);

    if adding {
        section = section.child(
            div()
                .w_full()
                .py_1()
                .child(view.inspector_new_member_input.clone()),
        );
    }

    if active_members.is_empty() && departed_members.is_empty() && !adding {
        let mut empty = div()
            .w_full()
            .px_2()
            .py_4()
            .rounded(px(8.0))
            .bg(theme.surface)
            .border_1()
            .border_color(theme.grid_line)
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_1()
            .text_size(theme.font_px(12.0))
            .text_color(theme.text_muted)
            .child(if has_query {
                "未找到匹配成员"
            } else {
                "暂无成员"
            });
        if has_query {
            empty = empty.child(
                div()
                    .id("inspector-member-search-clear-empty")
                    .px_1p5()
                    .py_0p5()
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .text_size(theme.font_px(11.0))
                    .text_color(theme.accent_text)
                    .hover(move |s| s.bg(theme.surface_hover))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _event, _window, cx| {
                            cx.stop_propagation();
                            clear_member_search(this, cx);
                        }),
                    )
                    .child("清空搜索"),
            );
        }
        return section.child(empty);
    }

    let mut list = div()
        .id("inspector-members-scroll")
        .w_full()
        .h(px(MEMBERS_LIST_HEIGHT))
        .min_h_0()
        .p_1()
        .rounded(px(8.0))
        .bg(theme.surface)
        .border_1()
        .border_color(theme.grid_line)
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap_0p5();

    for member in &active_members {
        list = list.child(render_member_row(view, member, false, theme, cx));
    }

    if !departed_members.is_empty() {
        let chevron = if departed_expanded { "▾" } else { "▸" };
        list = list.child(
            div()
                .id("inspector-toggle-departed")
                .mt_1()
                .h(px(24.0))
                .px_1p5()
                .rounded(px(5.0))
                .flex()
                .items_center()
                .gap_1()
                .flex_shrink_0()
                .cursor_pointer()
                .text_size(theme.font_px(11.5))
                .text_color(theme.text_muted)
                .hover(move |s| s.bg(theme.surface_hover).text_color(theme.text_secondary))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _event, _window, cx| {
                        cx.stop_propagation();
                        this.inspector_departed_expanded = !this.inspector_departed_expanded;
                        cx.notify();
                    }),
                )
                .child(format!("{chevron} 已离职 ({})", departed_members.len())),
        );
        if departed_expanded {
            for member in &departed_members {
                list = list.child(render_member_row(view, member, true, theme, cx));
            }
        }
    }

    section.child(list)
}

fn clear_member_search(view: &mut WorkspaceView, cx: &mut Context<'_, WorkspaceView>) {
    view.inspector_member_search_input
        .update(cx, |input, cx| input.set_value("", cx));
    cx.notify();
}

#[allow(clippy::too_many_lines)]
fn render_member_row(
    view: &WorkspaceView,
    member: &ProjectMember,
    departed: bool,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> gpui::Stateful<Div> {
    let member_id = member.id;
    let raw_id = u64::try_from(member_id).unwrap_or(0);
    let is_renaming = view
        .inspector_member_rename
        .as_ref()
        .is_some_and(|rename| rename.member_id == member_id);

    if is_renaming && let Some(rename) = view.inspector_member_rename.as_ref() {
        return div()
            .id(("member-rename-row", raw_id))
            .w_full()
            .flex_shrink_0()
            .py_0p5()
            .child(rename.input.clone());
    }

    let initial: String = member
        .name
        .chars()
        .next()
        .map_or_else(|| "?".into(), |ch| ch.to_uppercase().to_string());
    let member_clone = member.clone();

    let group_name: gpui::SharedString = format!("member-row-{raw_id}").into();
    div()
        .id(("member-row", raw_id))
        .group(group_name.clone())
        .w_full()
        .h(px(29.0))
        .flex_shrink_0()
        .px_1p5()
        .rounded(px(6.0))
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .hover(move |s| s.bg(theme.surface_hover))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .size(px(18.0))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(if departed {
                            theme.surface
                        } else {
                            theme.accent.opacity(0.14)
                        })
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(theme.font_px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if departed {
                            theme.text_muted
                        } else {
                            theme.accent_text
                        })
                        .child(initial),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(theme.font_px(12.5))
                        .text_color(if departed {
                            theme.text_muted
                        } else {
                            theme.text_primary
                        })
                        .child(member.name.clone()),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .opacity(0.0)
                .group_hover(group_name, |s| s.opacity(1.0))
                .when(!departed, |el| {
                    el.child(
                        div()
                            .id(("member-rename-btn", raw_id))
                            .px_1p5()
                            .py_0p5()
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .text_size(theme.font_px(11.0))
                            .text_color(theme.text_secondary)
                            .hover(move |s| s.bg(theme.surface).text_color(theme.text_primary))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _event, window, cx| {
                                    cx.stop_propagation();
                                    this.start_member_rename(&member_clone, window, cx);
                                }),
                            )
                            .child("改名"),
                    )
                    .child(
                        div()
                            .id(("member-depart-btn", raw_id))
                            .px_1p5()
                            .py_0p5()
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .text_size(theme.font_px(11.0))
                            .text_color(theme.text_muted)
                            .hover(move |s| {
                                s.bg(theme.danger.opacity(0.12)).text_color(theme.danger)
                            })
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _event, _window, cx| {
                                    cx.stop_propagation();
                                    this.set_member_status(member_id, MemberStatus::Departed, cx);
                                }),
                            )
                            .child("离职"),
                    )
                })
                .when(departed, |el| {
                    el.child(
                        div()
                            .id(("member-restore-btn", raw_id))
                            .px_1p5()
                            .py_0p5()
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .text_size(theme.font_px(11.0))
                            .text_color(theme.accent_text)
                            .hover(move |s| s.bg(theme.surface))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _event, _window, cx| {
                                    cx.stop_propagation();
                                    this.set_member_status(member_id, MemberStatus::Active, cx);
                                }),
                            )
                            .child("恢复"),
                    )
                }),
        )
}

fn render_project_footer(
    view: &WorkspaceView,
    project_id: flux_core::ProjectId,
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
                .id("inspector-delete-project")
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
                        this.request_delete_project(project_id, window, cx);
                    }),
                )
                .child("删除项目"),
        )
        .child(super::render_save_feedback(view, theme))
}
