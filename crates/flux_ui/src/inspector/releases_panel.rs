use std::sync::Arc;

use flux_core::{CivilDate, ProjectRelease, TaskStatus, upcoming_release};
use gpui::{
    Context, Div, Focusable, FontFeatures, FontWeight, MouseButton, SharedString, div, prelude::*,
    px,
};

use crate::Theme;
use crate::workspace::WorkspaceView;

use super::{render_inspector_close_button, render_save_feedback};

fn tabular_nums() -> FontFeatures {
    static TNUM: std::sync::LazyLock<FontFeatures> =
        std::sync::LazyLock::new(|| FontFeatures(Arc::new(vec![("tnum".to_string(), 1)])));
    TNUM.clone()
}

/// Renders the dedicated "版本管理" inspector drawer (`InspectorTab::Releases`).
#[allow(clippy::too_many_lines)]
pub(crate) fn render_releases_panel(
    view: &WorkspaceView,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> (Div, Option<Div>, bool) {
    let Some(_project) = view.selected_project() else {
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
                        .child("选择项目查看里程碑"),
                ),
            None,
            false,
        );
    };

    let today = CivilDate::today();
    let releases = &view.project_releases;
    let next_release_id = upcoming_release(releases, today).map(|r| r.id);
    let search_query = view
        .inspector_release_search_input
        .read(cx)
        .value()
        .trim()
        .to_lowercase();
    let is_searching = !search_query.is_empty();
    let matches_search = |r: &&ProjectRelease| -> bool {
        if !is_searching {
            return true;
        }
        r.version.to_lowercase().contains(&search_query)
            || r.notes.to_lowercase().contains(&search_query)
    };

    let mut upcoming: Vec<&ProjectRelease> = releases
        .iter()
        .filter(|r| !r.released)
        .filter(matches_search)
        .collect();
    upcoming.sort_by_key(|r| {
        let bucket = match r.release_date {
            Some(d) if d >= today => 0_u8,
            Some(_) => 1_u8,
            None => 2_u8,
        };
        (bucket, r.release_date, r.id)
    });

    let mut shipped: Vec<&ProjectRelease> = releases
        .iter()
        .filter(|r| r.released)
        .filter(matches_search)
        .collect();
    shipped.sort_by(|a, b| {
        a.release_date
            .is_none()
            .cmp(&b.release_date.is_none())
            .then_with(|| b.release_date.cmp(&a.release_date))
            .then_with(|| b.id.cmp(&a.id))
    });

    let adding = view.inspector_adding_release;
    let draft_date_label: SharedString = view
        .inspector_new_release_date
        .map_or_else(|| "选择日期".into(), |d| d.format_iso().into());

    // Top bar: title + total badge + "+ 新建版本" + close button.
    let header = div()
        .w_full()
        .pb_3()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .child(
                    div()
                        .text_size(theme.font_px(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_primary)
                        .child("里程碑"),
                )
                .child(
                    div()
                        .h(px(18.0))
                        .px_1p5()
                        .rounded(px(9.0))
                        .bg(theme.surface)
                        .border_1()
                        .border_color(theme.grid_line)
                        .flex()
                        .items_center()
                        .text_size(theme.font_px(10.5))
                        .font_features(tabular_nums())
                        .text_color(theme.text_muted)
                        .child(releases.len().to_string()),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .child(
                    div()
                        .id("releases-panel-add-btn")
                        .h(px(24.0))
                        .px_2()
                        .rounded(px(6.0))
                        .bg(theme.accent.opacity(0.12))
                        .border_1()
                        .border_color(theme.accent.opacity(0.28))
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .text_size(theme.font_px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.accent_text)
                        .hover(move |s| s.bg(theme.accent.opacity(0.20)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _event, window, cx| {
                                cx.stop_propagation();
                                if this.inspector_adding_release {
                                    this.cancel_new_release_draft(cx);
                                } else {
                                    if !this.flush_inspector_drafts(cx) {
                                        return;
                                    }
                                    this.dismiss_inspector_transient_state(cx);
                                    this.inspector_adding_release = true;
                                    this.inspector_error = None;
                                    let handle = this
                                        .inspector_new_release_version_input
                                        .read(cx)
                                        .focus_handle(cx);
                                    window.focus(&handle, cx);
                                    cx.notify();
                                }
                            }),
                        )
                        .child("+ 新建里程碑"),
                )
                .child(render_inspector_close_button(theme, cx)),
        );

    let mut panel = div().flex().flex_col().w_full().gap_2().child(header);

    if adding {
        panel = panel.child(
            div()
                .w_full()
                .p_2()
                .rounded(px(8.0))
                .bg(theme.surface)
                .border_1()
                .border_color(theme.accent.opacity(0.35))
                .flex()
                .flex_col()
                .gap_1p5()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_this, _event, _window, cx| {
                        cx.stop_propagation();
                    }),
                )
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
                                .child(view.inspector_new_release_version_input.clone()),
                        )
                        .child(
                            div()
                                .id("inspector-new-release-date")
                                .h(px(28.0))
                                .px_2()
                                .rounded(px(6.0))
                                .bg(theme.surface_elevated)
                                .border_1()
                                .border_color(theme.grid_line)
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .text_size(theme.font_px(11.5))
                                .font_features(tabular_nums())
                                .text_color(if view.inspector_new_release_date.is_some() {
                                    theme.text_primary
                                } else {
                                    theme.text_muted
                                })
                                .hover(move |s| s.bg(theme.surface_hover))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(
                                        |this, event: &gpui::MouseDownEvent, _window, cx| {
                                            cx.stop_propagation();
                                            let pos = gpui::point(
                                                event.position.x - px(180.0),
                                                event.position.y + px(14.0),
                                            );
                                            this.open_project_release_draft_date_picker(pos, cx);
                                        },
                                    ),
                                )
                                .child(draft_date_label),
                        ),
                )
                .child(view.inspector_new_release_notes_input.clone())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap_1p5()
                        .child(
                            div()
                                .id("releases-new-cancel")
                                .h(px(24.0))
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
                                    cx.listener(|this, _event, _window, cx| {
                                        cx.stop_propagation();
                                        this.cancel_new_release_draft(cx);
                                    }),
                                )
                                .child("取消"),
                        )
                        .child(
                            div()
                                .id("releases-new-save")
                                .h(px(24.0))
                                .px_2p5()
                                .rounded(px(5.0))
                                .bg(theme.accent_fill)
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .text_size(theme.font_px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.on_accent)
                                .hover(move |s| s.opacity(0.9))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _event, _window, cx| {
                                        cx.stop_propagation();
                                        this.submit_new_release(cx);
                                    }),
                                )
                                .child("保存"),
                        ),
                ),
        );
    }

    if let Some(error) = view.inspector_error.clone() {
        panel = panel.child(
            div()
                .px_1()
                .text_size(theme.font_px(11.5))
                .text_color(theme.danger)
                .child(error),
        );
    }

    // Search bar
    panel = panel.child(
        div()
            .w_full()
            .h(px(28.0))
            .px_2()
            .mb_1()
            .rounded(px(6.0))
            .bg(theme.surface)
            .border_1()
            .border_color(theme.grid_line)
            .flex()
            .items_center()
            .gap_1p5()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(view.inspector_release_search_input.clone()),
            )
            .when(is_searching, |el| {
                el.child(
                    div()
                        .id("releases-search-clear")
                        .px_1()
                        .cursor_pointer()
                        .text_size(theme.font_px(11.0))
                        .text_color(theme.text_muted)
                        .hover(move |s| s.text_color(theme.text_primary))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _ev, _window, cx| {
                                cx.stop_propagation();
                                this.inspector_release_search_input
                                    .update(cx, |input, cx| input.set_value("", cx));
                                cx.notify();
                            }),
                        )
                        .child("✕"),
                )
            }),
    );

    // Upcoming section
    panel = panel.child(render_section_label("待上线", upcoming.len(), theme));
    if upcoming.is_empty() {
        panel = panel.child(
            div()
                .px_2p5()
                .py_3()
                .rounded(px(8.0))
                .bg(theme.surface)
                .border_1()
                .border_color(theme.grid_line)
                .text_size(theme.font_px(12.0))
                .text_color(theme.text_muted)
                .child("暂无待上线里程碑，点击右上角「+ 新建里程碑」规划上线节奏"),
        );
    } else {
        let mut list = div().flex().flex_col().gap_1p5();
        for release in &upcoming {
            let is_next = next_release_id == Some(release.id);
            list = list.child(render_release_card(view, release, is_next, theme, cx));
        }
        panel = panel.child(list);
    }

    // Released section (grouped & folded by YYYY-MM month)
    if !shipped.is_empty() {
        panel = panel.child(div().pt_2().child(render_section_label(
            "已上线",
            shipped.len(),
            theme,
        )));

        let mut month_groups: Vec<(String, Vec<&ProjectRelease>)> = Vec::new();
        for release in shipped {
            let key = release.release_date.map_or_else(
                || "未定日期".to_string(),
                |d| {
                    let iso = d.format_iso();
                    iso.get(..7).unwrap_or(&iso).to_string()
                },
            );
            if let Some(last) = month_groups.last_mut()
                && last.0 == key
            {
                last.1.push(release);
            } else {
                month_groups.push((key, vec![release]));
            }
        }
        let default_open_key = month_groups
            .iter()
            .find(|(k, _)| k != "未定日期")
            .or_else(|| month_groups.first())
            .map(|(k, _)| k.clone());

        let mut list = div().flex().flex_col().gap_1p5();
        for (month_idx, (month_key, items)) in month_groups.into_iter().enumerate() {
            let is_default_open = default_open_key.as_deref() == Some(month_key.as_str());
            let is_toggled = view.inspector_released_toggled_months.contains(&month_key);
            let is_open = is_searching || (is_default_open ^ is_toggled);
            let count = items.len();
            let toggle_key = month_key.clone();

            list = list.child(
                div()
                    .id(("releases-month-header", month_idx))
                    .h(px(24.0))
                    .px_1p5()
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
                            if !this.inspector_released_toggled_months.remove(&toggle_key) {
                                this.inspector_released_toggled_months
                                    .insert(toggle_key.clone());
                            }
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_size(theme.font_px(10.0))
                                    .text_color(theme.text_muted)
                                    .child(if is_open { "▾" } else { "▸" }),
                            )
                            .child(
                                div()
                                    .text_size(theme.font_px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .font_features(tabular_nums())
                                    .text_color(theme.text_secondary)
                                    .child(month_key),
                            ),
                    )
                    .child(
                        div()
                            .text_size(theme.font_px(10.5))
                            .font_features(tabular_nums())
                            .text_color(theme.text_muted)
                            .child(format!("{count} 个版本")),
                    ),
            );
            if is_open {
                for release in items {
                    list = list.child(render_release_card(view, release, false, theme, cx));
                }
            }
        }
        panel = panel.child(list);
    }

    let footer = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .child(render_save_feedback(view, theme))
        .child(
            div()
                .text_size(theme.font_px(11.0))
                .text_color(theme.text_muted)
                .child("点击里程碑进度可定位时间轴"),
        );

    (panel, Some(footer), true)
}

