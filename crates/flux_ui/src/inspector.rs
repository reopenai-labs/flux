mod project_panel;
mod releases_panel;
mod task_panel;

use std::time::Duration;

use flux_core::{
    CivilDate, MemberStatus, ProjectId, ProjectMember, ProjectReleaseId, TaskFieldSlice, TaskId,
    TaskPatch, TaskPriority, UpdateProject, WorkScope, normalize_assignees,
};
use gpui::{
    Context, Div, Entity, Focusable, FontWeight, MouseButton, Window, div, point, prelude::*, px,
    svg,
};

use crate::Theme;
use crate::multiline_input::{MultilineInput, MultilineInputEvent};
use crate::text_input::{TextInput, TextInputEvent};
use crate::workspace::{
    ConfirmAction, ConfirmDialog, DatePickerTarget, InspectorTab, MarkdownEditState,
    MarkdownTarget, MemberRenameState, ReleaseNotesEditState, ReleaseRenameState, WorkspaceView,
};

pub(crate) use project_panel::render_project_panel;
pub(crate) use releases_panel::render_releases_panel;
pub(crate) use task_panel::render_task_panel;

/// How the right-hand inspector drawer is attached relative to the Gantt content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InspectorMode {
    Docked,
    Overlay,
}

#[derive(Clone)]
struct DraggedInspectorTab {
    tab: InspectorTab,
    icon: &'static str,
    label: &'static str,
}

struct DragInspectorTabPreview {
    icon: &'static str,
    label: &'static str,
}

impl gpui::Render for DragInspectorTabPreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        div()
            .px_2p5()
            .py_1()
            .rounded(px(8.0))
            .bg(theme.surface_elevated.opacity(0.92))
            .border_1()
            .border_color(theme.accent.opacity(0.55))
            .shadow_md()
            .flex()
            .items_center()
            .gap_1p5()
            .child(
                svg()
                    .path(self.icon)
                    .size(px(15.0))
                    .text_color(theme.accent_text),
            )
            .child(
                div()
                    .text_size(theme.font_px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text_primary)
                    .child(self.label),
            )
    }
}

fn inspector_tab_meta(
    tab: InspectorTab,
) -> (&'static str, &'static str, &'static str, &'static str) {
    match tab {
        InspectorTab::Task => ("rail-task", "inspector-task.svg", "任务详情", "任务"),
        InspectorTab::Releases => (
            "rail-releases",
            "inspector-releases.svg",
            "里程碑",
            "里程碑",
        ),
        InspectorTab::Project => ("rail-project", "inspector-project.svg", "项目设置", "项目"),
    }
}

#[allow(clippy::too_many_lines)]
pub(crate) fn render_tool_rail(
    view: &WorkspaceView,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> gpui::AnyElement {
    let active_tab = view.inspector_tab;
    let tab_order = view.inspector_tab_order;
    let show_labels = view.show_inspector_rail_labels;
    let hovered_tab = view.hovered_rail_tab;
    let rail_width = view.inspector_rail_width();

    let rail_button = |tab: InspectorTab, cx: &mut Context<'_, WorkspaceView>| {
        let (id, icon, label, short_label) = inspector_tab_meta(tab);
        let active = active_tab == Some(tab);
        let is_hovered = !show_labels && hovered_tab == Some(tab);
        let drag_payload = DraggedInspectorTab { tab, icon, label };
        let mut btn = div()
            .id(id)
            .group(id)
            .relative()
            .rounded(px(6.0))
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .cursor_pointer()
            .when(show_labels, |el| {
                el.w(px(46.0)).py(px(5.0)).flex_col().gap(px(2.0))
            })
            .when(!show_labels, |el| el.size(px(28.0)))
            .when(active, |el| {
                el.bg(theme.accent.opacity(0.14))
                    .text_color(theme.accent_text)
            })
            .when(!active, |el| {
                el.text_color(theme.text_muted)
                    .hover(move |s| s.bg(theme.surface_hover).text_color(theme.text_primary))
            })
            .on_hover(cx.listener(move |this, hovered: &bool, _window, cx| {
                let next = if *hovered { Some(tab) } else { None };
                if *hovered {
                    if this.hovered_rail_tab != next {
                        this.hovered_rail_tab = next;
                        cx.notify();
                    }
                } else if this.hovered_rail_tab == Some(tab) {
                    this.hovered_rail_tab = None;
                    cx.notify();
                }
            }))
            .on_drag(drag_payload, |payload, _offset, _window, cx| {
                cx.new(|_| DragInspectorTabPreview {
                    icon: payload.icon,
                    label: payload.label,
                })
            })
            .drag_over::<DraggedInspectorTab>(move |style, _, _, _| {
                style.border_t_2().border_color(theme.accent)
            })
            .on_drop(
                cx.listener(move |this, dragged: &DraggedInspectorTab, _window, cx| {
                    this.reorder_inspector_tabs(dragged.tab, tab, cx);
                }),
            )
            .on_click(cx.listener(move |this, _event, window, cx| {
                this.toggle_inspector_tab(tab, cx);
                window.focus(&this.focus_handle, cx);
            }))
            .child(
                svg()
                    .path(icon)
                    .size(px(if show_labels { 16.0 } else { 18.0 }))
                    .text_color(if active {
                        theme.accent_text
                    } else {
                        theme.text_muted
                    })
                    .when(!active, |el| {
                        el.group_hover(id, move |s| s.text_color(theme.text_primary))
                    }),
            );

        if show_labels {
            btn = btn.child(
                div()
                    .text_size(theme.font_px(10.0))
                    .line_height(px(12.0))
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(if active {
                        theme.accent_text
                    } else {
                        theme.text_secondary
                    })
                    .when(!active, |el| {
                        el.group_hover(id, move |s| s.text_color(theme.text_primary))
                    })
                    .child(short_label),
            );
        }

        if active {
            btn = btn.child(
                div()
                    .absolute()
                    .right(px(2.0))
                    .top(px(if show_labels { 8.0 } else { 7.0 }))
                    .bottom(px(if show_labels { 8.0 } else { 7.0 }))
                    .w(px(2.0))
                    .rounded_full()
                    .bg(theme.accent),
            );
        }

        if is_hovered {
            btn = btn.child(
                div()
                    .absolute()
                    .right(px(34.0))
                    .top(px(3.0))
                    .px_2()
                    .py(px(3.0))
                    .rounded(px(5.0))
                    .bg(theme.surface_elevated)
                    .border_1()
                    .border_color(theme.border)
                    .shadow_md()
                    .whitespace_nowrap()
                    .text_size(theme.font_px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text_primary)
                    .child(label),
            );
        }
        btn
    };

    let mut rail = div()
        .id("inspector-tool-rail")
        .w(px(rail_width))
        .h_full()
        .flex_shrink_0()
        .bg(theme.sidebar)
        .border_l_1()
        .border_color(theme.border)
        .flex()
        .flex_col()
        .items_center()
        .pt(px(6.0))
        .gap(px(if show_labels { 6.0 } else { 4.0 }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|_this, _event, _window, cx| {
                cx.stop_propagation();
            }),
        );
    for tab in tab_order {
        rail = rail.child(rail_button(tab, cx));
    }
    rail.into_any_element()
}

pub(crate) fn render_inspector_resize_handle(
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> impl IntoElement {
    div()
        .id("inspector-resize-handle")
        .absolute()
        .top_0()
        .bottom_0()
        .left_0()
        .w(px(6.0))
        .cursor_col_resize()
        .hover(move |s| s.bg(theme.accent.opacity(0.35)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, event: &gpui::MouseDownEvent, _window, cx| {
                cx.stop_propagation();
                let start_x: f32 = event.position.x.into();
                this.start_inspector_resize(start_x, cx);
            }),
        )
}

pub(crate) const NOTES_HARD_MIN_H: f32 = 88.0;
pub(crate) const NOTES_HARD_MAX_H: f32 = 1600.0;
const INSPECTOR_FOOTER_H: f32 = 40.0;

/// Computes `(min_h, max_h)` for the inline Markdown notes box: `min_h` fills
/// remaining viewport space without leaving a bottom void, while `max_h` lets
/// the user freely drag the notes box taller as needed.
pub(crate) fn compute_notes_height_bounds(
    body_viewport_h: f32,
    other_sections_h: f32,
) -> (f32, f32) {
    let fit_h = (body_viewport_h - other_sections_h).max(NOTES_HARD_MIN_H);
    let min_h = fit_h.min(NOTES_HARD_MAX_H);
    (min_h, NOTES_HARD_MAX_H)
}

pub(crate) fn render_save_feedback(view: &WorkspaceView, theme: Theme) -> Div {
    if !view.inspector_save_feedback_visible {
        return div();
    }
    div()
        .flex()
        .items_center()
        .gap_1()
        .child(
            div()
                .size(px(5.0))
                .rounded_full()
                .bg(theme.success.opacity(0.85)),
        )
        .child(
            div()
                .text_size(theme.font_px(11.0))
                .text_color(theme.text_muted)
                .child("已自动保存"),
        )
}

pub(crate) fn render_inspector(
    view: &mut WorkspaceView,
    window: &mut Window,
    theme: Theme,
    _mode: InspectorMode,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let Some(tab) = view.inspector_tab else {
        return div();
    };
    let window_h: f32 = window.viewport_size().height.into();
    // Toolbar (52px) + fixed footer (40px) + body vertical padding (24px).
    let body_viewport_h = (window_h - 52.0 - INSPECTOR_FOOTER_H - 24.0).max(180.0);
    let (body, footer, needs_scroll) = match tab {
        InspectorTab::Task => render_task_panel(view, window, body_viewport_h, theme, cx),
        InspectorTab::Releases => render_releases_panel(view, theme, cx),
        InspectorTab::Project => render_project_panel(view, window, body_viewport_h, theme, cx),
    };
    let drawer_bg = if theme.is_dark {
        theme.sidebar.blend(gpui::white().opacity(0.025))
    } else {
        theme.sidebar
    };
    let mut body_container = div()
        .id("inspector-body")
        .flex_1()
        .min_h_0()
        .px_4()
        .py_3()
        .flex()
        .flex_col();
    body_container = if needs_scroll {
        let scroll_box = body_container.overflow_y_scroll();
        if tab == InspectorTab::Releases {
            scroll_box.track_scroll(&view.inspector_releases_scroll)
        } else {
            scroll_box
        }
    } else {
        body_container.overflow_hidden()
    };
    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(drawer_bg)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _event, window, cx| {
                cx.stop_propagation();
                this.clear_all_popovers();
                this.close_assignee_picker(cx);
                this.inspector_color_picker_open = false;
                this.inspector_group_picker_open = false;
                if this.markdown_edit.is_some() {
                    this.commit_markdown_edit(cx);
                }
                this.commit_or_cancel_inspector_inline_edits(cx);
                this.commit_or_cancel_release_draft(cx);
                this.commit_or_cancel_link_draft(cx);
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }),
        )
        .child(body_container.child(body))
        .when_some(footer, |el, footer_content| {
            el.child(
                div()
                    .h(px(INSPECTOR_FOOTER_H))
                    .flex_shrink_0()
                    .px_4()
                    .border_t_1()
                    .border_color(theme.grid_line)
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(footer_content),
            )
        })
}

