use flux_config::{
    AppConfig, CalendarSubscription, DEFAULT_SIDEBAR_TRANSPARENCY, FontSizePreset, ThemeMode,
};
use flux_core::date_from_unix;
use flux_storage::CalendarSyncState;
use gpui::{
    Context, Div, Entity, FontWeight, IntoElement, MouseButton, Render, Stateful, Subscription,
    WeakEntity, Window, WindowControlArea, canvas, div, prelude::*, px, relative,
};
use std::collections::HashMap;

use crate::Theme;
use crate::actions::{SHORTCUT_SPECS, effective_key_for, format_keystroke_macos};
use crate::workspace::{ViewActions, WorkspaceView};

/// Active section inside the dedicated Settings page.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SettingsTab {
    #[default]
    Appearance,
    Shortcuts,
    Calendar,
}

/// Independent GPUI entity rendering the dedicated Settings page.
pub(crate) struct SettingsView {
    workspace: WeakEntity<WorkspaceView>,
    last_key: Option<SettingsKey>,
    _subscription: Subscription,
}

#[derive(PartialEq)]
#[allow(clippy::struct_excessive_bools)]
struct SettingsKey {
    open: bool,
    tab: SettingsTab,
    config: AppConfig,
    sync_states: HashMap<String, CalendarSyncState>,
    syncing: bool,
    editing_id: Option<String>,
    adding: bool,
    form_error: Option<String>,
    settings_error: Option<String>,
    recording_shortcut_id: Option<&'static str>,
    is_dark: bool,
}

impl SettingsKey {
    fn capture(view: &WorkspaceView, theme: Theme, open: bool) -> Self {
        Self {
            open,
            tab: view.settings_tab,
            config: view.config.clone(),
            sync_states: view.calendar_sync_states.clone(),
            syncing: view.calendar_syncing,
            editing_id: view.calendar_editing_id.clone(),
            adding: view.calendar_adding,
            form_error: view.calendar_form_error.clone(),
            settings_error: view.settings_error.clone(),
            recording_shortcut_id: view.recording_shortcut_id,
            is_dark: theme.is_dark,
        }
    }
}

impl SettingsView {
    pub(crate) fn new(workspace: &Entity<WorkspaceView>, cx: &mut Context<'_, Self>) -> Self {
        let subscription = cx.observe(workspace, |this, entity, cx| {
            let theme = *cx.global::<Theme>();
            let open = entity.read_with(cx, |view, _app| view.settings_open);
            if !open && !this.last_key.as_ref().is_some_and(|key| key.open) {
                return;
            }
            let key = entity.read_with(cx, |view, _app| SettingsKey::capture(view, theme, open));
            if this.last_key.as_ref() == Some(&key) {
                return;
            }
            this.last_key = Some(key);
            if open {
                cx.notify();
            }
        });
        Self {
            workspace: workspace.downgrade(),
            last_key: None,
            _subscription: subscription,
        }
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let Some(workspace) = self.workspace.upgrade() else {
            return div().into_any_element();
        };
        let theme = *cx.global::<Theme>();
        let is_fullscreen = window.is_fullscreen();
        let actions = ViewActions::new(self.workspace.clone());
        workspace.read_with(cx, |view, _app| {
            render_settings_page(view, is_fullscreen, theme, &actions).into_any_element()
        })
    }
}

/// Renders the dedicated full-page macOS Settings view (`⌘,`).
#[allow(clippy::too_many_lines)]
pub(crate) fn render_settings_page(
    view: &WorkspaceView,
    is_fullscreen: bool,
    theme: Theme,
    cx: &ViewActions,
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
                .relative()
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
                        ))
                        .child(nav_item(
                            SettingsTab::Calendar,
                            "settings-tab-calendar",
                            "日历",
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
                            SettingsTab::Calendar => render_calendar_pane(view, theme, cx),
                        }),
                ),
        )
}

