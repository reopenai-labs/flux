use flux_config::{DEFAULT_SIDEBAR_TRANSPARENCY, FontSizePreset, ThemeMode};
use gpui::{
    Context, Div, FontWeight, IntoElement, MouseButton, WindowControlArea, canvas, div, prelude::*,
    px, relative,
};

use crate::Theme;
use crate::actions::{SHORTCUT_SPECS, effective_key_for, format_keystroke_macos};
use crate::workspace::WorkspaceView;

/// Active section inside the dedicated Settings page.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SettingsTab {
    #[default]
    Appearance,
    Shortcuts,
}

/// Renders the dedicated full-page macOS Settings view (`⌘,`).
pub(crate) fn render_settings_page(
    view: &WorkspaceView,
    is_fullscreen: bool,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> impl IntoElement {
    let tab = view.settings_tab;
    let nav_item = |target: SettingsTab, id: &'static str, label: &'static str| {
        let active = tab == target;
        div()
            .id(id)
            .h(px(32.0))
            .px_2p5()
            .rounded(px(7.0))
            .flex()
            .items_center()
            .text_size(theme.font_px(13.0))
            .font_weight(if active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .when(active, |el| {
                el.bg(theme.sidebar_selected)
                    .border_1()
                    .border_color(theme.accent.opacity(0.28))
                    .text_color(theme.accent_text)
            })
            .when(!active, |el| {
                el.text_color(theme.text_secondary)
                    .hover(move |s| s.bg(theme.sidebar_hover).text_color(theme.text_primary))
            })
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _event, _window, cx| {
                    cx.stop_propagation();
                    this.set_settings_tab(target, cx);
                }),
            )
            .child(label)
    };

    div()
        .id("settings-page-root")
        .size_full()
        .flex()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _event, _window, cx| {
                cx.stop_propagation();
                if this.recording_shortcut_id.is_some() {
                    this.cancel_shortcut_recording(cx);
                }
            }),
        )
        .child(
            div()
                .w(px(232.0))
                .h_full()
                .flex_shrink_0()
                .bg(if is_fullscreen {
                    theme.sidebar
                } else {
                    theme.sidebar_vibrant
                })
                .border_r_1()
                .border_color(theme.border)
                .px_3()
                .pb_3()
                .pt(px(if is_fullscreen { 12.0 } else { 46.0 }))
                .flex()
                .flex_col()
                .gap_4()
                .when(!is_fullscreen, |el| {
                    el.child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .w_full()
                            .h(px(44.0))
                            .window_control_area(WindowControlArea::Drag)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|_this, event: &gpui::MouseDownEvent, window, cx| {
                                    if event.click_count == 2 {
                                        cx.stop_propagation();
                                        window.titlebar_double_click();
                                    }
                                }),
                            ),
                    )
                })
                .child(
                    div()
                        .id("settings-back-btn")
                        .h(px(32.0))
                        .px_2p5()
                        .rounded(px(7.0))
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_size(theme.font_px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_secondary)
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.sidebar_hover).text_color(theme.text_primary))
                        .active(move |s| s.bg(theme.sidebar_active))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _event, _window, cx| {
                                cx.stop_propagation();
                                this.close_settings(cx);
                            }),
                        )
                        .child("← 返回工作区")
                        .child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded(px(4.0))
                                .bg(theme.sidebar_control)
                                .border_1()
                                .border_color(theme.border)
                                .text_size(px(10.5))
                                .text_color(theme.text_muted)
                                .child("Esc"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .px_2p5()
                                .pb_1()
                                .text_size(theme.font_px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text_muted)
                                .child("偏好设置"),
                        )
                        .child(nav_item(
                            SettingsTab::Appearance,
                            "settings-tab-appearance",
                            "外观与字体",
                        ))
                        .child(nav_item(
                            SettingsTab::Shortcuts,
                            "settings-tab-shortcuts",
                            "快捷键",
                        )),
                ),
        )
        .child(
            div()
                .id("settings-page-scroll")
                .flex_1()
                .h_full()
                .min_w_0()
                .bg(theme.background)
                .overflow_y_scroll()
                .px_8()
                .py_6()
                .child(
                    div()
                        .w_full()
                        .max_w(px(680.0))
                        .mx_auto()
                        .flex()
                        .flex_col()
                        .gap_5()
                        .child(match tab {
                            SettingsTab::Appearance => render_appearance_pane(view, theme, cx),
                            SettingsTab::Shortcuts => render_shortcuts_pane(view, theme, cx),
                        }),
                ),
        )
}