pub(crate) fn render_inspector_close_button(
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> gpui::Stateful<Div> {
    div()
        .id("inspector-close-btn")
        .size(px(22.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.0))
        .cursor_pointer()
        .text_size(theme.font_px(14.0))
        .text_color(theme.text_muted)
        .hover(move |s| s.bg(theme.surface_hover).text_color(theme.text_primary))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _event, window, cx| {
                cx.stop_propagation();
                this.close_inspector_drawer(cx);
                window.focus(&this.focus_handle, cx);
            }),
        )
        .child("×")
}

#[allow(clippy::too_many_lines)]
pub(crate) fn render_inline_markdown_section(
    view: &mut WorkspaceView,
    target: MarkdownTarget,
    source: &str,
    placeholder: &'static str,
    notes_bounds: (f32, f32),
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let editing = view
        .markdown_edit
        .as_ref()
        .is_some_and(|edit| edit.target == target);
    let (min_h, max_h) = notes_bounds;
    view.inspector_notes_bounds = (min_h, max_h);
    let height = if view.inspector_desc_resized {
        view.inspector_desc_height.clamp(min_h, max_h)
    } else {
        min_h
    };
    let is_resizing = view.resizing_inspector_desc_height().is_some();
    let (id_prefix, task_id, entity_key) = match target {
        MarkdownTarget::Project(project_id) => (
            "project-desc",
            None,
            crate::markdown::MarkdownEntityKey::Project(project_id),
        ),
        MarkdownTarget::Task(task_id) => (
            "task-desc",
            Some(task_id),
            crate::markdown::MarkdownEntityKey::Task(task_id),
        ),
    };

    let content: gpui::AnyElement = if editing {
        if let Some(edit) = view.markdown_edit.as_ref() {
            div()
                .size_full()
                .p_2()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_this, _event, _window, cx| cx.stop_propagation()),
                )
                .child(edit.input.clone())
                .into_any_element()
        } else {
            div().into_any_element()
        }
    } else if source.trim().is_empty() {
        div()
            .id((id_prefix, 1_u64))
            .size_full()
            .p_2p5()
            .cursor_text()
            .text_size(theme.font_px(12.5))
            .text_color(theme.text_muted)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _event, window, cx| {
                    cx.stop_propagation();
                    this.start_markdown_edit(target, window, cx);
                }),
            )
            .child(placeholder)
            .into_any_element()
    } else {
        let rendered =
            crate::markdown::render_markdown(view, task_id, source, entity_key, theme, cx);
        div()
            .id((id_prefix, 2_u64))
            .size_full()
            .overflow_y_scroll()
            .p_2p5()
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _event, window, cx| {
                    cx.stop_propagation();
                    this.start_markdown_edit(target, window, cx);
                }),
            )
            .child(rendered)
            .into_any_element()
    };

    let action_btn = if editing {
        div()
            .id((id_prefix, 3_u64))
            .px_1p5()
            .py_0p5()
            .rounded(px(4.0))
            .cursor_pointer()
            .text_size(theme.font_px(11.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.accent_text)
            .hover(move |s| s.bg(theme.surface_hover))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _event, window, cx| {
                    cx.stop_propagation();
                    this.commit_markdown_edit(cx);
                    window.focus(&this.focus_handle, cx);
                }),
            )
            .child("完成")
    } else {
        div()
            .id((id_prefix, 4_u64))
            .px_1p5()
            .py_0p5()
            .rounded(px(4.0))
            .cursor_pointer()
            .text_size(theme.font_px(11.5))
            .text_color(theme.text_muted)
            .hover(move |s| s.bg(theme.surface_hover).text_color(theme.text_primary))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _event, window, cx| {
                    cx.stop_propagation();
                    this.start_markdown_edit(target, window, cx);
                }),
            )
            .child("编辑")
    };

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
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(theme.font_px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_muted)
                        .child("备注"),
                )
                .child(action_btn),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .child(
                    div()
                        .w_full()
                        .h(px(height))
                        .rounded(px(8.0))
                        .bg(theme.surface)
                        .border_1()
                        .border_color(if editing {
                            theme.accent
                        } else {
                            theme.grid_line
                        })
                        .overflow_hidden()
                        .child(content),
                )
                .child(
                    div()
                        .id((id_prefix, 5_u64))
                        .w_full()
                        .h(px(8.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_ns_resize()
                        .group("desc-resize-handle")
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, event: &gpui::MouseDownEvent, _window, cx| {
                                cx.stop_propagation();
                                let start_y: f32 = event.position.y.into();
                                this.start_inspector_desc_resize(start_y, cx);
                            }),
                        )
                        .child(
                            div()
                                .w(px(if is_resizing { 36.0 } else { 24.0 }))
                                .h(px(if is_resizing { 2.5 } else { 2.0 }))
                                .rounded_full()
                                .bg(if is_resizing {
                                    theme.accent
                                } else {
                                    theme.border.opacity(0.45)
                                })
                                .group_hover("desc-resize-handle", move |s| {
                                    s.w(px(36.0)).h(px(2.5)).bg(theme.accent)
                                }),
                        ),
                ),
        )
}

/// 由项目任务空间链接与单据号拼接默认单据 URL。
pub(crate) fn compose_task_space_url(base: &str, ticket: &str) -> String {
    let base = base.trim().trim_end_matches('/');
    let ticket = ticket.trim().trim_start_matches('/');
    if base.is_empty() || ticket.is_empty() {
        return String::new();
    }
    format!("{base}/{ticket}")
}

impl WorkspaceView {
    pub(crate) fn reset_project_inspector_transient_state(&mut self, cx: &mut Context<'_, Self>) {
        self.inspector_project_name_error = None;
        self.inspector_task_space_error = None;
        self.inspector_error = None;
        self.inspector_color_picker_open = false;
        self.inspector_adding_release = false;
        self.inspector_adding_member = false;
        self.inspector_member_rename = None;
        if self.inspector_release_rename.is_some() {
            self.commit_release_rename(cx);
        }
        self.inspector_release_rename = None;
        self.inspector_release_notes_edit = None;
        self.inspector_save_feedback_visible = false;
        self.inspector_member_search_input
            .update(cx, |input, cx| input.set_value("", cx));
        self.inspector_project_name_input
            .update(cx, |input, cx| input.set_error_highlight(false, cx));
        self.inspector_project_task_space_input
            .update(cx, |input, cx| input.set_error_highlight(false, cx));
        if let Some(project) = self.selected_project().cloned() {
            self.inspector_project_name_input
                .update(cx, |input, cx| input.set_value(&project.name, cx));
            self.inspector_project_version_input
                .update(cx, |input, cx| {
                    input.set_value(&project.current_version, cx);
                });
            self.inspector_project_task_space_input
                .update(cx, |input, cx| input.set_value(&project.task_space_url, cx));
        } else {
            self.inspector_project_name_input
                .update(cx, |input, cx| input.set_value("", cx));
            self.inspector_project_version_input
                .update(cx, |input, cx| input.set_value("", cx));
            self.inspector_project_task_space_input
                .update(cx, |input, cx| input.set_value("", cx));
        }
    }

    /// Flushes any uncommitted inline inspector inputs (project info, task title,
    /// group name) to their current target before switching selection, tabs, or
    /// closing the inspector drawer. Returns `false` if validation failed.
    pub(crate) fn flush_inspector_drafts(&mut self, cx: &mut Context<'_, Self>) -> bool {
        if self.inspector_tab == Some(InspectorTab::Project) {
            self.submit_project_info(cx);
            return self.inspector_project_name_error.is_none()
                && self.inspector_task_space_error.is_none();
        } else if self.inspector_tab == Some(InspectorTab::Task) {
            if self.selected_group_id.is_some() {
                self.submit_group_rename_from_inspector(cx);
            } else if self.selected_task_id.is_some() && self.selected_task_ids.len() <= 1 {
                self.submit_task_title_from_inspector(cx);
            }
        } else if self.inspector_tab == Some(InspectorTab::Releases) {
            if self.inspector_release_rename.is_some() {
                self.commit_release_rename(cx);
                if self.inspector_error.is_some() {
                    return false;
                }
            }
            if self.inspector_release_notes_edit.is_some() {
                self.commit_release_notes_edit(cx);
                if self.inspector_error.is_some() {
                    return false;
                }
            }
            if self.inspector_adding_release {
                self.commit_or_cancel_release_draft(cx);
                if self.inspector_error.is_some() {
                    return false;
                }
            }
        }
        true
    }

    pub(crate) fn reorder_inspector_tabs(
        &mut self,
        dragged: InspectorTab,
        target: InspectorTab,
        cx: &mut Context<'_, Self>,
    ) {
        if dragged == target {
            return;
        }
        let mut order: Vec<InspectorTab> = self
            .inspector_tab_order
            .iter()
            .copied()
            .filter(|&tab| tab != dragged)
            .collect();
        if let Some(target_idx) = order.iter().position(|&tab| tab == target) {
            order.insert(target_idx, dragged);
        } else {
            order.push(dragged);
        }
        if order.len() == 3 {
            self.inspector_tab_order = [order[0], order[1], order[2]];
            self.persist_ui_state(cx);
            cx.notify();
        }
    }

    pub(crate) fn toggle_inspector_tab(&mut self, tab: InspectorTab, cx: &mut Context<'_, Self>) {
        if !self.flush_inspector_drafts(cx) {
            return;
        }
        self.dismiss_inspector_transient_state(cx);
        self.reset_project_inspector_transient_state(cx);
        if self.inspector_tab == Some(tab) {
            self.inspector_tab = None;
        } else {
            self.inspector_tab = Some(tab);
            if tab == InspectorTab::Releases {
                self.scroll_releases_to_current_version(cx);
            }
        }
        self.sync_inspector_inputs(cx);
        self.persist_ui_state(cx);
        self.schedule_timeline_scroll_clamp(cx);
        cx.notify();
    }