#[allow(clippy::too_many_lines)]
fn render_appearance_pane(view: &WorkspaceView, theme: Theme, cx: &ViewActions) -> Div {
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
                        .children(FontSizePreset::ALL.into_iter().map(|preset| {
                            let id = match preset {
                                FontSizePreset::Small => "settings-font-small",
                                FontSizePreset::Medium => "settings-font-medium",
                                FontSizePreset::Large => "settings-font-large",
                                FontSizePreset::ExtraLarge => "settings-font-xl",
                            };
                            font_option(preset, id)
                        })),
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

fn render_settings_field(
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
                .text_size(theme.font_px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child(label),
        )
        .child(input)
}

fn render_calendar_cancel_button(
    id: (&'static str, usize),
    theme: Theme,
    cx: &ViewActions,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(30.0))
        .px_3()
        .rounded(px(7.0))
        .border_1()
        .border_color(theme.border)
        .flex()
        .items_center()
        .text_size(theme.font_px(12.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.text_secondary)
        .cursor_pointer()
        .hover(move |s| s.bg(theme.surface_hover))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _event, _window, cx| {
                cx.stop_propagation();
                this.cancel_calendar_edit(cx);
            }),
        )
        .child("取消")
}

fn render_calendar_submit_button(
    id: (&'static str, usize),
    label: &'static str,
    theme: Theme,
    cx: &ViewActions,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(30.0))
        .px_3p5()
        .rounded(px(7.0))
        .bg(theme.accent_fill)
        .flex()
        .items_center()
        .text_size(theme.font_px(12.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.on_accent)
        .cursor_pointer()
        .hover(move |s| s.bg(theme.accent_fill_hover))
        .active(move |s| s.bg(theme.accent_fill_active))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _event, _window, cx| {
                cx.stop_propagation();
                this.submit_calendar_form(cx);
            }),
        )
        .child(label)
}

fn render_calendar_add_card(view: &WorkspaceView, theme: Theme, cx: &ViewActions) -> Stateful<Div> {
    div()
        .id("settings-calendar-add-card")
        .p_4()
        .rounded(px(10.0))
        .bg(theme.surface)
        .border_1()
        .border_color(theme.accent.opacity(0.6))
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
                        .child("添加日历"),
                )
                .child(
                    div()
                        .text_size(theme.font_px(12.0))
                        .text_color(theme.text_muted)
                        .child("填写名称与地址，添加后将同步到工作区。"),
                ),
        )
        .child(render_settings_field(
            "名称",
            view.calendar_name_input.clone(),
            theme,
        ))
        .child(render_settings_field(
            "地址或路径",
            view.calendar_url_input.clone(),
            theme,
        ))
        .child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap_2()
                .child(render_calendar_cancel_button(
                    ("settings-calendar-cancel-add", 0),
                    theme,
                    cx,
                ))
                .child(render_calendar_submit_button(
                    ("settings-calendar-add-btn", 0),
                    "添加日历",
                    theme,
                    cx,
                )),
        )
}

fn render_calendar_edit_card(
    subscription: &CalendarSubscription,
    idx: usize,
    view: &WorkspaceView,
    theme: Theme,
    cx: &ViewActions,
) -> Stateful<Div> {
    let is_builtin = subscription.is_builtin();
    div()
        .id(("settings-calendar-edit-card", idx))
        .p_4()
        .rounded(px(10.0))
        .bg(theme.surface)
        .border_1()
        .border_color(theme.accent.opacity(0.7))
        .flex()
        .flex_col()
        .gap_2p5()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .size(px(8.0))
                        .rounded_full()
                        .flex_shrink_0()
                        .bg(theme.makeup.fill),
                )
                .child(
                    div()
                        .text_size(theme.font_px(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_primary)
                        .child("编辑日历"),
                )
                .when(is_builtin, |el| {
                    el.child(
                        div()
                            .px_1p5()
                            .py_0p5()
                            .rounded(px(4.0))
                            .bg(theme.surface_selected)
                            .text_size(theme.font_px(10.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.accent_text)
                            .child("内置"),
                    )
                }),
        )
        .child(render_settings_field(
            "名称",
            view.calendar_name_input.clone(),
            theme,
        ))
        .child(render_settings_field(
            "地址或路径",
            view.calendar_url_input.clone(),
            theme,
        ))
        .child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap_2()
                .child(render_calendar_cancel_button(
                    ("settings-calendar-cancel-edit", idx),
                    theme,
                    cx,
                ))
                .child(render_calendar_submit_button(
                    ("settings-calendar-save-edit", idx),
                    "保存修改",
                    theme,
                    cx,
                )),
        )
}