fn render_appearance_pane(
    view: &WorkspaceView,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let current_mode = view.config.theme;
    let current_font = view.config.font_size;
    let current_transparency = view.config.sidebar_transparency.min(100);
    let transparency_ratio = f32::from(current_transparency) / 100.0;
    let default_ratio = f32::from(DEFAULT_SIDEBAR_TRANSPARENCY) / 100.0;
    let slider_bounds_cell = view.transparency_slider_bounds.clone();

    let theme_option = |mode: ThemeMode, id: &'static str, label: &'static str| {
        let selected = current_mode == mode;
        div()
            .id(id)
            .flex_1()
            .h(px(34.0))
            .rounded(px(7.0))
            .flex()
            .items_center()
            .justify_center()
            .text_size(theme.font_px(12.5))
            .font_weight(if selected {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .when(selected, |el| {
                el.bg(theme.surface_selected)
                    .border_1()
                    .border_color(theme.accent.opacity(0.45))
                    .text_color(theme.accent_text)
            })
            .when(!selected, |el| {
                el.text_color(theme.text_secondary)
                    .hover(move |s| s.bg(theme.surface_hover).text_color(theme.text_primary))
            })
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _event, window, cx| {
                    cx.stop_propagation();
                    this.set_theme_mode(mode, window, cx);
                }),
            )
            .child(label)
    };

    let font_option = |preset: FontSizePreset, id: &'static str| {
        let selected = current_font == preset;
        div()
            .id(id)
            .flex_1()
            .h(px(34.0))
            .rounded(px(7.0))
            .flex()
            .items_center()
            .justify_center()
            .text_size(theme.font_px(12.5))
            .font_weight(if selected {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .when(selected, |el| {
                el.bg(theme.surface_selected)
                    .border_1()
                    .border_color(theme.accent.opacity(0.45))
                    .text_color(theme.accent_text)
            })
            .when(!selected, |el| {
                el.text_color(theme.text_secondary)
                    .hover(move |s| s.bg(theme.surface_hover).text_color(theme.text_primary))
            })
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _event, window, cx| {
                    cx.stop_propagation();
                    this.set_font_size_preset(preset, window, cx);
                }),
            )
            .child(preset.label())
    };

    let solid_layers_icon = |color: gpui::Hsla| {
        div()
            .relative()
            .size(px(18.0))
            .child(
                div()
                    .absolute()
                    .top(px(2.0))
                    .left(px(1.0))
                    .w(px(11.0))
                    .h(px(9.0))
                    .rounded(px(3.0))
                    .bg(color.opacity(0.65)),
            )
            .child(
                div()
                    .absolute()
                    .bottom(px(2.0))
                    .right(px(1.0))
                    .w(px(11.0))
                    .h(px(9.0))
                    .rounded(px(4.5))
                    .bg(color),
            )
    };

    let glass_layers_icon = |color: gpui::Hsla| {
        div()
            .relative()
            .size(px(18.0))
            .child(
                div()
                    .absolute()
                    .top(px(2.0))
                    .left(px(1.0))
                    .w(px(11.0))
                    .h(px(9.0))
                    .rounded(px(3.0))
                    .border_1()
                    .border_color(color.opacity(0.85)),
            )
            .child(
                div()
                    .absolute()
                    .bottom(px(2.0))
                    .right(px(1.0))
                    .w(px(11.0))
                    .h(px(9.0))
                    .rounded(px(4.5))
                    .border_1()
                    .border_color(color),
            )
    };

    div()
        .flex()
        .flex_col()
        .gap_5()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_size(theme.font_px(18.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_primary)
                        .child("外观与字体"),
                )
                .child(
                    div()
                        .text_size(theme.font_px(12.5))
                        .text_color(theme.text_muted)
                        .child("自定义 Flux 的明暗外观与全局界面字体大小，修改后立即生效。"),
                ),
        )
        .child(
            div()
                .p_4()
                .rounded(px(10.0))
                .bg(theme.surface)
                .border_1()
                .border_color(theme.border)
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(
                            div()
                                .text_size(theme.font_px(13.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text_primary)
                                .child("主题外观"),
                        )
                        .child(
                            div()
                                .text_size(theme.font_px(12.0))
                                .text_color(theme.text_muted)
                                .child(
                                    "默认跟随 macOS 系统外观自动切换，也可固定为浅色或暗黑模式。",
                                ),
                        ),
                )
                .child(
                    div()
                        .p_1()
                        .rounded(px(9.0))
                        .bg(theme.background)
                        .border_1()
                        .border_color(theme.grid_line)
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(theme_option(
                            ThemeMode::System,
                            "settings-theme-system",
                            "跟随系统",
                        ))
                        .child(theme_option(
                            ThemeMode::Light,
                            "settings-theme-light",
                            "浅色模式",
                        ))
                        .child(theme_option(
                            ThemeMode::Dark,
                            "settings-theme-dark",
                            "暗黑模式",
                        )),
                ),
        )
        .child(
            div()
                .p_4()
                .rounded(px(10.0))
                .bg(theme.surface)
                .border_1()
                .border_color(theme.border)
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .items_start()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .child(
                                    div()
                                        .text_size(theme.font_px(13.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme.text_primary)
                                        .child("透明度"),
                                )
                                .child(
                                    div()
                                        .text_size(theme.font_px(12.0))
                                        .text_color(theme.text_muted)
                                        .child("调整系统透明度。"),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .flex_shrink_0()
                                .when(current_transparency != DEFAULT_SIDEBAR_TRANSPARENCY, |el| {
                                    el.child(
                                        div()
                                            .id("settings-transparency-reset")
                                            .h(px(24.0))
                                            .px_2()
                                            .rounded(px(5.0))
                                            .flex()
                                            .items_center()
                                            .text_size(theme.font_px(11.5))
                                            .text_color(theme.text_muted)
                                            .cursor_pointer()
                                            .hover(move |s| {
                                                s.bg(theme.surface_hover)
                                                    .text_color(theme.text_primary)
                                            })
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _event, window, cx| {
                                                    cx.stop_propagation();
                                                    this.set_sidebar_transparency(
                                                        DEFAULT_SIDEBAR_TRANSPARENCY,
                                                        true,
                                                        window,
                                                        cx,
                                                    );
                                                }),
                                            )
                                            .child("默认"),
                                    )
                                })
                                .child(
                                    div()
                                        .h(px(24.0))
                                        .min_w(px(44.0))
                                        .px_2()
                                        .rounded(px(6.0))
                                        .bg(theme.background)
                                        .border_1()
                                        .border_color(theme.grid_line)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(theme.font_px(12.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme.text_primary)
                                        .child(format!("{current_transparency}%")),
                                ),
                        ),
                )
                .child(
                    div()
                        .px_3()
                        .py_2p5()
                        .rounded(px(9.0))
                        .bg(theme.background)
                        .border_1()
                        .border_color(theme.grid_line)
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .id("settings-transparency-min")
                                .size(px(28.0))
                                .rounded(px(6.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |s| s.bg(theme.surface_hover))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _event, window, cx| {
                                        cx.stop_propagation();
                                        this.set_sidebar_transparency(0, true, window, cx);
                                    }),
                                )
                                .child(solid_layers_icon(theme.text_secondary)),
                        )
                        .child(
                            div()
                                .id("settings-transparency-slider")
                                .flex_1()
                                .h(px(30.0))
                                .relative()
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(
                                        |this, event: &gpui::MouseDownEvent, window, cx| {
                                            cx.stop_propagation();
                                            let pointer_x: f32 = event.position.x.into();
                                            this.start_transparency_slider_drag(
                                                pointer_x, window, cx,
                                            );
                                        },
                                    ),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .h(px(6.0))
                                        .rounded_full()
                                        .bg(if theme.is_dark {
                                            gpui::white().opacity(0.14)
                                        } else {
                                            gpui::black().opacity(0.12)
                                        })
                                        .overflow_hidden()
                                        .relative()
                                        .when(current_transparency > 0, |el| {
                                            el.child(
                                                div()
                                                    .absolute()
                                                    .top_0()
                                                    .bottom_0()
                                                    .left_0()
                                                    .w(px(12.0))
                                                    .bg(theme.accent),
                                            )
                                            .child(
                                                div()
                                                    .absolute()
                                                    .top_0()
                                                    .bottom_0()
                                                    .left(px(12.0))
                                                    .right(px(12.0))
                                                    .child(
                                                        div()
                                                            .h_full()
                                                            .w(relative(transparency_ratio))
                                                            .bg(theme.accent),
                                                    ),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .bottom_0()
                                        .left(px(12.0))
                                        .right(px(12.0))
                                        .child(
                                            canvas(
                                                move |bounds, _window, _cx| {
                                                    slider_bounds_cell.set(Some((
                                                        f32::from(bounds.origin.x),
                                                        f32::from(bounds.size.width),
                                                    )));
                                                },
                                                |_, (), _, _| {},
                                            )
                                            .size_full(),
                                        )
                                        .child(
                                            div()
                                                .absolute()
                                                .bottom(px(0.0))
                                                .left(px(0.0))
                                                .ml(px(-1.5))
                                                .size(px(3.0))
                                                .rounded_full()
                                                .bg(theme.text_muted.opacity(0.45)),
                                        )
                                        .child(
                                            div()
                                                .absolute()
                                                .bottom(px(0.0))
                                                .left(relative(default_ratio))
                                                .ml(px(-1.5))
                                                .size(px(3.0))
                                                .rounded_full()
                                                .bg(theme.text_muted.opacity(0.45)),
                                        )
                                        .child(
                                            div()
                                                .absolute()
                                                .bottom(px(0.0))
                                                .right(px(0.0))
                                                .mr(px(-1.5))
                                                .size(px(3.0))
                                                .rounded_full()
                                                .bg(theme.text_muted.opacity(0.45)),
                                        )
                                        .child(
                                            div()
                                                .absolute()
                                                .top(px(6.0))
                                                .left(relative(transparency_ratio))
                                                .ml(px(-12.0))
                                                .w(px(24.0))
                                                .h(px(18.0))
                                                .rounded_full()
                                                .bg(gpui::white())
                                                .border_1()
                                                .border_color(gpui::black().opacity(0.14))
                                                .shadow_sm(),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .id("settings-transparency-max")
                                .size(px(28.0))
                                .rounded(px(6.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |s| s.bg(theme.surface_hover))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _event, window, cx| {
                                        cx.stop_propagation();
                                        this.set_sidebar_transparency(100, true, window, cx);
                                    }),
                                )
                                .child(glass_layers_icon(theme.text_secondary)),
                        ),
                ),
        )
        .child(
            div()
                .p_4()
                .rounded(px(10.0))
                .bg(theme.surface)
                .border_1()
                .border_color(theme.border)
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(
                            div()
                                .text_size(theme.font_px(13.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text_primary)
                                .child("界面字体大小"),
                        )
                        .child(
                            div()
                                .text_size(theme.font_px(12.0))
                                .text_color(theme.text_muted)
                                .child("同步调整侧边栏、任务表格、工具栏与详情浮窗的文字大小。"),
                        ),
                )
                .child(
                    div()
                        .p_1()
                        .rounded(px(9.0))
                        .bg(theme.background)
                        .border_1()
                        .border_color(theme.grid_line)
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(font_option(FontSizePreset::Small, "settings-font-small"))
                        .child(font_option(FontSizePreset::Medium, "settings-font-medium"))
                        .child(font_option(FontSizePreset::Large, "settings-font-large"))
                        .child(font_option(FontSizePreset::ExtraLarge, "settings-font-xl")),
                )
                .child(
                    div()
                        .px_3p5()
                        .py_2p5()
                        .rounded(px(8.0))
                        .bg(theme.background)
                        .border_1()
                        .border_color(theme.grid_line)
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(div().size(px(8.0)).rounded_full().bg(theme.accent))
                                .child(
                                    div()
                                        .text_size(theme.font_px(13.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme.text_primary)
                                        .child("预览：支付网关重构 · 联调中"),
                                ),
                        )
                        .child(
                            div()
                                .text_size(theme.font_px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.accent_text)
                                .child("12-31 剩16天"),
                        ),
                ),
        )
}