    pub(crate) fn trigger_inspector_save_feedback(&mut self, cx: &mut Context<'_, Self>) {
        if self.inspector_tab.is_none() {
            return;
        }
        self.inspector_save_feedback_seq = self.inspector_save_feedback_seq.wrapping_add(1);
        let seq = self.inspector_save_feedback_seq;
        self.inspector_save_feedback_visible = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1800))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.inspector_save_feedback_seq == seq && this.inspector_save_feedback_visible {
                    this.inspector_save_feedback_visible = false;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn scroll_releases_to_current_version(&self, cx: &mut Context<'_, Self>) {
        const ROW_STRIDE: f32 = 31.0; // 29px row + 2px gap_0p5
        let anchor_idx =
            release_list_anchor_index(&self.project_releases, flux_core::CivilDate::today());
        #[allow(clippy::cast_precision_loss)]
        let target_y = (anchor_idx as f32) * ROW_STRIDE;
        let current_y = (-f32::from(self.inspector_releases_scroll.offset().y)).max(0.0);
        // Already at the first row with anchor at index 0 — skip redundant scroll/re-render.
        if anchor_idx == 0 && current_y < 0.5 {
            return;
        }
        self.inspector_releases_scroll
            .set_offset(point(px(0.0), px(-target_y)));
        if anchor_idx == 0 {
            return;
        }
        // Re-apply after the drawer finishes its first layout pass so GPUI's
        // ScrollHandle has a non-zero max_offset when reopening a closed drawer.
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(24))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.inspector_tab != Some(InspectorTab::Releases) {
                    return;
                }
                let latest_idx = release_list_anchor_index(
                    &this.project_releases,
                    flux_core::CivilDate::today(),
                );
                #[allow(clippy::cast_precision_loss)]
                let desired_y = (latest_idx as f32) * ROW_STRIDE;
                let max_scroll = f32::from(this.inspector_releases_scroll.max_offset().y).max(0.0);
                let clamped_y = desired_y.min(max_scroll);
                let now_y = (-f32::from(this.inspector_releases_scroll.offset().y)).max(0.0);
                if (now_y - clamped_y).abs() > 0.5 {
                    this.inspector_releases_scroll
                        .set_offset(point(px(0.0), px(-clamped_y)));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn schedule_timeline_scroll_clamp(&mut self, cx: &mut Context<'_, Self>) {
        self.pending_timeline_scroll_clamp = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(24))
                .await;
            let _ = this.update(cx, |this, cx| {
                if !this.pending_timeline_scroll_clamp {
                    return;
                }
                this.pending_timeline_scroll_clamp = false;
                let max_scroll = f32::from(this.timeline_h_scroll.max_offset().x).max(0.0);
                let current = (-f32::from(this.timeline_h_scroll.offset().x)).max(0.0);
                if current > max_scroll {
                    this.timeline_h_scroll
                        .set_offset(point(px(-max_scroll), px(0.0)));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn reset_task_link_draft(&mut self, cx: &mut Context<'_, Self>) {
        self.inspector_link_title_input
            .update(cx, |input, cx| input.set_value("", cx));
        self.inspector_link_url_input
            .update(cx, |input, cx| input.set_value("", cx));
        self.inspector_link_edit_index = None;
        self.inspector_link_url_manual = false;
        self.inspector_link_error = None;
        self.inspector_adding_link = false;
        self.inspector_link_custom_mode = false;
    }

    pub(crate) fn sync_inspector_inputs(&mut self, cx: &mut Context<'_, Self>) {
        let task_changed = self.selected_task_id != self.last_synced_task_id;
        let group_changed = self.selected_group_id != self.last_synced_group_id;
        let project_changed = self.selected_project_id != self.last_synced_project_id;
        if task_changed {
            self.last_synced_task_id = self.selected_task_id;
            self.reset_task_link_draft(cx);
            self.inspector_error = None;
            self.inspector_group_picker_open = false;
            self.inspector_desc_resized = false;
        }
        if group_changed {
            self.last_synced_group_id = self.selected_group_id;
        }
        if project_changed {
            self.last_synced_project_id = self.selected_project_id;
        }
        if let Some(project) = self.selected_project().cloned() {
            if project_changed {
                self.inspector_project_name_input
                    .update(cx, |input, cx| input.set_value(&project.name, cx));
                self.inspector_project_version_input
                    .update(cx, |input, cx| {
                        input.set_value(&project.current_version, cx);
                    });
                self.inspector_project_task_space_input
                    .update(cx, |input, cx| input.set_value(&project.task_space_url, cx));
            } else {
                set_input_if_changed_unfocused(
                    &self.inspector_project_name_input,
                    &project.name,
                    cx,
                );
                set_input_if_changed_unfocused(
                    &self.inspector_project_version_input,
                    &project.current_version,
                    cx,
                );
                set_input_if_changed_unfocused(
                    &self.inspector_project_task_space_input,
                    &project.task_space_url,
                    cx,
                );
            }
        }
        if let Some(group_id) = self.selected_group_id
            && let Some(group) = self.task_groups.iter().find(|group| group.id == group_id)
        {
            if group_changed {
                self.inspector_group_name_input
                    .update(cx, |input, cx| input.set_value(&group.name, cx));
            } else {
                set_input_if_changed_unfocused(&self.inspector_group_name_input, &group.name, cx);
            }
        }
        if let Some(task_id) = self.selected_task_id
            && let Some(task) = self.tasks.iter().find(|task| task.id == task_id)
        {
            if task_changed {
                self.inspector_task_title_input
                    .update(cx, |input, cx| input.set_value(&task.title, cx));
            } else {
                set_input_if_changed_unfocused(&self.inspector_task_title_input, &task.title, cx);
            }
        }
    }

    pub(crate) fn submit_task_title_from_inspector(&mut self, cx: &mut Context<'_, Self>) {
        let Some(task_id) = self.selected_task_id else {
            return;
        };
        let Some(task) = self.tasks.iter().find(|task| task.id == task_id).cloned() else {
            return;
        };
        let title = self
            .inspector_task_title_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if title.is_empty() {
            self.inspector_error = Some("任务名称不能为空".into());
            cx.notify();
            return;
        }
        if title == task.title {
            return;
        }
        self.inspector_error = None;
        self.queue_task_patch(
            task_id,
            TaskPatch {
                title: Some(title),
                ..TaskPatch::default()
            },
            "编辑任务",
            cx,
        );
    }

    // ── Markdown editor lifecycle ─────────────────────────────────────────────

    pub(crate) fn open_task_links_in_inspector(
        &mut self,
        task_id: TaskId,
        expand_add: bool,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.tasks.iter().any(|task| task.id == task_id) {
            return;
        }
        if !self.flush_inspector_drafts(cx) {
            return;
        }
        self.clear_all_popovers();
        self.selected_group_id = None;
        self.selected_task_id = Some(task_id);
        self.selected_task_ids = vec![task_id];
        self.inspector_tab = Some(InspectorTab::Task);
        self.sync_inspector_inputs(cx);
        self.persist_ui_state(cx);
        self.schedule_timeline_scroll_clamp(cx);
        if expand_add {
            self.inspector_adding_link = true;
            self.inspector_link_custom_mode = false;
            let handle = self.inspector_link_title_input.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
        cx.notify();
    }

    pub(crate) fn start_markdown_edit(
        &mut self,
        target: MarkdownTarget,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self
            .markdown_edit
            .as_ref()
            .is_some_and(|edit| edit.target == target)
        {
            if let Some(edit) = self.markdown_edit.as_ref() {
                let handle = edit.input.read(cx).focus_handle(cx);
                window.focus(&handle, cx);
            }
            return;
        }
        if self.markdown_edit.is_some() {
            self.commit_markdown_edit(cx);
        }
        self.clear_all_popovers();
        self.inspector_color_picker_open = false;
        self.inspector_group_picker_open = false;
        if self.inspector_adding_link || self.inspector_link_edit_index.is_some() {
            self.reset_task_link_draft(cx);
        }
        let content = match target {
            MarkdownTarget::Task(task_id) => self
                .tasks
                .iter()
                .find(|task| task.id == task_id)
                .map(|task| task.description.clone()),
            MarkdownTarget::Project(project_id) => self
                .projects
                .iter()
                .find(|project| project.id == project_id)
                .map(|project| project.description.clone()),
        };
        let Some(content) = content else {
            return;
        };
        let placeholder = match target {
            MarkdownTarget::Project(_) => "添加项目备注…",
            MarkdownTarget::Task(_) => "添加备注…",
        };
        let return_focus = self.focus_handle.clone();
        let input = cx.new(|cx| {
            let mut input = MultilineInput::new(placeholder, cx).with_return_focus(return_focus);
            input.set_value(content.clone(), cx);
            input
        });
        let focus_handle = input.read(cx).focus_handle(cx);
        let input_subscription = cx.subscribe_in(
            &input,
            window,
            move |this, _, event, window, cx| match event {
                MultilineInputEvent::Changed => cx.notify(),
                MultilineInputEvent::Submit => {
                    this.commit_markdown_edit(cx);
                    window.focus(&this.focus_handle, cx);
                }
                MultilineInputEvent::Cancel => {
                    this.cancel_markdown_edit(cx);
                    window.focus(&this.focus_handle, cx);
                }
            },
        );
        let blur_subscription = cx.on_blur(&focus_handle, window, move |this, _window, cx| {
            let should_commit = this
                .markdown_edit
                .as_ref()
                .is_some_and(|edit| edit.target == target && !edit.discarding);
            if should_commit {
                this.commit_markdown_edit(cx);
            }
        });
        window.focus(&focus_handle, cx);
        self.markdown_edit = Some(MarkdownEditState {
            target,
            input,
            discarding: false,
            _blur_subscription: blur_subscription,
            _input_subscription: input_subscription,
        });
        cx.notify();
    }

    pub(crate) fn commit_markdown_edit(&mut self, cx: &mut Context<'_, Self>) {
        let Some(edit) = self.markdown_edit.take() else {
            return;
        };
        if edit.discarding {
            cx.notify();
            return;
        }
        let value = edit.input.read(cx).value().to_string();
        match edit.target {
            MarkdownTarget::Task(task_id) => {
                let Some(task) = self.tasks.iter().find(|task| task.id == task_id).cloned() else {
                    cx.notify();
                    return;
                };
                if value != task.description {
                    self.queue_task_patch(
                        task_id,
                        TaskPatch {
                            description: Some(value),
                            ..TaskPatch::default()
                        },
                        "编辑描述",
                        cx,
                    );
                }
            }
            MarkdownTarget::Project(project_id) => {
                let Some(project) = self.projects.iter().find(|p| p.id == project_id).cloned()
                else {
                    cx.notify();
                    return;
                };
                if value != project.description {
                    let payload = UpdateProject {
                        name: project.name,
                        description: value,
                        color_hex: project.color_hex,
                        task_space_url: project.task_space_url,
                    };
                    self.persist_project_update(project_id, payload, cx);
                }
            }
        }
        cx.notify();
    }

    pub(crate) fn cancel_markdown_edit(&mut self, cx: &mut Context<'_, Self>) {
        if let Some(edit) = self.markdown_edit.as_mut() {
            edit.discarding = true;
        }
        self.markdown_edit = None;
        cx.notify();
    }

    // ── Project panel actions ─────────────────────────────────────────────────

    /// Reverts uncommitted project info inputs back to persisted values and clears validation errors.
    pub(crate) fn discard_inspector_project_draft(&mut self, cx: &mut Context<'_, Self>) {
        self.inspector_project_name_error = None;
        self.inspector_task_space_error = None;
        self.inspector_project_name_input
            .update(cx, |input, cx| input.set_error_highlight(false, cx));
        self.inspector_project_task_space_input
            .update(cx, |input, cx| input.set_error_highlight(false, cx));
        self.last_synced_project_id = None;
        self.sync_inspector_inputs(cx);
        cx.notify();
    }

    pub(crate) fn submit_project_info(&mut self, cx: &mut Context<'_, Self>) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let Some(project) = self.projects.iter().find(|p| p.id == project_id).cloned() else {
            return;
        };
        let name = self
            .inspector_project_name_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if name.is_empty() {
            self.inspector_project_name_error = Some("项目名称不能为空".into());
            self.inspector_project_name_input
                .update(cx, |input, cx| input.set_error_highlight(true, cx));
            self.inspector_task_space_error = None;
            self.inspector_project_task_space_input
                .update(cx, |input, cx| input.set_error_highlight(false, cx));
            cx.notify();
            return;
        }
        self.inspector_project_name_error = None;
        self.inspector_project_name_input
            .update(cx, |input, cx| input.set_error_highlight(false, cx));
        let task_space_url = self
            .inspector_project_task_space_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if !task_space_url.is_empty() && flux_core::validate_external_url(&task_space_url).is_err()
        {
            self.inspector_task_space_error = Some("请输入有效的 http:// 或 https:// 链接".into());
            self.inspector_project_task_space_input
                .update(cx, |input, cx| input.set_error_highlight(true, cx));
            cx.notify();
            return;
        }
        self.inspector_task_space_error = None;
        self.inspector_project_task_space_input
            .update(cx, |input, cx| input.set_error_highlight(false, cx));
        if name == project.name && task_space_url == project.task_space_url {
            return;
        }
        self.inspector_error = None;
        self.persist_project_update(
            project_id,
            UpdateProject {
                name,
                description: project.description,
                color_hex: project.color_hex,
                task_space_url,
            },
            cx,
        );
    }

    pub(crate) fn set_project_color_from_inspector(
        &mut self,
        color_hex: u32,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let Some(project) = self.projects.iter().find(|p| p.id == project_id).cloned() else {
            return;
        };
        if project.color_hex == color_hex {
            return;
        }
        self.persist_project_update(
            project_id,
            UpdateProject {
                name: project.name,
                description: project.description,
                color_hex,
                task_space_url: project.task_space_url,
            },
            cx,
        );
    }

    fn persist_project_update(
        &mut self,
        project_id: ProjectId,
        payload: UpdateProject,
        cx: &mut Context<'_, Self>,
    ) {
        let previous_snapshot = self.projects.iter().find(|p| p.id == project_id).cloned();
        if let Some(project) = self.projects.iter_mut().find(|p| p.id == project_id) {
            project.name.clone_from(&payload.name);
            project.description.clone_from(&payload.description);
            project.color_hex = payload.color_hex;
            project.task_space_url.clone_from(&payload.task_space_url);
            self.project_meta_version = self.project_meta_version.wrapping_add(1);
            self.bump_sidebar_version();
        }
        if self.project_update_in_flight {
            if let Some((_, existing_payload, _)) = self
                .pending_project_updates
                .iter_mut()
                .find(|(id, _, _)| *id == project_id)
            {
                // Preserve the original DB rollback snapshot captured before the first optimistic edit.
                *existing_payload = payload;
            } else {
                self.pending_project_updates
                    .push_back((project_id, payload, previous_snapshot));
            }
            cx.notify();
            return;
        }
        self.execute_project_update(project_id, payload, previous_snapshot, cx);
    }

    fn execute_project_update(
        &mut self,
        project_id: ProjectId,
        payload: UpdateProject,
        rollback_snapshot: Option<flux_core::Project>,
        cx: &mut Context<'_, Self>,
    ) {
        self.project_update_in_flight = true;
        let projects_epoch = self.next_projects_epoch();
        let project_repo = self.project_repo.clone();
        self.enqueue_workspace_write(
            None,
            move || {
                let updated = project_repo.update(project_id, &payload)?;
                let list = project_repo.list()?;
                Ok::<_, flux_storage::StorageError>((updated, list))
            },
            move |this, result, cx| {
                this.project_update_in_flight = false;
                match result {
                    Ok((_updated, list)) => {
                        if this.pending_project_updates.is_empty() {
                            if this.projects_epoch == projects_epoch {
                                this.projects = list;
                                this.project_meta_version =
                                    this.project_meta_version.wrapping_add(1);
                                this.bump_sidebar_version();
                                if this.selected_project_id == Some(project_id) {
                                    this.inspector_error = None;
                                    this.sync_inspector_inputs(cx);
                                    this.trigger_inspector_save_feedback(cx);
                                }
                            } else {
                                this.reload_projects_async(cx);
                            }
                        }
                    }
                    Err(err) => {
                        tracing::error!(error = %err, "failed to update project");
                        // If a newer queued update exists for this same project, propagate our
                        // true DB baseline rollback snapshot into it so it can still roll back cleanly.
                        let mut rolled_back = false;
                        if let Some((_, _, queued_rollback)) = this
                            .pending_project_updates
                            .iter_mut()
                            .find(|(id, _, _)| *id == project_id)
                        {
                            *queued_rollback = rollback_snapshot;
                        } else if let Some(snapshot) = rollback_snapshot
                            && let Some(project) =
                                this.projects.iter_mut().find(|p| p.id == project_id)
                        {
                            *project = snapshot;
                            this.project_meta_version = this.project_meta_version.wrapping_add(1);
                            this.bump_sidebar_version();
                            rolled_back = true;
                        }
                        if this.selected_project_id == Some(project_id) {
                            this.inspector_error = Some("更新项目失败，请重试".into());
                            if rolled_back {
                                this.sync_inspector_inputs(cx);
                            }
                        }
                    }
                }
                if let Some((next_id, next_payload, next_rollback)) =
                    this.pending_project_updates.pop_front()
                {
                    this.execute_project_update(next_id, next_payload, next_rollback, cx);
                }
            },
            cx,
        );
    }

    pub(crate) fn submit_new_member(&mut self, cx: &mut Context<'_, Self>) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let name = self
            .inspector_new_member_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if name.is_empty() {
            return;
        }
        let members_epoch = self.next_members_epoch();
        let switch_epoch = self.project_switch_epoch;
        let draft_token = self.member_draft_token;
        let project_repo = self.project_repo.clone();
        self.enqueue_workspace_write(
            Some(project_id),
            move || {
                project_repo.add_member(project_id, &name)?;
                project_repo.list_members(project_id)
            },
            move |this, result, cx| {
                if this.selected_project_id != Some(project_id)
                    || this.project_switch_epoch != switch_epoch
                {
                    return;
                }
                match result {
                    Ok(members) => {
                        if this.members_epoch == members_epoch {
                            this.project_members = members;
                        }
                        if this.member_draft_token == draft_token {
                            let input = this.inspector_new_member_input.clone();
                            input.update(cx, |input, cx| input.set_value("", cx));
                            this.inspector_adding_member = false;
                        }
                        this.inspector_error = None;
                        this.trigger_inspector_save_feedback(cx);
                    }
                    Err(err) => {
                        tracing::error!(error = %err, "failed to add project member");
                        this.inspector_error = Some("添加成员失败，请重试".into());
                    }
                }
            },
            cx,
        );
    }

    pub(crate) fn start_member_rename(
        &mut self,
        member: &ProjectMember,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let return_focus = self.focus_handle.clone();
        let input = cx.new(|cx| {
            let mut input = TextInput::new("成员姓名", cx).with_return_focus(return_focus);
            input.set_value(member.name.clone(), cx);
            input
        });
        let member_id = member.id;
        let subscription =
            cx.subscribe_in(
                &input,
                window,
                move |this, _, event, _window, cx| match event {
                    TextInputEvent::Submit | TextInputEvent::Blur => this.commit_member_rename(cx),
                    TextInputEvent::Cancel => this.cancel_member_rename(cx),
                    _ => {}
                },
            );
        let focus_handle = input.read(cx).focus_handle(cx);
        window.focus(&focus_handle, cx);
        self.inspector_member_rename = Some(MemberRenameState {
            member_id,
            input,
            _subscription: subscription,
        });
        cx.notify();
    }

    pub(crate) fn cancel_member_rename(&mut self, cx: &mut Context<'_, Self>) {
        self.inspector_member_rename = None;
        cx.notify();
    }

    pub(crate) fn commit_member_rename(&mut self, cx: &mut Context<'_, Self>) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let Some(new_name) = self
            .inspector_member_rename
            .as_ref()
            .map(|rename| rename.input.read(cx).value().trim().to_string())
        else {
            return;
        };
        if new_name.is_empty() {
            self.inspector_member_rename = None;
            self.inspector_error = Some("成员姓名不能为空".into());
            cx.notify();
            return;
        }
        let Some(rename) = self.inspector_member_rename.take() else {
            return;
        };
        let members_epoch = self.next_members_epoch();
        let switch_epoch = self.project_switch_epoch;
        let project_repo = self.project_repo.clone();
        self.enqueue_workspace_write(
            Some(project_id),
            move || {
                project_repo.rename_member(project_id, rename.member_id, &new_name)?;
                let members = project_repo.list_members(project_id)?;
                Ok::<_, flux_storage::StorageError>(members)
            },
            move |this, result, cx| {
                if this.selected_project_id == Some(project_id)
                    && this.project_switch_epoch == switch_epoch
                {
                    match result {
                        Ok(members) => {
                            if this.members_epoch == members_epoch {
                                this.project_members = members;
                            }
                            this.clear_undo_stack();
                            this.resync_tasks_preserving_view(project_id, cx);
                            this.inspector_error = None;
                            this.trigger_inspector_save_feedback(cx);
                        }
                        Err(err) => {
                            tracing::error!(error = %err, "failed to rename project member");
                            this.inspector_error = Some(err.to_string());
                        }
                    }
                }
            },
            cx,
        );
    }

    pub(crate) fn set_member_status(
        &mut self,
        member_id: i64,
        status: MemberStatus,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let members_epoch = self.next_members_epoch();
        let switch_epoch = self.project_switch_epoch;
        let project_repo = self.project_repo.clone();
        self.enqueue_workspace_write(
            Some(project_id),
            move || {
                project_repo.set_member_status(project_id, member_id, status)?;
                project_repo.list_members(project_id)
            },
            move |this, result, cx| {
                if this.selected_project_id == Some(project_id)
                    && this.project_switch_epoch == switch_epoch
                {
                    match result {
                        Ok(members) => {
                            if this.members_epoch == members_epoch {
                                this.project_members = members;
                            }
                            this.inspector_error = None;
                            this.trigger_inspector_save_feedback(cx);
                        }
                        Err(err) => {
                            tracing::error!(error = %err, "failed to update member status");
                            this.inspector_error = Some("更新成员状态失败，请重试".into());
                        }
                    }
                }
            },
            cx,
        );
    }

    pub(crate) fn commit_or_cancel_release_draft(&mut self, cx: &mut Context<'_, Self>) {
        if !self.inspector_adding_release {
            return;
        }
        let version = self
            .inspector_new_release_version_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if version.is_empty() {
            self.cancel_new_release_draft(cx);
        } else {
            self.submit_new_release(cx);
        }
    }

    pub(crate) fn commit_or_cancel_link_draft(&mut self, cx: &mut Context<'_, Self>) {
        if !self.inspector_adding_link && self.inspector_link_edit_index.is_none() {
            return;
        }
        let task_space_url = self.selected_project_task_space_url();
        let has_valid_space =
            !task_space_url.is_empty() && flux_core::validate_external_url(&task_space_url).is_ok();
        let single_line_mode = has_valid_space
            && !self.inspector_link_custom_mode
            && self.inspector_link_edit_index.is_none();
        let raw_title = self
            .inspector_link_title_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let raw_url = self
            .inspector_link_url_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if single_line_mode {
            if raw_title.is_empty() {
                self.reset_task_link_draft(cx);
            } else {
                self.submit_link_from_inspector(cx);
            }
        } else if raw_url.is_empty() {
            self.reset_task_link_draft(cx);
        } else {
            self.submit_link_from_inspector(cx);
        }
    }

    pub(crate) fn open_releases_drawer(
        &mut self,
        highlight_release_id: Option<ProjectReleaseId>,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.flush_inspector_drafts(cx) {
            return;
        }
        self.dismiss_inspector_transient_state(cx);
        self.reset_project_inspector_transient_state(cx);
        self.inspector_tab = Some(InspectorTab::Releases);
        self.inspector_highlighted_release_id = highlight_release_id;
        if let Some(target_id) = highlight_release_id {
            let mut shipped: Vec<&flux_core::ProjectRelease> = self
                .project_releases
                .iter()
                .filter(|r| r.released)
                .collect();
            shipped.sort_by(|a, b| {
                a.release_date
                    .is_none()
                    .cmp(&b.release_date.is_none())
                    .then_with(|| b.release_date.cmp(&a.release_date))
                    .then_with(|| b.id.cmp(&a.id))
            });
            if shipped
                .iter()
                .position(|r| r.id == target_id)
                .is_some_and(|idx| idx >= 5)
            {
                self.inspector_released_expanded = true;
            }
        }
        self.persist_ui_state(cx);
        self.schedule_timeline_scroll_clamp(cx);
        cx.notify();
    }

    pub(crate) fn cancel_new_release_draft(&mut self, cx: &mut Context<'_, Self>) {
        self.inspector_new_release_version_input
            .update(cx, |input, cx| input.set_value("", cx));
        self.inspector_new_release_notes_input
            .update(cx, |input, cx| input.set_value("", cx));
        self.inspector_new_release_date = None;
        self.inspector_adding_release = false;
        self.inspector_error = None;
        if self.active_date_picker().is_some_and(|picker| {
            matches!(picker.target, DatePickerTarget::ProjectReleaseDraft { .. })
        }) {
            self.set_active_date_picker(None);
        }
        cx.notify();
    }

    pub(crate) fn start_release_rename(
        &mut self,
        release_id: ProjectReleaseId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(release) = self
            .project_releases
            .iter()
            .find(|item| item.id == release_id)
            .cloned()
        else {
            return;
        };
        self.inspector_release_notes_edit = None;
        let return_focus = self.focus_handle.clone();
        let input = cx.new(|cx| {
            let mut input = TextInput::new("里程碑名称", cx).with_return_focus(return_focus);
            input.set_value(&release.version, cx);
            input.select_all_text(cx);
            input
        });
        let sub = cx.subscribe(&input, move |this, _, event, cx| match event {
            TextInputEvent::Submit | TextInputEvent::Blur => this.commit_release_rename(cx),
            TextInputEvent::Cancel => {
                this.inspector_release_rename = None;
                this.inspector_error = None;
                cx.notify();
            }
            _ => {}
        });
        let handle = input.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        self.inspector_release_rename = Some(ReleaseRenameState {
            release_id,
            input,
            _subscription: sub,
        });
        self.inspector_error = None;
        cx.notify();
    }

    pub(crate) fn commit_release_rename(&mut self, cx: &mut Context<'_, Self>) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let Some((release_id, new_version)) = self.inspector_release_rename.as_ref().map(|state| {
            (
                state.release_id,
                state.input.read(cx).value().trim().to_string(),
            )
        }) else {
            return;
        };
        let Some(release) = self
            .project_releases
            .iter()
            .find(|item| item.id == release_id)
            .cloned()
        else {
            self.inspector_release_rename = None;
            cx.notify();
            return;
        };
        if new_version.is_empty() {
            self.inspector_error = Some("里程碑名称不能为空".into());
            cx.notify();
            return;
        }
        if new_version == release.version {
            self.inspector_release_rename = None;
            self.inspector_error = None;
            cx.notify();
            return;
        }
        self.persist_release_update(
            project_id,
            release_id,
            &new_version,
            release.release_date,
            release.released,
            &release.notes,
            cx,
        );
    }

    pub(crate) fn start_release_notes_edit(
        &mut self,
        release_id: ProjectReleaseId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(release) = self
            .project_releases
            .iter()
            .find(|item| item.id == release_id)
            .cloned()
        else {
            return;
        };
        if self.inspector_release_rename.is_some() {
            self.commit_release_rename(cx);
        }
        self.inspector_release_rename = None;
        let return_focus = self.focus_handle.clone();
        let input = cx.new(|cx| {
            let mut input =
                TextInput::new("里程碑说明（可选）", cx).with_return_focus(return_focus);
            input.set_value(&release.notes, cx);
            input
        });
        let sub = cx.subscribe(&input, move |this, _, event, cx| match event {
            TextInputEvent::Submit | TextInputEvent::Blur => this.commit_release_notes_edit(cx),
            TextInputEvent::Cancel => {
                this.inspector_release_notes_edit = None;
                this.inspector_error = None;
                cx.notify();
            }
            _ => {}
        });
        let handle = input.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        self.inspector_release_notes_edit = Some(ReleaseNotesEditState {
            release_id,
            input,
            _subscription: sub,
        });
        self.inspector_error = None;
        cx.notify();
    }

    pub(crate) fn commit_release_notes_edit(&mut self, cx: &mut Context<'_, Self>) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let Some((release_id, new_notes)) =
            self.inspector_release_notes_edit.as_ref().map(|state| {
                (
                    state.release_id,
                    state.input.read(cx).value().trim().to_string(),
                )
            })
        else {
            return;
        };
        let Some(release) = self
            .project_releases
            .iter()
            .find(|item| item.id == release_id)
            .cloned()
        else {
            self.inspector_release_notes_edit = None;
            cx.notify();
            return;
        };
        if new_notes == release.notes {
            self.inspector_release_notes_edit = None;
            self.inspector_error = None;
            cx.notify();
            return;
        }
        self.persist_release_update(
            project_id,
            release_id,
            &release.version,
            release.release_date,
            release.released,
            &new_notes,
            cx,
        );
    }

    pub(crate) fn submit_new_release(&mut self, cx: &mut Context<'_, Self>) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let version = self
            .inspector_new_release_version_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if version.is_empty() {
            self.inspector_error = Some("里程碑名称不能为空".into());
            cx.notify();
            return;
        }
        let notes = self
            .inspector_new_release_notes_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let release_date = self.inspector_new_release_date;
        let expected_version = version.clone();
        let switch_epoch = self.project_switch_epoch;
        let project_repo = self.project_repo.clone();
        self.enqueue_workspace_write(
            Some(project_id),
            move || project_repo.create_release(project_id, &version, release_date, &notes),
            move |this, result, cx| match result {
                Ok(created) => {
                    if this.selected_project_id == Some(project_id)
                        && this.project_switch_epoch == switch_epoch
                    {
                        let current_draft = this
                            .inspector_new_release_version_input
                            .read(cx)
                            .value()
                            .trim()
                            .to_string();
                        if current_draft == expected_version {
                            let input = this.inspector_new_release_version_input.clone();
                            input.update(cx, |input, cx| input.set_value("", cx));
                            let notes_input = this.inspector_new_release_notes_input.clone();
                            notes_input.update(cx, |input, cx| input.set_value("", cx));
                            this.inspector_new_release_date = None;
                            this.inspector_adding_release = false;
                        }
                        this.inspector_highlighted_release_id = Some(created.id);
                        this.inspector_error = None;
                        this.trigger_inspector_save_feedback(cx);
                    }
                    this.refresh_project_releases_for(project_id, cx);
                }
                Err(err) => {
                    if this.selected_project_id == Some(project_id)
                        && this.project_switch_epoch == switch_epoch
                    {
                        this.inspector_error = Some(err.to_string());
                    }
                }
            },
            cx,
        );
    }

    pub(crate) fn start_release_link_add(
        &mut self,
        release_id: ProjectReleaseId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.open_release_link_editor(release_id, None, "", "", window, cx);
    }

    pub(crate) fn start_release_link_edit(
        &mut self,
        release_id: ProjectReleaseId,
        index: usize,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(link) = self
            .project_releases
            .iter()
            .find(|r| r.id == release_id)
            .and_then(|r| r.links.get(index))
            .cloned()
        else {
            return;
        };
        self.open_release_link_editor(release_id, Some(index), &link.title, &link.url, window, cx);
    }

    fn open_release_link_editor(
        &mut self,
        release_id: ProjectReleaseId,
        edit_index: Option<usize>,
        initial_title: &str,
        initial_url: &str,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let return_focus = self.focus_handle.clone();
        let title_owned = initial_title.to_string();
        let url_owned = initial_url.to_string();
        let title_input = cx.new(|cx| {
            let mut input =
                TextInput::new("标题（可选）", cx).with_return_focus(return_focus.clone());
            input.set_value(&title_owned, cx);
            input
        });
        let url_input = cx.new(|cx| {
            let mut input = TextInput::new("https://…", cx).with_return_focus(return_focus.clone());
            input.set_value(&url_owned, cx);
            input
        });
        let sub_title = cx.subscribe(&title_input, |this, _, event, cx| match event {
            TextInputEvent::Submit => this.submit_release_link_edit(cx),
            TextInputEvent::Cancel => this.cancel_release_link_edit(cx),
            _ => {}
        });
        let sub_url = cx.subscribe(&url_input, |this, _, event, cx| match event {
            TextInputEvent::Submit => this.submit_release_link_edit(cx),
            TextInputEvent::Cancel => this.cancel_release_link_edit(cx),
            _ => {}
        });
        let url_focus = url_input.read(cx).focus_handle(cx);
        self.inspector_release_link_edit = Some(crate::workspace::ReleaseLinkEditState {
            release_id,
            edit_index,
            title_input,
            url_input,
            error: None,
            _subscriptions: vec![sub_title, sub_url],
        });
        window.focus(&url_focus, cx);
        cx.notify();
    }

    pub(crate) fn cancel_release_link_edit(&mut self, cx: &mut Context<'_, Self>) {
        if self.inspector_release_link_edit.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn submit_release_link_edit(&mut self, cx: &mut Context<'_, Self>) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let Some(state) = self.inspector_release_link_edit.as_ref() else {
            return;
        };
        let release_id = state.release_id;
        let edit_index = state.edit_index;
        let title = state.title_input.read(cx).value().trim().to_string();
        let url = state.url_input.read(cx).value().trim().to_string();
        if let Err(err) = flux_core::validate_external_url(&url) {
            if let Some(state) = self.inspector_release_link_edit.as_mut() {
                state.error = Some(err.to_string());
            }
            cx.notify();
            return;
        }
        let Some(mut links) = self
            .project_releases
            .iter()
            .find(|r| r.id == release_id)
            .map(|r| r.links.clone())
        else {
            return;
        };
        let next_link = flux_core::TaskLink { title, url };
        if let Some(idx) = edit_index {
            if idx < links.len() {
                links[idx] = next_link;
            }
        } else {
            links.push(next_link);
        }
        self.inspector_release_link_edit = None;
        self.persist_release_links(project_id, release_id, links, cx);
    }

    pub(crate) fn delete_release_link(
        &mut self,
        release_id: ProjectReleaseId,
        index: usize,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let Some(mut links) = self
            .project_releases
            .iter()
            .find(|r| r.id == release_id)
            .map(|r| r.links.clone())
        else {
            return;
        };
        if index >= links.len() {
            return;
        }
        links.remove(index);
        if self
            .inspector_release_link_edit
            .as_ref()
            .is_some_and(|s| s.release_id == release_id)
        {
            self.inspector_release_link_edit = None;
        }
        self.persist_release_links(project_id, release_id, links, cx);
    }

    fn persist_release_links(
        &mut self,
        project_id: ProjectId,
        release_id: ProjectReleaseId,
        links: Vec<flux_core::TaskLink>,
        cx: &mut Context<'_, Self>,
    ) {
        let repo = self.project_repo.clone();
        let switch_epoch = self.project_switch_epoch;
        self.enqueue_workspace_write(
            Some(project_id),
            move || repo.update_release_links(project_id, release_id, &links),
            move |this, result, cx| match result {
                Ok(updated) => {
                    if this.selected_project_id == Some(project_id)
                        && this.project_switch_epoch == switch_epoch
                    {
                        if let Some(slot) = this
                            .project_releases
                            .iter_mut()
                            .find(|r| r.id == updated.id)
                        {
                            *slot = updated;
                        }
                        this.project_meta_version = this.project_meta_version.wrapping_add(1);
                        this.inspector_error = None;
                        this.trigger_inspector_save_feedback(cx);
                    }
                    this.refresh_project_releases_for(project_id, cx);
                }
                Err(err) => {
                    if this.selected_project_id == Some(project_id)
                        && this.project_switch_epoch == switch_epoch
                    {
                        this.inspector_error = Some(err.to_string());
                    }
                }
            },
            cx,
        );
    }

    pub(crate) fn update_project_release_date(
        &mut self,
        project_id: ProjectId,
        release_id: ProjectReleaseId,
        release_date: Option<CivilDate>,
        cx: &mut Context<'_, Self>,
    ) {
        if self.selected_project_id != Some(project_id) {
            return;
        }
        let Some(release) = self
            .project_releases
            .iter()
            .find(|item| item.id == release_id)
            .cloned()
        else {
            return;
        };
        self.persist_release_update(
            project_id,
            release_id,
            &release.version,
            release_date,
            release.released,
            &release.notes,
            cx,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn persist_release_update(
        &mut self,
        project_id: ProjectId,
        release_id: ProjectReleaseId,
        version: &str,
        release_date: Option<CivilDate>,
        released: bool,
        notes: &str,
        cx: &mut Context<'_, Self>,
    ) {
        let previous_date = self
            .project_releases
            .iter()
            .find(|item| item.id == release_id)
            .and_then(|item| item.release_date);
        let project_repo = self.project_repo.clone();
        let switch_epoch = self.project_switch_epoch;
        let version = version.to_string();
        let notes = notes.to_string();
        self.enqueue_workspace_write(
            Some(project_id),
            move || {
                project_repo.update_release(
                    project_id,
                    release_id,
                    &version,
                    release_date,
                    released,
                    &notes,
                )
            },
            move |this, result, cx| match result {
                Ok(updated) => {
                    if this.selected_project_id == Some(project_id)
                        && this.project_switch_epoch == switch_epoch
                    {
                        if this
                            .inspector_release_rename
                            .as_ref()
                            .is_some_and(|state| state.release_id == release_id)
                        {
                            this.inspector_release_rename = None;
                        }
                        if this
                            .inspector_release_notes_edit
                            .as_ref()
                            .is_some_and(|state| state.release_id == release_id)
                        {
                            this.inspector_release_notes_edit = None;
                        }
                        this.inspector_error = None;
                        this.trigger_inspector_save_feedback(cx);
                        if previous_date != updated.release_date
                            && let Some(date) = updated.release_date
                            && !this.is_date_visible_in_timeline(date)
                        {
                            this.status_message = Some(format!(
                                "已将 {} 调整至 {}月{}日",
                                updated.version,
                                date.month(),
                                date.day()
                            ));
                        }
                    }
                    this.refresh_project_releases_for(project_id, cx);
                }
                Err(err) => {
                    if this.selected_project_id == Some(project_id)
                        && this.project_switch_epoch == switch_epoch
                    {
                        this.inspector_error = Some(err.to_string());
                    }
                }
            },
            cx,
        );
    }

    pub(crate) fn request_delete_project_release(
        &mut self,
        release_id: ProjectReleaseId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let Some(release) = self
            .project_releases
            .iter()
            .find(|item| item.id == release_id)
            .cloned()
        else {
            return;
        };
        let bound_count = self
            .tasks
            .iter()
            .filter(|task| task.release_id == Some(release_id))
            .count();
        let message = if bound_count == 0 {
            format!("确定删除里程碑「{}」？", release.version)
        } else {
            format!(
                "该里程碑当前关联了 {bound_count} 个任务。删除里程碑不会删除这些任务，它们将转为「未关联里程碑」状态。"
            )
        };
        self.clear_all_popovers();
        self.open_confirm_dialog(
            ConfirmDialog {
                title: format!("删除里程碑 {}", release.version),
                message,
                confirm_label: "删除里程碑".into(),
                destructive: true,
                action: ConfirmAction::DeleteRelease {
                    project_id,
                    release_id,
                },
            },
            window,
            cx,
        );
    }

    pub(crate) fn delete_project_release(
        &mut self,
        project_id: ProjectId,
        release_id: ProjectReleaseId,
        cx: &mut Context<'_, Self>,
    ) {
        let project_repo = self.project_repo.clone();
        let switch_epoch = self.project_switch_epoch;
        self.enqueue_workspace_write(
            Some(project_id),
            move || project_repo.delete_release(project_id, release_id),
            move |this, result, cx| match result {
                Ok(()) => {
                    if this.selected_project_id != Some(project_id)
                        || this.project_switch_epoch != switch_epoch
                    {
                        this.refresh_project_releases_for(project_id, cx);
                        return;
                    }
                    if this.active_date_picker().is_some_and(|picker| {
                        picker.target
                            == DatePickerTarget::ProjectRelease {
                                project_id,
                                release_id,
                            }
                    }) {
                        this.set_active_date_picker(None);
                    }
                    if this
                        .inspector_release_rename
                        .as_ref()
                        .is_some_and(|s| s.release_id == release_id)
                    {
                        this.inspector_release_rename = None;
                    }
                    if this
                        .inspector_release_notes_edit
                        .as_ref()
                        .is_some_and(|s| s.release_id == release_id)
                    {
                        this.inspector_release_notes_edit = None;
                    }
                    if this
                        .timeline_release_editor
                        .as_ref()
                        .is_some_and(|e| e.editing_release_id == Some(release_id))
                    {
                        this.timeline_release_editor = None;
                    }
                    if this.inspector_highlighted_release_id == Some(release_id) {
                        this.inspector_highlighted_release_id = None;
                    }
                    if this
                        .publish_release_dialog
                        .as_ref()
                        .is_some_and(|d| d.release_id == release_id)
                    {
                        this.publish_release_dialog = None;
                    }
                    if this.filter_release
                        == Some(crate::workspace::ReleaseFilter::Release(release_id))
                    {
                        this.filter_release = None;
                        this.bump_filter_version();
                    }
                    let mut changed = false;
                    for task in &mut this.tasks {
                        if task.release_id == Some(release_id) {
                            task.release_id = None;
                            changed = true;
                        }
                    }
                    if changed {
                        this.bump_tasks_version();
                    }
                    this.inspector_error = None;
                    this.trigger_inspector_save_feedback(cx);
                    this.refresh_project_releases_for(project_id, cx);
                }
                Err(err) => {
                    if this.selected_project_id == Some(project_id)
                        && this.project_switch_epoch == switch_epoch
                    {
                        this.inspector_error = Some(err.to_string());
                    }
                }
            },
            cx,
        );
    }

    // ── Task panel actions ────────────────────────────────────────────────────

    pub(crate) fn submit_group_rename_from_inspector(&mut self, cx: &mut Context<'_, Self>) {
        let Some(group_id) = self.selected_group_id else {
            return;
        };
        let new_name = self
            .inspector_group_name_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        self.rename_group_guarded(group_id, new_name, cx);
    }

    #[allow(clippy::too_many_lines)]
    pub(crate) fn submit_link_from_inspector(&mut self, cx: &mut Context<'_, Self>) {
        let Some(task_id) = self.selected_task_id else {
            return;
        };
        let Some(task) = self.tasks.iter().find(|task| task.id == task_id).cloned() else {
            return;
        };
        if task.links_raw_corrupted.is_some() {
            self.inspector_link_error = Some("关联链接数据损坏，已锁定为只读".into());
            cx.notify();
            return;
        }
        let task_space_url = self.selected_project_task_space_url();
        let has_valid_space =
            !task_space_url.is_empty() && flux_core::validate_external_url(&task_space_url).is_ok();
        let single_line_mode = has_valid_space
            && !self.inspector_link_custom_mode
            && self.inspector_link_edit_index.is_none();

        let (title, url) = if single_line_mode {
            let raw = self
                .inspector_link_title_input
                .read(cx)
                .value()
                .trim()
                .to_string();
            if raw.is_empty() {
                self.inspector_link_error = Some("请输入单号或链接".into());
                cx.notify();
                return;
            }
            let lower = raw.to_ascii_lowercase();
            if lower.starts_with("http://") || lower.starts_with("https://") {
                match flux_core::validate_external_url(&raw) {
                    Ok(valid_url) => (flux_core::derive_link_title(&valid_url), valid_url),
                    Err(err) => {
                        self.inspector_link_error = Some(err.to_string());
                        cx.notify();
                        return;
                    }
                }
            } else {
                let composed = compose_task_space_url(&task_space_url, &raw);
                match flux_core::validate_external_url(&composed) {
                    Ok(valid_url) => (raw, valid_url),
                    Err(err) => {
                        self.inspector_link_error = Some(err.to_string());
                        cx.notify();
                        return;
                    }
                }
            }
        } else {
            let raw_title = self
                .inspector_link_title_input
                .read(cx)
                .value()
                .trim()
                .to_string();
            let raw_url = self.inspector_link_url_input.read(cx).value().to_string();
            let valid_url = match flux_core::validate_external_url(&raw_url) {
                Ok(url) => url,
                Err(err) => {
                    self.inspector_link_error = Some(err.to_string());
                    cx.notify();
                    return;
                }
            };
            let title = if raw_title.is_empty() {
                flux_core::derive_link_title(&valid_url)
            } else {
                raw_title
            };
            (title, valid_url)
        };

        let mut links = task.links;
        let link = flux_core::TaskLink { title, url };
        if let Some(index) = self.inspector_link_edit_index {
            if index >= links.len() {
                self.inspector_link_error = Some("要编辑的单据不存在".into());
                cx.notify();
                return;
            }
            links[index] = link;
        } else {
            if links.len() >= flux_core::MAX_TASK_LINKS {
                self.inspector_link_error = Some(format!(
                    "单个任务最多关联 {} 条单据",
                    flux_core::MAX_TASK_LINKS
                ));
                cx.notify();
                return;
            }
            links.push(link);
        }
        if self.queue_task_patch(
            task_id,
            TaskPatch {
                links: Some(links),
                ..TaskPatch::default()
            },
            "编辑关联链接",
            cx,
        ) {
            self.reset_task_link_draft(cx);
        }
    }

    pub(crate) fn start_task_link_edit(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(task_id) = self.selected_task_id else {
            return;
        };
        let Some(link) = self
            .tasks
            .iter()
            .find(|task| task.id == task_id)
            .and_then(|task| task.links.get(index))
            .cloned()
        else {
            return;
        };
        let base = self.selected_project_task_space_url();
        let expected = compose_task_space_url(&base, &link.title);
        self.inspector_link_url_manual = link.url != expected;
        self.inspector_link_title_input
            .update(cx, |input, cx| input.set_value(link.title, cx));
        self.inspector_link_url_input
            .update(cx, |input, cx| input.set_value(link.url, cx));
        self.inspector_link_edit_index = Some(index);
        self.inspector_adding_link = true;
        self.inspector_link_custom_mode = true;
        self.inspector_link_error = None;
        let focus = self.inspector_link_title_input.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    pub(crate) fn cancel_task_link_edit(&mut self, cx: &mut Context<'_, Self>) {
        self.reset_task_link_draft(cx);
        cx.notify();
    }

    fn selected_project_task_space_url(&self) -> String {
        self.selected_project()
            .map_or_else(String::new, |project| project.task_space_url.clone())
    }

    /// 当用户输入单据名称/单号且未手动改写过 URL 时，自动按项目任务空间拼接 URL。
    pub(crate) fn sync_link_url_from_title(&mut self, cx: &mut Context<'_, Self>) {
        if self.inspector_link_url_manual {
            return;
        }
        let ticket = self.inspector_link_title_input.read(cx).value().to_string();
        let expected = compose_task_space_url(&self.selected_project_task_space_url(), &ticket);
        if self.inspector_link_url_input.read(cx).value() != expected {
            self.inspector_link_url_input
                .update(cx, |input, cx| input.set_value(expected, cx));
        }
    }

    /// 记录用户是否手动覆盖了自动拼接的 URL；清空 URL 时恢复自动模式。
    pub(crate) fn note_link_url_edited(&mut self, cx: &mut Context<'_, Self>) {
        let ticket = self.inspector_link_title_input.read(cx).value().to_string();
        let expected = compose_task_space_url(&self.selected_project_task_space_url(), &ticket);
        let current = self.inspector_link_url_input.read(cx).value().to_string();
        self.inspector_link_url_manual = !current.is_empty() && current != expected;
    }

    pub(crate) fn delete_task_link(&mut self, index: usize, cx: &mut Context<'_, Self>) {
        let Some(task_id) = self.selected_task_id else {
            return;
        };
        let Some(task) = self.tasks.iter().find(|task| task.id == task_id).cloned() else {
            return;
        };
        if index >= task.links.len() {
            return;
        }
        let mut links = task.links;
        links.remove(index);
        if self.inspector_link_edit_index == Some(index) {
            self.cancel_task_link_edit(cx);
        } else if let Some(edit_idx) = self.inspector_link_edit_index
            && edit_idx > index
        {
            self.inspector_link_edit_index = Some(edit_idx - 1);
        }
        self.queue_task_patch(
            task_id,
            TaskPatch {
                links: Some(links),
                ..TaskPatch::default()
            },
            "删除关联链接",
            cx,
        );
    }

    pub(crate) fn move_task_to_group(
        &mut self,
        task_id: TaskId,
        group_id: Option<flux_core::TaskGroupId>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(task) = self.tasks.iter().find(|task| task.id == task_id).cloned() else {
            return;
        };
        if task.group_id == group_id {
            return;
        }
        match group_id {
            Some(group_id) => {
                let target = self
                    .tasks
                    .iter()
                    .rev()
                    .find(|candidate| {
                        candidate.group_id == Some(group_id) && candidate.id != task_id
                    })
                    .map(|candidate| candidate.id);
                if let Some(target_id) = target {
                    self.selected_task_ids = vec![task_id];
                    self.selected_task_id = Some(task_id);
                    self.move_tasks_to_target(&[task_id], target_id, true, cx);
                }
            }
            None => {
                self.remove_task_from_group(task_id, cx);
            }
        }
    }

    pub(crate) fn move_selected_tasks_to_group(
        &mut self,
        group_id: Option<flux_core::TaskGroupId>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(group_id) = group_id else {
            self.remove_selected_tasks_from_group(cx);
            return;
        };
        let ids: Vec<TaskId> = self
            .selected_task_ids
            .iter()
            .copied()
            .filter(|id| {
                self.tasks
                    .iter()
                    .find(|task| task.id == *id)
                    .is_some_and(|task| task.group_id != Some(group_id))
            })
            .collect();
        if ids.is_empty() {
            return;
        }
        let Some(target_id) = self
            .tasks
            .iter()
            .rev()
            .find(|task| task.group_id == Some(group_id) && !ids.contains(&task.id))
            .map(|task| task.id)
        else {
            return;
        };
        self.move_tasks_to_target(&ids, target_id, true, cx);
    }

    pub(crate) fn submit_batch_assignee_add(&mut self, cx: &mut Context<'_, Self>) {
        let ids = self.selected_task_ids.clone();
        if ids.is_empty() {
            return;
        }
        let raw = self
            .inspector_batch_assignee_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let additions = flux_core::parse_assignees(&raw);
        if additions.is_empty() {
            return;
        }
        let before = self.slices_for_tasks(&ids);
        let after: Vec<TaskFieldSlice> = before
            .iter()
            .cloned()
            .map(|mut slice| {
                let mut assignees = slice.assignees;
                for name in &additions {
                    if !assignees
                        .iter()
                        .any(|existing| flux_core::member_name_eq(existing, name))
                    {
                        assignees.push(name.clone());
                    }
                }
                slice.assignees = normalize_assignees(&assignees);
                slice
            })
            .collect();
        if self.apply_batch_slices(before, after, "批量追加负责人", cx) {
            self.inspector_batch_assignee_input
                .update(cx, |input, cx| input.set_value("", cx));
        }
    }

    pub(crate) fn batch_remove_common_assignee(&mut self, name: &str, cx: &mut Context<'_, Self>) {
        let ids = self.selected_task_ids.clone();
        if ids.is_empty() {
            return;
        }
        let before = self.slices_for_tasks(&ids);
        let after: Vec<TaskFieldSlice> = before
            .iter()
            .cloned()
            .map(|mut slice| {
                slice
                    .assignees
                    .retain(|existing| !flux_core::member_name_eq(existing, name));
                slice
            })
            .collect();
        let _ = self.apply_batch_slices(before, after, "批量移除负责人", cx);
    }

    pub(crate) fn batch_set_priority(
        &mut self,
        priority: TaskPriority,
        cx: &mut Context<'_, Self>,
    ) {
        let ids = self.selected_task_ids.clone();
        if ids.is_empty() {
            return;
        }
        let before = self.slices_for_tasks(&ids);
        let after: Vec<TaskFieldSlice> = before
            .iter()
            .cloned()
            .map(|mut slice| {
                slice.priority = priority;
                slice
            })
            .collect();
        self.apply_batch_slices(before, after, "批量修改优先级", cx);
    }

    pub(crate) fn submit_batch_shift(&mut self, cx: &mut Context<'_, Self>) {
        let raw = self
            .inspector_batch_shift_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let Ok(delta) = raw.parse::<i64>() else {
            self.inspector_error = Some("请输入整数天数".into());
            cx.notify();
            return;
        };
        if !(-365..=365).contains(&delta) {
            self.inspector_error = Some("平移天数需在 -365 至 365 之间".into());
            cx.notify();
            return;
        }
        let ids = if let Some(group_id) = self.selected_group_id {
            self.tasks
                .iter()
                .filter(|task| task.group_id == Some(group_id))
                .map(|task| task.id)
                .collect()
        } else {
            self.selected_task_ids.clone()
        };
        if ids.is_empty() || delta == 0 {
            return;
        }
        if self.shift_tasks_schedule(&ids, delta, self.inspector_shift_workdays, cx) {
            self.inspector_error = None;
            self.inspector_batch_shift_input
                .update(cx, |input, cx| input.set_value("", cx));
        }
    }

    pub(crate) fn shift_group_schedule(
        &mut self,
        group_id: flux_core::TaskGroupId,
        delta: i64,
        workdays: bool,
        cx: &mut Context<'_, Self>,
    ) {
        let ids: Vec<TaskId> = self
            .tasks
            .iter()
            .filter(|task| task.group_id == Some(group_id))
            .map(|task| task.id)
            .collect();
        if ids.is_empty() || delta == 0 {
            return;
        }
        let _ = self.shift_tasks_schedule(&ids, delta, workdays, cx);
    }

    pub(crate) fn shift_tasks_schedule(
        &mut self,
        ids: &[TaskId],
        delta: i64,
        workdays: bool,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let active_ids: Vec<TaskId> = ids
            .iter()
            .copied()
            .filter(|id| {
                self.tasks
                    .iter()
                    .find(|task| task.id == *id)
                    .is_some_and(|task| {
                        task.status != flux_core::TaskStatus::Done && task.is_scheduled()
                    })
            })
            .collect();
        if active_ids.is_empty() {
            return false;
        }
        let before = self.slices_for_tasks(&active_ids);
        let mut after = Vec::with_capacity(before.len());
        for slice in &before {
            let Some(task) = self.tasks.iter().find(|task| task.id == slice.task_id) else {
                continue;
            };
            let Some((cur_start, cur_end)) = task.scheduled_dates() else {
                continue;
            };
            let scope = WorkScope::task(task.project_id, task.id);
            let mut next = slice.clone();
            let (new_start, new_end) = if workdays {
                let duration = self
                    .calendar
                    .workdays_inclusive(cur_start, cur_end.max(cur_start), scope)
                    .max(1);
                let new_start = self.calendar.shift_workdays(cur_start, delta, scope);
                let new_end = self
                    .calendar
                    .shift_workdays(new_start, duration.saturating_sub(1), scope)
                    .max(new_start);
                (new_start, new_end)
            } else {
                let new_start = cur_start.add_days(delta);
                let new_end = cur_end.add_days(delta).max(new_start);
                (new_start, new_end)
            };
            next.schedule = flux_core::TaskSchedule::Scheduled {
                start_date: new_start,
                end_date: new_end,
            };
            next.stage_planned_ends = task
                .stages
                .iter()
                .filter(|stage| !stage.skipped)
                .map(|stage| {
                    if stage.completed_at.is_some() {
                        (stage.id, stage.planned_end)
                    } else {
                        let shifted = stage.planned_end.map(|date| {
                            if workdays {
                                self.calendar.shift_workdays(date, delta, scope)
                            } else {
                                date.add_days(delta)
                            }
                        });
                        let clamped = shifted.map(|date| {
                            let floor = stage
                                .started_date()
                                .map_or(new_start, |started| started.max(new_start));
                            date.clamp(floor, new_end.max(floor))
                        });
                        (stage.id, clamped)
                    }
                })
                .collect();
            after.push(next);
        }
        self.apply_batch_slices(before, after, "平移排期", cx)
    }

    pub(crate) fn slices_for_tasks(&self, ids: &[TaskId]) -> Vec<TaskFieldSlice> {
        ids.iter()
            .filter_map(|id| self.tasks.iter().find(|task| task.id == *id))
            .map(TaskFieldSlice::from_task)
            .collect()
    }

    fn apply_batch_slices(
        &mut self,
        before: Vec<TaskFieldSlice>,
        after: Vec<TaskFieldSlice>,
        label: &'static str,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let Some(project_id) = self.selected_project_id else {
            return false;
        };
        if before.is_empty() || before == after {
            return false;
        }
        if after
            .iter()
            .any(|slice| self.deleting_task_ids.contains(&slice.task_id))
        {
            return false;
        }
        let _ = self.next_tasks_epoch();
        self.apply_field_slices_locally(&after, cx);
        self.task_write_queue
            .push_back(crate::workspace::TaskWriteOp::BatchFields {
                project_id,
                before,
                after,
                undo_label: label,
            });
        self.status_message = None;
        self.pump_write_queue(cx);
        cx.notify();
        true
    }

    pub(crate) fn apply_field_slices_locally(
        &mut self,
        slices: &[TaskFieldSlice],
        _cx: &mut Context<'_, Self>,
    ) {
        for slice in slices {
            if let Some(task) = self.tasks.iter_mut().find(|task| task.id == slice.task_id) {
                task.priority = slice.priority;
                task.assignees.clone_from(&slice.assignees);
                task.schedule = slice.schedule;
                task.release_id = slice.release_id;
                for (stage_id, planned_end) in &slice.stage_planned_ends {
                    if let Some(stage) = task.stages.iter_mut().find(|stage| stage.id == *stage_id)
                    {
                        stage.planned_end = *planned_end;
                    }
                }
            }
        }
        self.bump_tasks_version();
        self.adapt_timeline_window();
        if let Some(project_id) = self.selected_project_id {
            self.project_summaries
                .insert(project_id, crate::workspace::summarize_tasks(&self.tasks));
        }
        self.bump_sidebar_version();
    }
}

fn set_input_if_changed_unfocused(
    input: &Entity<TextInput>,
    value: &str,
    cx: &mut Context<'_, WorkspaceView>,
) {
    let state = input.read(cx);
    if !state.is_focused_cached() && state.value() != value {
        input.update(cx, |input, cx| input.set_value(value, cx));
    }
}

/// Picks the initial top row index for the project releases list: the most
/// recent past (or today's) release (`release_date <= today`), falling back to
/// `0` when all planned releases are in the future or undated.
pub(crate) fn release_list_anchor_index(
    releases: &[flux_core::ProjectRelease],
    today: flux_core::CivilDate,
) -> usize {
    releases
        .iter()
        .enumerate()
        .filter_map(|(idx, release)| {
            release
                .release_date
                .filter(|&date| date <= today)
                .map(|date| (idx, date))
        })
        .max_by_key(|&(idx, date)| (date, idx))
        .map_or(0, |(idx, _)| idx)
}

#[cfg(test)]
mod tests {
    use super::{
        NOTES_HARD_MAX_H, NOTES_HARD_MIN_H, compose_task_space_url, compute_notes_height_bounds,
        release_list_anchor_index,
    };

    #[test]
    fn notes_height_bounds_fill_viewport_and_clamp_safely() {
        // Plenty of room: fit_h = 700 - 460 = 240, max_h stays open up to NOTES_HARD_MAX_H.
        let (min_h, max_h) = compute_notes_height_bounds(700.0, 460.0);
        assert!((min_h - 240.0).abs() < f32::EPSILON);
        assert!((max_h - NOTES_HARD_MAX_H).abs() < f32::EPSILON);

        // Small viewport where other sections already exceed viewport: falls back to hard min 88px.
        let (min_small, max_small) = compute_notes_height_bounds(360.0, 500.0);
        assert!((min_small - NOTES_HARD_MIN_H).abs() < f32::EPSILON);
        assert!((max_small - NOTES_HARD_MAX_H).abs() < f32::EPSILON);

        // Huge viewport clamps min_h at hard max.
        let (min_huge, max_huge) = compute_notes_height_bounds(2400.0, 200.0);
        assert!((min_huge - NOTES_HARD_MAX_H).abs() < f32::EPSILON);
        assert!((max_huge - NOTES_HARD_MAX_H).abs() < f32::EPSILON);
    }

    #[test]
    fn composes_task_space_url_without_duplicate_slashes() {
        assert_eq!(
            compose_task_space_url("https://jira.example.com/browse/", " PROJ-123 "),
            "https://jira.example.com/browse/PROJ-123"
        );
        assert_eq!(
            compose_task_space_url("https://jira.example.com/browse", "/PROJ-123"),
            "https://jira.example.com/browse/PROJ-123"
        );
        assert_eq!(compose_task_space_url("", "PROJ-123"), "");
        assert_eq!(compose_task_space_url("https://jira.example.com", "  "), "");
    }

    #[test]
    fn release_list_anchors_at_latest_past_or_today_release()
    -> Result<(), Box<dyn std::error::Error>> {
        let today = flux_core::CivilDate::new(2026, 12, 18).ok_or("valid date")?;
        let make = |id: i64, ver: &str, date: Option<(i32, u8, u8)>| flux_core::ProjectRelease {
            id: flux_core::ProjectReleaseId(id),
            project_id: flux_core::ProjectId(1),
            version: ver.into(),
            release_date: date.and_then(|(y, m, d)| flux_core::CivilDate::new(y, m, d)),
            released: false,
            notes: String::new(),
            links: Vec::new(),
            links_raw_corrupted: None,
        };
        let releases = vec![
            make(1, "1.0.0", Some((2026, 10, 1))),
            make(2, "1.1.0", Some((2026, 11, 15))),
            make(3, "1.2.0", Some((2026, 12, 10))),
            make(4, "1.3.0", Some((2026, 12, 25))),
            make(5, "1.4.0", None),
        ];
        assert_eq!(release_list_anchor_index(&releases, today), 2);

        let future_only = vec![
            make(4, "1.3.0", Some((2026, 12, 25))),
            make(5, "1.4.0", None),
        ];
        assert_eq!(release_list_anchor_index(&future_only, today), 0);
        Ok(())
    }
}