#[allow(clippy::too_many_lines)]
fn render_calendar_subscription_card(
    view: &WorkspaceView,
    idx: usize,
    subscription: &CalendarSubscription,
    theme: Theme,
    cx: &ViewActions,
) -> Stateful<Div> {
    if view.calendar_editing_id.as_deref() == Some(subscription.id.as_str()) {
        return render_calendar_edit_card(subscription, idx, view, theme, cx);
    }
    let id = subscription.id.clone();
    let role_label = format!("类型：{}", subscription.role.label());
    let enabled = subscription.enabled;
    let sync_state = view.calendar_sync_states.get(&subscription.id);
    let status_text = if enabled {
        match sync_state {
            Some(state) if !state.last_error.is_empty() => {
                (format!("同步失败：{}", state.last_error), theme.danger)
            }
            Some(state) if state.last_synced_at > 0 => (
                format!(
                    "上次同步 {}",
                    date_from_unix(state.last_synced_at).format_iso()
                ),
                theme.text_muted,
            ),
            _ => ("尚未同步".to_string(), theme.text_muted),
        }
    } else {
        ("已停用 · 不参与工作日计算".to_string(), theme.text_muted)
    };
    let delete_id = id.clone();
    let toggle_id = id.clone();
    let role_id = id.clone();
    let edit_id = id.clone();
    let is_builtin = subscription.is_builtin();
    div()
        .id(("settings-calendar-card", idx))
        .px_3p5()
        .py_3()
        .rounded(px(10.0))
        .bg(theme.surface)
        .border_1()
        .border_color(theme.border)
        .when(!enabled, |el| el.bg(theme.surface_hover.opacity(0.35)))
        .flex()
        .flex_col()
        .gap_1p5()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .size(px(8.0))
                                .rounded_full()
                                .flex_shrink_0()
                                .bg(if enabled {
                                    theme.makeup.fill
                                } else {
                                    theme.text_muted.opacity(0.45)
                                }),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(theme.font_px(13.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if enabled {
                                    theme.text_primary
                                } else {
                                    theme.text_muted
                                })
                                .child(subscription.name.clone()),
                        )
                        .when(is_builtin, |el| {
                            el.child(
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded(px(4.0))
                                    .bg(theme.surface_selected)
                                    .text_size(theme.font_px(10.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.accent_text)
                                    .child("内置"),
                            )
                        }),
                )
                .child(
                    div()
                        .id(("settings-calendar-role", idx))
                        .h(px(24.0))
                        .px_2()
                        .rounded(px(5.0))
                        .border_1()
                        .border_color(theme.border)
                        .flex()
                        .items_center()
                        .whitespace_nowrap()
                        .text_size(theme.font_px(11.0))
                        .text_color(theme.text_secondary)
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.surface_hover))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _event, _window, cx| {
                                cx.stop_propagation();
                                this.cycle_calendar_subscription_role(&role_id, cx);
                            }),
                        )
                        .child(role_label),
                )
                .child(
                    div()
                        .id(("settings-calendar-toggle", idx))
                        .h(px(26.0))
                        .px_1p5()
                        .rounded(px(13.0))
                        .border_1()
                        .border_color(if enabled {
                            theme.accent.opacity(0.45)
                        } else {
                            theme.border
                        })
                        .bg(if enabled {
                            theme.surface_selected
                        } else {
                            theme.surface_hover.opacity(0.55)
                        })
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .cursor_pointer()
                        .hover(move |s| {
                            s.bg(if enabled {
                                theme.surface_selected
                            } else {
                                theme.surface_hover
                            })
                        })
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _event, _window, cx| {
                                cx.stop_propagation();
                                this.toggle_calendar_subscription(&toggle_id, cx);
                            }),
                        )
                        .child(
                            div()
                                .w(px(30.0))
                                .h(px(16.0))
                                .px(px(2.0))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_start()
                                .when(enabled, gpui::Styled::justify_end)
                                .bg(if enabled {
                                    theme.accent_fill
                                } else {
                                    theme.text_muted.opacity(0.35)
                                })
                                .child(div().size(px(12.0)).rounded_full().bg(gpui::white())),
                        )
                        .child(
                            div()
                                .whitespace_nowrap()
                                .text_size(theme.font_px(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if enabled {
                                    theme.accent_text
                                } else {
                                    theme.text_muted
                                })
                                .child(if enabled { "已启用" } else { "已停用" }),
                        ),
                )
                .child(
                    div()
                        .id(("settings-calendar-edit", idx))
                        .h(px(24.0))
                        .px_2()
                        .rounded(px(5.0))
                        .flex()
                        .items_center()
                        .text_size(theme.font_px(11.5))
                        .text_color(theme.text_secondary)
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.surface_hover))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _event, window, cx| {
                                cx.stop_propagation();
                                this.begin_edit_calendar_subscription(&edit_id, window, cx);
                            }),
                        )
                        .child("编辑"),
                )
                .when(!is_builtin, |el| {
                    el.child(
                        div()
                            .id(("settings-calendar-delete", idx))
                            .h(px(24.0))
                            .px_2()
                            .rounded(px(5.0))
                            .flex()
                            .items_center()
                            .text_size(theme.font_px(11.5))
                            .text_color(theme.danger)
                            .cursor_pointer()
                            .hover(move |s| s.bg(theme.danger.opacity(0.10)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _event, _window, cx| {
                                    cx.stop_propagation();
                                    this.remove_calendar_subscription(&delete_id, cx);
                                }),
                            )
                            .child("删除"),
                    )
                }),
        )
        .child(
            div()
                .pl(px(16.0))
                .text_size(theme.font_px(11.5))
                .text_color(if enabled {
                    theme.text_muted
                } else {
                    theme.text_muted.opacity(0.65)
                })
                .truncate()
                .child(subscription.url.clone()),
        )
        .child(
            div()
                .pl(px(16.0))
                .text_size(theme.font_px(11.0))
                .text_color(status_text.1)
                .child(status_text.0),
        )
}