fn render_shortcuts_pane(
    view: &WorkspaceView,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let categories = ["通用", "文件", "编辑", "视图", "窗口"];
    let has_custom_shortcuts = !view.config.keybindings.is_empty();

    let mut content = div().flex().flex_col().gap_4().child(
        div()
            .flex()
            .items_start()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_size(theme.font_px(18.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text_primary)
                            .child("快捷键"),
                    )
                    .child(
                        div()
                            .text_size(theme.font_px(12.5))
                            .text_color(theme.text_muted)
                            .child(if view.recording_shortcut_id.is_some() {
                                "请按下包含 ⌘ / ⌃ / ⌥ 的组合键（或 F1–F12），按 Esc 取消录制。"
                            } else {
                                "点击右侧键帽即可重新录制自定义快捷键。"
                            }),
                    ),
            )
            .child(
                div()
                    .id("settings-reset-all-shortcuts")
                    .h(px(28.0))
                    .px_3()
                    .rounded(px(7.0))
                    .bg(theme.surface)
                    .border_1()
                    .border_color(if has_custom_shortcuts {
                        theme.border
                    } else {
                        theme.grid_line
                    })
                    .flex()
                    .items_center()
                    .text_size(theme.font_px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if has_custom_shortcuts {
                        theme.text_secondary
                    } else {
                        theme.text_muted.opacity(0.6)
                    })
                    .when(has_custom_shortcuts, |el| {
                        el.cursor_pointer()
                            .hover(move |s| {
                                s.bg(theme.surface_hover).text_color(theme.text_primary)
                            })
                            .active(move |s| s.bg(theme.surface_active))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _event, _window, cx| {
                                    cx.stop_propagation();
                                    this.reset_all_shortcuts(cx);
                                }),
                            )
                    })
                    .child("恢复默认"),
            ),
    );

    if let Some(error) = &view.settings_error {
        content = content.child(
            div()
                .px_3()
                .py_2()
                .rounded(px(8.0))
                .bg(theme.danger.opacity(0.12))
                .border_1()
                .border_color(theme.danger.opacity(0.35))
                .text_size(theme.font_px(12.0))
                .text_color(theme.danger)
                .child(error.clone()),
        );
    }

    for category in categories {
        let specs: Vec<_> = SHORTCUT_SPECS
            .iter()
            .filter(|spec| spec.category == category)
            .collect();
        if specs.is_empty() {
            continue;
        }
        let mut group = div().flex().flex_col().gap_1p5().child(
            div()
                .px_1()
                .text_size(theme.font_px(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_muted)
                .child(category),
        );
        let mut rows = div()
            .rounded(px(10.0))
            .bg(theme.surface)
            .border_1()
            .border_color(theme.border)
            .flex()
            .flex_col()
            .overflow_hidden();

        for (idx, spec) in specs.into_iter().enumerate() {
            let spec_id = spec.id;
            let is_recording = view.recording_shortcut_id == Some(spec_id);
            let effective = effective_key_for(spec, &view.config.keybindings);
            let is_customized = spec.editable && effective != spec.default_key;
            let key_display = if is_recording {
                "按下快捷键…".to_string()
            } else {
                format_keystroke_macos(effective)
            };

            let row_key = idx as u64 + category.len() as u64 * 100 + spec_id.len() as u64 * 1000;
            let keycap = div()
                .id(("shortcut-keycap", row_key))
                .h(px(28.0))
                .min_w(px(72.0))
                .px_3()
                .rounded(px(6.0))
                .border_1()
                .border_color(if is_recording {
                    theme.accent
                } else {
                    theme.border
                })
                .bg(if is_recording {
                    theme.surface_selected
                } else {
                    theme.background
                })
                .flex()
                .items_center()
                .justify_center()
                .text_size(theme.font_px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if is_recording {
                    theme.accent_text
                } else if spec.editable {
                    theme.text_primary
                } else {
                    theme.text_muted
                })
                .when(spec.editable, |el| {
                    el.cursor_pointer()
                        .hover(move |s| {
                            s.bg(if is_recording {
                                theme.surface_selected
                            } else {
                                theme.surface_hover
                            })
                        })
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _event, _window, cx| {
                                cx.stop_propagation();
                                this.begin_shortcut_recording(spec_id, cx);
                            }),
                        )
                })
                .child(key_display);

            rows = rows.child(
                div()
                    .px_3p5()
                    .py_2p5()
                    .when(idx > 0, |el| el.border_t_1().border_color(theme.grid_line))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(theme.font_px(13.0))
                                    .text_color(theme.text_primary)
                                    .child(spec.label),
                            )
                            .when(!spec.editable, |el| {
                                el.child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(theme.text_muted)
                                        .child("系统默认"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .when(is_customized, |el| {
                                el.child(
                                    div()
                                        .id(("shortcut-reset", row_key))
                                        .h(px(26.0))
                                        .px_2()
                                        .rounded(px(5.0))
                                        .flex()
                                        .items_center()
                                        .text_size(theme.font_px(11.5))
                                        .text_color(theme.text_muted)
                                        .cursor_pointer()
                                        .hover(move |s| {
                                            s.bg(theme.surface_hover).text_color(theme.text_primary)
                                        })
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _event, _window, cx| {
                                                cx.stop_propagation();
                                                this.reset_shortcut(spec_id, cx);
                                            }),
                                        )
                                        .child("重置"),
                                )
                            })
                            .child(keycap),
                    ),
            );
        }

        group = group.child(rows);
        content = content.child(group);
    }

    content
}