fn render_section_label(title: &'static str, count: usize, theme: Theme) -> Div {
    div()
        .w_full()
        .pt_1()
        .flex()
        .items_center()
        .gap_1p5()
        .child(
            div()
                .text_size(theme.font_px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_muted)
                .child(title),
        )
        .child(
            div()
                .text_size(theme.font_px(10.5))
                .font_features(tabular_nums())
                .text_color(theme.text_muted)
                .child(count.to_string()),
        )
}

struct ReleaseTaskStats {
    total: usize,
    done: usize,
    overdue: usize,
}

fn compute_release_task_stats(view: &WorkspaceView, release: &ProjectRelease) -> ReleaseTaskStats {
    let mut total = 0usize;
    let mut done = 0usize;
    let mut overdue = 0usize;
    for task in &view.tasks {
        if task.release_id == Some(release.id) {
            total += 1;
            if task.status == TaskStatus::Done {
                done += 1;
            } else if task.is_release_overdue(release.release_date) {
                overdue += 1;
            }
        }
    }
    ReleaseTaskStats {
        total,
        done,
        overdue,
    }
}

#[allow(clippy::too_many_lines)]
fn render_release_card(
    view: &WorkspaceView,
    release: &ProjectRelease,
    is_next: bool,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> gpui::Stateful<Div> {
    let release_id = release.id;
    let raw_id = u64::try_from(release_id.as_i64()).unwrap_or(0);
    let released = release.released;
    let is_highlighted = view.inspector_highlighted_release_id == Some(release_id);
    let date_label: SharedString = release
        .release_date
        .map_or_else(|| "待定".into(), |d| d.format_iso().into());
    let stats = compute_release_task_stats(view, release);
    let release_date = release.release_date;

    let renaming_input = view
        .inspector_release_rename
        .as_ref()
        .filter(|state| state.release_id == release_id)
        .map(|state| state.input.clone());
    let editing_notes_input = view
        .inspector_release_notes_edit
        .as_ref()
        .filter(|state| state.release_id == release_id)
        .map(|state| state.input.clone());

    let group_name: SharedString = format!("release-card-{raw_id}").into();

    // Row 1: Version (or rename input) + Next badge + Date pill + Actions
    let version_group: SharedString = format!("release-ver-{raw_id}").into();
    let version_el = if let Some(input) = renaming_input {
        div().flex_1().min_w_0().child(input).into_any_element()
    } else {
        div()
            .id(("release-version-label", raw_id))
            .group(version_group.clone())
            .flex_1()
            .min_w_0()
            .px_1()
            .py_0p5()
            .ml(px(-4.0))
            .rounded(px(4.0))
            .flex()
            .items_center()
            .gap_1()
            .cursor_pointer()
            .hover(move |s| s.bg(theme.surface_hover))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _event, window, cx| {
                    cx.stop_propagation();
                    this.start_release_rename(release_id, window, cx);
                }),
            )
            .child(
                div()
                    .truncate()
                    .text_size(theme.font_px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(if released {
                        theme.text_secondary
                    } else {
                        theme.text_primary
                    })
                    .child(release.version.clone()),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(theme.font_px(10.0))
                    .text_color(theme.text_muted)
                    .opacity(0.0)
                    .group_hover(version_group, |s| s.opacity(0.85))
                    .child("✎"),
            )
            .when(is_next, |el| {
                el.child(
                    div()
                        .h(px(16.0))
                        .px_1()
                        .rounded(px(4.0))
                        .bg(theme.accent.opacity(0.14))
                        .flex()
                        .items_center()
                        .flex_shrink_0()
                        .text_size(theme.font_px(10.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.accent_text)
                        .child("下一个"),
                )
            })
            .into_any_element()
    };

    let date_pill = div()
        .id(("release-card-date", raw_id))
        .h(px(21.0))
        .px_1p5()
        .rounded(px(4.0))
        .bg(theme.surface_elevated)
        .border_1()
        .border_color(theme.grid_line)
        .flex()
        .items_center()
        .flex_shrink_0()
        .cursor_pointer()
        .text_size(theme.font_px(11.0))
        .font_features(tabular_nums())
        .text_color(if release.release_date.is_some() {
            theme.text_secondary
        } else {
            theme.text_muted
        })
        .hover(move |s| {
            s.border_color(theme.accent.opacity(0.5))
                .text_color(theme.text_primary)
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                cx.stop_propagation();
                let pos = gpui::point(event.position.x - px(180.0), event.position.y + px(14.0));
                this.open_project_release_date_picker(release_id, pos, cx);
            }),
        )
        .child(date_label);

    let publish_btn = if released {
        div()
            .id(("release-unpublish", raw_id))
            .h(px(21.0))
            .px_1p5()
            .rounded(px(4.0))
            .bg(theme.success.opacity(0.14))
            .flex()
            .items_center()
            .flex_shrink_0()
            .cursor_pointer()
            .text_size(theme.font_px(10.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.success)
            .hover(move |s| s.bg(theme.success.opacity(0.24)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _event, _window, cx| {
                    cx.stop_propagation();
                    this.unpublish_project_release(release_id, cx);
                }),
            )
            .child("已上线")
    } else {
        div()
            .id(("release-publish", raw_id))
            .h(px(21.0))
            .px_1p5()
            .rounded(px(4.0))
            .bg(theme.surface_elevated)
            .border_1()
            .border_color(theme.grid_line)
            .flex()
            .items_center()
            .flex_shrink_0()
            .cursor_pointer()
            .text_size(theme.font_px(10.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.text_secondary)
            .hover(move |s| {
                s.bg(theme.accent.opacity(0.14))
                    .border_color(theme.accent.opacity(0.35))
                    .text_color(theme.accent_text)
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _event, window, cx| {
                    cx.stop_propagation();
                    this.request_publish_release(release_id, window, cx);
                }),
            )
            .child("上线")
    };

    let delete_btn = div()
        .id(("release-delete", raw_id))
        .size(px(20.0))
        .rounded(px(4.0))
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .cursor_pointer()
        .text_size(theme.font_px(11.5))
        .text_color(theme.text_muted)
        .hover(move |s| s.bg(theme.danger.opacity(0.14)).text_color(theme.danger))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _event, window, cx| {
                cx.stop_propagation();
                this.request_delete_project_release(release_id, window, cx);
            }),
        )
        .child("×");

    let top_row = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap_1p5()
        .child(version_el)
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(date_pill)
                .child(publish_btn)
                .child(delete_btn),
        );

    // Row 2: Derived task progress (clickable to jump timeline to release date)
    let progress_text = if stats.total == 0 {
        "暂无关联任务".to_string()
    } else {
        format!(
            "关联 {} 项 · 已完成 {} / {}",
            stats.total, stats.done, stats.total
        )
    };
    let progress_row = div()
        .id(("release-progress", raw_id))
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .when(release_date.is_some(), |el| {
            el.cursor_pointer().on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _event, _window, cx| {
                    cx.stop_propagation();
                    if let Some(date) = release_date {
                        this.scroll_timeline_to_date(date, cx);
                    }
                    this.inspector_highlighted_release_id = Some(release_id);
                    cx.notify();
                }),
            )
        })
        .child(
            div()
                .text_size(theme.font_px(11.0))
                .font_features(tabular_nums())
                .text_color(theme.text_muted)
                .child(progress_text),
        )
        .when(stats.overdue > 0, |el| {
            el.child(
                div()
                    .px_1()
                    .py_0p5()
                    .rounded(px(4.0))
                    .bg(theme.danger.opacity(0.14))
                    .text_size(theme.font_px(10.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.danger)
                    .child(format!("{} 项超期", stats.overdue)),
            )
        });

    // Row 3: Optional release notes + release links
    let editing_links = view
        .inspector_release_link_edit
        .as_ref()
        .filter(|state| state.release_id == release_id);
    let has_links = !release.links.is_empty();
    let notes_section = if let Some(input) = editing_notes_input {
        Some(div().w_full().pt_0p5().child(input).into_any_element())
    } else if !release.notes.is_empty() {
        Some(
            div()
                .id(("release-notes-display", raw_id))
                .w_full()
                .pt_0p5()
                .cursor_pointer()
                .text_size(theme.font_px(11.5))
                .text_color(theme.text_secondary)
                .hover(move |s| s.text_color(theme.text_primary))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _event, window, cx| {
                        cx.stop_propagation();
                        this.start_release_notes_edit(release_id, window, cx);
                    }),
                )
                .child(release.notes.clone())
                .into_any_element(),
        )
    } else {
        Some(
            div()
                .flex()
                .items_center()
                .gap_3()
                .opacity(0.0)
                .group_hover(group_name.clone(), |s| s.opacity(1.0))
                .child(
                    div()
                        .id(("release-notes-add", raw_id))
                        .cursor_pointer()
                        .text_size(theme.font_px(10.5))
                        .text_color(theme.text_muted)
                        .hover(move |s| s.text_color(theme.accent_text))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _event, window, cx| {
                                cx.stop_propagation();
                                this.start_release_notes_edit(release_id, window, cx);
                            }),
                        )
                        .child("+ 添加里程碑说明"),
                )
                .when(!has_links && editing_links.is_none(), |el| {
                    el.child(
                        div()
                            .id(("release-link-add-inline", raw_id))
                            .cursor_pointer()
                            .text_size(theme.font_px(10.5))
                            .text_color(theme.text_muted)
                            .hover(move |s| s.text_color(theme.accent_text))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _event, window, cx| {
                                    cx.stop_propagation();
                                    this.start_release_link_add(release_id, window, cx);
                                }),
                            )
                            .child("+ 添加关联链接"),
                    )
                })
                .into_any_element(),
        )
    };

    let links_section: Option<gpui::AnyElement> = if has_links || editing_links.is_some() {
        let mut box_el = div()
            .w_full()
            .pt_1()
            .border_t_1()
            .border_color(theme.grid_line)
            .flex()
            .flex_col()
            .gap_1();
        for (idx, link) in release.links.iter().enumerate() {
            let url = link.url.clone();
            let display = link.display_title();
            let link_row_group: SharedString = format!("rel-link-{raw_id}-{idx}").into();
            let link_key = raw_id.saturating_mul(100).saturating_add(idx as u64);
            box_el = box_el.child(
                div()
                    .id(("release-link-row", link_key))
                    .group(link_row_group.clone())
                    .h(px(22.0))
                    .px_1()
                    .rounded(px(4.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_1()
                    .hover(move |s| s.bg(theme.surface_hover))
                    .child(
                        div()
                            .id(("release-link-open", link_key))
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_1()
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _ev, _window, cx| {
                                    cx.stop_propagation();
                                    crate::markdown::open_validated_url(this, &url, cx);
                                }),
                            )
                            .child(
                                gpui::svg()
                                    .path("link.svg")
                                    .size(px(11.0))
                                    .flex_shrink_0()
                                    .text_color(theme.accent_text),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(theme.font_px(11.0))
                                    .text_color(theme.text_secondary)
                                    .child(display),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .opacity(0.0)
                            .group_hover(link_row_group, |s| s.opacity(1.0))
                            .child(
                                div()
                                    .id(("release-link-edit", link_key))
                                    .px_1()
                                    .cursor_pointer()
                                    .text_size(theme.font_px(10.5))
                                    .text_color(theme.text_muted)
                                    .hover(move |s| s.text_color(theme.text_primary))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _ev, window, cx| {
                                            cx.stop_propagation();
                                            this.start_release_link_edit(
                                                release_id, idx, window, cx,
                                            );
                                        }),
                                    )
                                    .child("✎"),
                            )
                            .child(
                                div()
                                    .id(("release-link-del", link_key))
                                    .px_1()
                                    .cursor_pointer()
                                    .text_size(theme.font_px(10.5))
                                    .text_color(theme.text_muted)
                                    .hover(move |s| s.text_color(theme.danger))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _ev, _window, cx| {
                                            cx.stop_propagation();
                                            this.delete_release_link(release_id, idx, cx);
                                        }),
                                    )
                                    .child("✕"),
                            ),
                    ),
            );
        }
        if let Some(edit) = editing_links {
            box_el = box_el.child(
                div()
                    .w_full()
                    .p_1p5()
                    .rounded(px(6.0))
                    .bg(theme.surface_elevated)
                    .border_1()
                    .border_color(theme.border)
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(edit.title_input.clone())
                    .child(edit.url_input.clone())
                    .when_some(edit.error.clone(), |el, err| {
                        el.child(
                            div()
                                .text_size(theme.font_px(10.5))
                                .text_color(theme.danger)
                                .child(err),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap_1()
                            .child(
                                div()
                                    .id(("release-link-cancel", raw_id))
                                    .h(px(22.0))
                                    .px_2()
                                    .rounded(px(4.0))
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .text_size(theme.font_px(11.0))
                                    .text_color(theme.text_secondary)
                                    .hover(move |s| s.bg(theme.surface_hover))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _ev, _window, cx| {
                                            cx.stop_propagation();
                                            this.cancel_release_link_edit(cx);
                                        }),
                                    )
                                    .child("取消"),
                            )
                            .child(
                                div()
                                    .id(("release-link-save", raw_id))
                                    .h(px(22.0))
                                    .px_2()
                                    .rounded(px(4.0))
                                    .bg(theme.accent_fill)
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .text_size(theme.font_px(11.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.on_accent)
                                    .hover(move |s| s.bg(theme.accent_fill_hover))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _ev, _window, cx| {
                                            cx.stop_propagation();
                                            this.submit_release_link_edit(cx);
                                        }),
                                    )
                                    .child("保存"),
                            ),
                    ),
            );
        } else {
            box_el = box_el.child(
                div()
                    .id(("release-link-add-more", raw_id))
                    .cursor_pointer()
                    .text_size(theme.font_px(10.5))
                    .text_color(theme.text_muted)
                    .hover(move |s| s.text_color(theme.accent_text))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _ev, window, cx| {
                            cx.stop_propagation();
                            this.start_release_link_add(release_id, window, cx);
                        }),
                    )
                    .child("+ 添加关联链接"),
            );
        }
        Some(box_el.into_any_element())
    } else if !release.notes.is_empty() {
        Some(
            div()
                .id(("release-link-add-under-notes", raw_id))
                .opacity(0.0)
                .group_hover(group_name.clone(), |s| s.opacity(1.0))
                .cursor_pointer()
                .text_size(theme.font_px(10.5))
                .text_color(theme.text_muted)
                .hover(move |s| s.text_color(theme.accent_text))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _ev, window, cx| {
                        cx.stop_propagation();
                        this.start_release_link_add(release_id, window, cx);
                    }),
                )
                .child("+ 添加关联链接")
                .into_any_element(),
        )
    } else {
        None
    };

    div()
        .id(("release-card", raw_id))
        .group(group_name)
        .w_full()
        .p_2()
        .rounded(px(8.0))
        .bg(theme.surface)
        .border_1()
        .border_color(if is_highlighted {
            theme.accent
        } else {
            theme.grid_line
        })
        .flex()
        .flex_col()
        .gap_1()
        .child(top_row)
        .child(progress_row)
        .when_some(notes_section, gpui::ParentElement::child)
        .when_some(links_section, gpui::ParentElement::child)
}