#[allow(clippy::too_many_lines)]
fn render_calendar_pane(view: &WorkspaceView, theme: Theme, cx: &ViewActions) -> Div {
    let syncing = view.calendar_syncing;
    let has_subscriptions = !view.config.calendar_subscriptions.is_empty();
    let adding = view.calendar_adding;

    let add_button = div()
        .id("settings-calendar-add-new-btn")
        .h(px(28.0))
        .px_3()
        .rounded(px(7.0))
        .border_1()
        .border_color(if adding {
            theme.accent
        } else {
            theme.accent_fill
        })
        .bg(if adding {
            theme.surface_selected
        } else {
            theme.accent_fill
        })
        .flex()
        .items_center()
        .whitespace_nowrap()
        .text_size(theme.font_px(12.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if adding {
            theme.accent_text
        } else {
            theme.on_accent
        })
        .when(!adding, |el| {
            el.cursor_pointer()
                .hover(move |s| s.bg(theme.accent_fill_hover))
                .active(move |s| s.bg(theme.accent_fill_active))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _event, window, cx| {
                        cx.stop_propagation();
                        this.begin_add_calendar(window, cx);
                    }),
                )
        })
        .child("+ 添加日历");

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
                            .child("日历"),
                    )
                    .child(
                        div()
                            .text_size(theme.font_px(12.5))
                            .text_color(theme.text_muted)
                            .child("管理日历订阅，将相关日期信息同步到工作区。"),
                    ),
            )
            .child(
                div().flex().items_center().gap_2().child(add_button).child(
                    div()
                        .id("settings-calendar-sync-all")
                        .h(px(28.0))
                        .px_3()
                        .rounded(px(7.0))
                        .bg(theme.surface)
                        .border_1()
                        .border_color(if syncing || !has_subscriptions {
                            theme.grid_line
                        } else {
                            theme.border
                        })
                        .flex()
                        .items_center()
                        .whitespace_nowrap()
                        .text_size(theme.font_px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if syncing || !has_subscriptions {
                            theme.text_muted.opacity(0.6)
                        } else {
                            theme.text_secondary
                        })
                        .when(!syncing && has_subscriptions, |el| {
                            el.cursor_pointer()
                                .hover(move |s| {
                                    s.bg(theme.surface_hover).text_color(theme.text_primary)
                                })
                                .active(move |s| s.bg(theme.surface_active))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _event, _window, cx| {
                                        cx.stop_propagation();
                                        this.sync_calendars(true, cx);
                                    }),
                                )
                        })
                        .child(if syncing {
                            "同步中…"
                        } else {
                            "立即同步"
                        }),
                ),
            ),
    );

    if let Some(error) = &view.calendar_form_error {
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

    let mut list_section = div().flex().flex_col().gap_1p5().child(
        div()
            .px_1()
            .text_size(theme.font_px(11.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.text_muted)
            .child("已添加的日历"),
    );
    if adding {
        list_section = list_section.child(render_calendar_add_card(view, theme, cx));
    }
    if view.config.calendar_subscriptions.is_empty() {
        if !adding {
            list_section = list_section.child(
                div()
                    .px_3p5()
                    .py_4()
                    .rounded(px(10.0))
                    .bg(theme.surface)
                    .border_1()
                    .border_color(theme.border)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .text_size(theme.font_px(12.5))
                            .text_color(theme.text_muted)
                            .child("尚未添加日历订阅，添加后可将节假日同步到工作区。"),
                    )
                    .child(
                        div()
                            .id("settings-calendar-empty-add-btn")
                            .h(px(28.0))
                            .px_3()
                            .rounded(px(7.0))
                            .bg(theme.accent_fill)
                            .flex()
                            .items_center()
                            .whitespace_nowrap()
                            .text_size(theme.font_px(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.on_accent)
                            .cursor_pointer()
                            .hover(move |s| s.bg(theme.accent_fill_hover))
                            .active(move |s| s.bg(theme.accent_fill_active))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _event, window, cx| {
                                    cx.stop_propagation();
                                    this.begin_add_calendar(window, cx);
                                }),
                            )
                            .child("添加日历"),
                    ),
            );
        }
    } else {
        let cards = view
            .config
            .calendar_subscriptions
            .iter()
            .enumerate()
            .map(|(idx, subscription)| {
                render_calendar_subscription_card(view, idx, subscription, theme, cx)
            })
            .collect::<Vec<_>>();
        list_section = list_section.children(cards);
    }
    content = content.child(list_section);
    content
}

#[allow(clippy::too_many_lines)]
fn render_shortcuts_pane(view: &WorkspaceView, theme: Theme, cx: &ViewActions) -> Div {
    let categories = ["通用", "文件", "编辑", "视图"];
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
            .filter(|spec| spec.category == category && spec.editable)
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
            let is_customized = effective != spec.default_key;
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
                } else {
                    theme.text_primary
                })
                .cursor_pointer()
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
                        div().flex().items_center().gap_2().child(
                            div()
                                .text_size(theme.font_px(13.0))
                                .text_color(theme.text_primary)
                                .child(spec.label),
                        ),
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
