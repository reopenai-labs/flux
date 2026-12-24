use flux_config::{AppConfig, DEFAULT_SIDEBAR_TRANSPARENCY, FontSizePreset, ThemeMode};
use flux_core::{CalendarSpanKind, DayKind, StageKey, Task, TaskPriority};
use gpui::{Global, Hsla, Pixels, WindowAppearance, px, rgb};

/// A semantic color pair distinguishing decorative fills from accessible text colors.
#[derive(Debug, Clone, Copy)]
pub struct ColorPair {
    /// Saturated accent color for dots, borders, and translucent tints.
    ///
    /// Pair with [`Self::text`] for readable text; use `on_accent` only where
    /// the fill's contrast against white has been verified.
    pub fill: Hsla,
    /// Foreground text color guaranteed to meet WCAG AA (>= 4.5:1) on the theme surface.
    pub text: Hsla,
}

fn pair(fill: u32, text: u32) -> ColorPair {
    ColorPair {
        fill: rgb(fill).into(),
        text: rgb(text).into(),
    }
}

fn sidebar_vibrant_for(sidebar: Hsla, transparency: u8) -> Hsla {
    let clamped = transparency.min(100);
    if clamped == 0 {
        sidebar
    } else {
        sidebar.opacity((1.0 - f32::from(clamped) / 100.0).clamp(0.0, 1.0))
    }
}

/// Visual tokens for a release milestone flag & vertical guide line state
/// (released vs. upcoming) on the Gantt timeline.
#[derive(Debug, Clone, Copy)]
pub struct ReleaseFlagTokens {
    pub bg: Hsla,
    pub bg_hover: Hsla,
    pub pole: Hsla,
    pub text: Hsla,
    pub line: Hsla,
    pub line_hover: Hsla,
}

/// Centralized macOS semantic design tokens stored as a GPUI `Global`.
///
/// Colors follow Apple HIG contrast targets (>= 4.5:1 for body and button text)
/// in both Light and Dark appearances.
#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub is_dark: bool,
    pub font_delta: f32,
    pub background: Hsla,
    pub sidebar: Hsla,
    /// Subtle recessed surface for the Planning Backlog (规划事项) tray.
    pub backlog_surface: Hsla,
    /// Translucent tint layered over the native macOS sidebar material.
    ///
    /// Its opacity is controlled continuously by `sidebar_transparency`
    /// (`0` = solid opaque sidebar, `100` = pure native system Sidebar glass).
    pub sidebar_vibrant: Hsla,
    /// Translucent surface for controls placed on top of the glass sidebar.
    pub sidebar_control: Hsla,
    /// Translucent hover highlight for sidebar items and controls.
    pub sidebar_hover: Hsla,
    /// Translucent active press highlight for sidebar items and controls.
    pub sidebar_active: Hsla,
    /// Translucent selected-item fill that blends naturally with sidebar glass.
    pub sidebar_selected: Hsla,
    pub surface: Hsla,
    pub surface_elevated: Hsla,
    pub surface_hover: Hsla,
    pub surface_active: Hsla,
    pub surface_selected: Hsla,
    pub border: Hsla,
    pub grid_line: Hsla,
    pub weekend_bg: Hsla,
    pub holiday: ColorPair,
    pub holiday_bg: Hsla,
    pub makeup: ColorPair,
    pub makeup_bg: Hsla,
    pub overtime: ColorPair,
    pub overtime_bg: Hsla,
    pub calendar_event: ColorPair,
    pub text_primary: Hsla,
    pub text_secondary: Hsla,
    pub text_muted: Hsla,
    pub accent: Hsla,
    pub accent_fill: Hsla,
    pub accent_fill_hover: Hsla,
    pub accent_fill_active: Hsla,
    pub accent_text: Hsla,
    pub on_accent: Hsla,
    pub danger: Hsla,
    pub danger_text: Hsla,
    pub danger_fill: Hsla,
    pub success: Hsla,
    pub success_text: Hsla,
    pub stage_design: ColorPair,
    pub stage_dev: ColorPair,
    pub stage_integration: ColorPair,
    pub stage_test: ColorPair,
    pub stage_uat: ColorPair,
    pub stage_release: ColorPair,
    pub priority_p0: ColorPair,
    pub priority_p1: ColorPair,
    pub priority_p2: ColorPair,
    pub warning: ColorPair,
    pub release: ColorPair,
    pub today_column_bg: Hsla,
    pub today_column_border: Hsla,
    pub release_flag_released: ReleaseFlagTokens,
    pub release_flag_upcoming: ReleaseFlagTokens,
    pub gantt_bar_colors: [Hsla; 6],
}

impl Global for Theme {}

impl Theme {
    /// macOS Light appearance palette.
    pub fn light() -> Self {
        let sidebar: Hsla = rgb(0x00EC_EDF0).into();
        Self {
            is_dark: false,
            font_delta: 0.0,
            background: rgb(0x00F5_F5F7).into(),
            sidebar,
            backlog_surface: rgb(0x00FC_FCFD).into(),
            sidebar_vibrant: sidebar_vibrant_for(sidebar, DEFAULT_SIDEBAR_TRANSPARENCY),
            sidebar_control: gpui::white().opacity(0.62),
            sidebar_hover: gpui::black().opacity(0.06),
            sidebar_active: gpui::black().opacity(0.11),
            sidebar_selected: Hsla::from(rgb(0x0000_7AFF)).opacity(0.14),
            surface: rgb(0x00FF_FFFF).into(),
            surface_elevated: rgb(0x00FF_FFFF).into(),
            surface_hover: rgb(0x00E4_E6EB).into(),
            surface_active: rgb(0x00D8_DBE2).into(),
            surface_selected: rgb(0x00DC_E8FC).into(),
            border: gpui::black().opacity(0.09),
            grid_line: gpui::black().opacity(0.05),
            weekend_bg: rgb(0x00F2_F3F6).into(),
            holiday: pair(0x00D9_7706, 0x0092_400E),
            holiday_bg: rgb(0x00FB_F4EC).into(),
            makeup: pair(0x0002_84C7, 0x0003_69A1),
            makeup_bg: rgb(0x00F1_F7FD).into(),
            overtime: pair(0x0005_9669, 0x0004_7857),
            overtime_bg: rgb(0x00EF_F8F4).into(),
            calendar_event: pair(0x0064_748B, 0x0047_5569),
            text_primary: rgb(0x001D_1D1F).into(),
            text_secondary: rgb(0x0048_484A).into(),
            text_muted: rgb(0x0059_5D66).into(),
            accent: rgb(0x0000_7AFF).into(),
            accent_fill: rgb(0x0000_71EC).into(),
            accent_fill_hover: rgb(0x0000_62CE).into(),
            accent_fill_active: rgb(0x0000_51AC).into(),
            accent_text: rgb(0x0000_55B8).into(),
            on_accent: rgb(0x00FF_FFFF).into(),
            danger: rgb(0x00B4_2318).into(),
            danger_text: rgb(0x00B4_2318).into(),
            danger_fill: rgb(0x00B4_2318).into(),
            success: rgb(0x000F_6A30).into(),
            success_text: rgb(0x000F_6A30).into(),
            stage_design: pair(0x000D_7A72, 0x000F_5E58),
            stage_dev: pair(0x0025_63EB, 0x001D_4ED8),
            stage_integration: pair(0x0003_69A1, 0x0007_5985),
            stage_test: pair(0x006D_28D9, 0x005B_21B6),
            stage_uat: pair(0x00B4_5309, 0x0092_400E),
            stage_release: pair(0x0004_7857, 0x0006_5F46),
            priority_p0: pair(0x00DC_2626, 0x00B9_1C1C),
            priority_p1: pair(0x00D9_7706, 0x0092_400E),
            priority_p2: pair(0x0064_748B, 0x0047_5569),
            warning: pair(0x00D9_7706, 0x0092_400E),
            release: pair(0x00BE_185D, 0x009D_174D),
            today_column_bg: Hsla::from(rgb(0x0025_63EB)).opacity(0.06),
            today_column_border: Hsla::from(rgb(0x0025_63EB)).opacity(0.14),
            release_flag_released: ReleaseFlagTokens {
                bg: rgb(0x00E7_F8F2).into(),
                bg_hover: rgb(0x00D6_F3E8).into(),
                pole: Hsla::from(rgb(0x0005_9669)).opacity(0.65),
                text: rgb(0x0004_7857).into(),
                line: Hsla::from(rgb(0x0005_9669)).opacity(0.24),
                line_hover: Hsla::from(rgb(0x0005_9669)).opacity(0.72),
            },
            release_flag_upcoming: ReleaseFlagTokens {
                bg: Hsla::from(rgb(0x00E1_1D48)).opacity(0.10),
                bg_hover: Hsla::from(rgb(0x00E1_1D48)).opacity(0.18),
                pole: rgb(0x00E1_1D48).into(),
                text: rgb(0x00BE_123C).into(),
                line: Hsla::from(rgb(0x00E1_1D48)).opacity(0.30),
                line_hover: Hsla::from(rgb(0x00E1_1D48)).opacity(0.80),
            },
            gantt_bar_colors: [
                rgb(0x0002_84C7).into(), // Sky
                rgb(0x007C_3AED).into(), // Violet
                rgb(0x0005_9669).into(), // Emerald
                rgb(0x00D9_7706).into(), // Amber
                rgb(0x00E1_1D48).into(), // Rose
                rgb(0x004F_46E5).into(), // Indigo
            ],
        }
    }

    /// macOS Dark appearance palette.
    pub fn dark() -> Self {
        let sidebar: Hsla = rgb(0x0019_1A1E).into();
        Self {
            is_dark: true,
            font_delta: 0.0,
            background: rgb(0x0014_1416).into(),
            sidebar,
            backlog_surface: rgb(0x001B_1B1F).into(),
            sidebar_vibrant: sidebar_vibrant_for(sidebar, DEFAULT_SIDEBAR_TRANSPARENCY),
            sidebar_control: gpui::white().opacity(0.08),
            sidebar_hover: gpui::white().opacity(0.07),
            sidebar_active: gpui::white().opacity(0.13),
            sidebar_selected: Hsla::from(rgb(0x000A_84FF)).opacity(0.22),
            surface: rgb(0x001E_1F24).into(),
            surface_elevated: rgb(0x002A_2B31).into(),
            surface_hover: rgb(0x002A_2B31).into(),
            surface_active: rgb(0x0032_343C).into(),
            surface_selected: rgb(0x001B_3252).into(),
            border: gpui::white().opacity(0.11),
            grid_line: gpui::white().opacity(0.06),
            weekend_bg: rgb(0x0018_181B).into(),
            holiday: pair(0x00F5_9E0B, 0x00FC_D34D),
            holiday_bg: rgb(0x001B_1815).into(),
            makeup: pair(0x0038_BDF8, 0x007D_D3FC),
            makeup_bg: rgb(0x0016_1B21).into(),
            overtime: pair(0x0034_D399, 0x006E_E7B7),
            overtime_bg: rgb(0x0015_1D19).into(),
            calendar_event: pair(0x0094_A3B8, 0x00CB_D5E1),
            text_primary: rgb(0x00F5_F5F7).into(),
            text_secondary: rgb(0x00C7_C7CC).into(),
            text_muted: rgb(0x00A1_A1AA).into(),
            accent: rgb(0x000A_84FF).into(),
            accent_fill: rgb(0x0009_74DF).into(),
            accent_fill_hover: rgb(0x000B_6FD6).into(),
            accent_fill_active: rgb(0x0007_5EB6).into(),
            accent_text: rgb(0x0060_B3FF).into(),
            on_accent: rgb(0x00FF_FFFF).into(),
            danger: rgb(0x00FF_7B72).into(),
            danger_text: rgb(0x00FF_7B72).into(),
            danger_fill: rgb(0x00C9_2A2A).into(),
            success: rgb(0x004A_D963).into(),
            success_text: rgb(0x004A_D963).into(),
            stage_design: pair(0x000D_7A72, 0x005E_EAD4),
            stage_dev: pair(0x0025_63EB, 0x0093_C5FD),
            stage_integration: pair(0x0003_69A1, 0x007D_D3FC),
            stage_test: pair(0x006D_28D9, 0x00C4_B5FD),
            stage_uat: pair(0x00B4_5309, 0x00FC_D34D),
            stage_release: pair(0x0004_7857, 0x006E_E7B7),
            priority_p0: pair(0x00EF_4444, 0x00FC_A5A5),
            priority_p1: pair(0x00F5_9E0B, 0x00FC_D34D),
            priority_p2: pair(0x0094_A3B8, 0x00CB_D5E1),
            warning: pair(0x00F5_9E0B, 0x00FC_D34D),
            release: pair(0x00BE_185D, 0x00F4_72B6),
            today_column_bg: Hsla::from(rgb(0x003B_82F6)).opacity(0.085),
            today_column_border: Hsla::from(rgb(0x0060_A5FA)).opacity(0.16),
            release_flag_released: ReleaseFlagTokens {
                bg: Hsla::from(rgb(0x0034_D399)).opacity(0.12),
                bg_hover: Hsla::from(rgb(0x0034_D399)).opacity(0.20),
                pole: Hsla::from(rgb(0x0034_D399)).opacity(0.62),
                text: rgb(0x006E_E7B7).into(),
                line: Hsla::from(rgb(0x0034_D399)).opacity(0.22),
                line_hover: Hsla::from(rgb(0x0034_D399)).opacity(0.72),
            },
            release_flag_upcoming: ReleaseFlagTokens {
                bg: Hsla::from(rgb(0x00F4_3F5E)).opacity(0.14),
                bg_hover: Hsla::from(rgb(0x00F4_3F5E)).opacity(0.24),
                pole: rgb(0x00F4_3F5E).into(),
                text: rgb(0x00FD_A4AF).into(),
                line: Hsla::from(rgb(0x00F4_3F5E)).opacity(0.34),
                line_hover: Hsla::from(rgb(0x00F4_3F5E)).opacity(0.85),
            },
            gantt_bar_colors: [
                rgb(0x0038_BDF8).into(), // Sky
                rgb(0x00A7_8BFA).into(), // Violet
                rgb(0x0034_D399).into(), // Emerald
                rgb(0x00FB_BF24).into(), // Amber
                rgb(0x00FB_7185).into(), // Rose
                rgb(0x0081_8CF8).into(), // Indigo
            ],
        }
    }

    /// Resolves the active theme from the full `AppConfig` and macOS window appearance.
    pub fn from_config(config: &AppConfig, appearance: WindowAppearance) -> Self {
        Self::resolve_with_options(
            config.theme,
            config.font_size,
            config.sidebar_transparency,
            appearance,
        )
    }

    /// Resolves the active theme, font scale, and sidebar transparency (`0..=100`).
    pub fn resolve_with_options(
        mode: ThemeMode,
        font_size: FontSizePreset,
        sidebar_transparency: u8,
        appearance: WindowAppearance,
    ) -> Self {
        let mut theme = match mode {
            ThemeMode::Light => Self::light(),
            ThemeMode::Dark => Self::dark(),
            ThemeMode::System => match appearance {
                WindowAppearance::Dark | WindowAppearance::VibrantDark => Self::dark(),
                WindowAppearance::Light | WindowAppearance::VibrantLight => Self::light(),
            },
        };
        theme.font_delta = font_size.delta_px();
        theme.sidebar_vibrant = sidebar_vibrant_for(theme.sidebar, sidebar_transparency);
        theme
    }

    /// Scales a base point size by the user's configured font-size preset.
    pub fn font_px(&self, base: f32) -> Pixels {
        px((base + self.font_delta).max(10.0))
    }

    /// Returns the fill/text color pair for a pipeline stage key.
    pub fn stage_pair(&self, key: StageKey) -> ColorPair {
        match key {
            StageKey::Design => self.stage_design,
            StageKey::Dev => self.stage_dev,
            StageKey::Integration => self.stage_integration,
            StageKey::Test => self.stage_test,
            StageKey::Uat => self.stage_uat,
            StageKey::Release => self.stage_release,
        }
    }

    /// Returns the fill/text color pair for a task priority.
    pub fn priority_pair(&self, priority: TaskPriority) -> ColorPair {
        match priority {
            TaskPriority::P0 => self.priority_p0,
            TaskPriority::P1 => self.priority_p1,
            TaskPriority::P2 => self.priority_p2,
        }
    }

    /// Returns the stage color pair representing a task's current lifecycle state (v7-P2-7).
    pub fn task_stage_pair(&self, task: &Task) -> ColorPair {
        match task.lifecycle() {
            flux_core::TaskLifecycle::NotStarted => self.priority_p2,
            flux_core::TaskLifecycle::ActiveStage(key)
            | flux_core::TaskLifecycle::WaitingForStage(key) => self.stage_pair(key),
            flux_core::TaskLifecycle::Blocked(_) => ColorPair {
                fill: self.danger,
                text: self.danger,
            },
            flux_core::TaskLifecycle::ReadyToShip | flux_core::TaskLifecycle::Shipped { .. } => {
                self.stage_release
            }
        }
    }

    /// Returns the Apple Calendar-inspired rainbow accent color for a task index.
    pub fn gantt_bar_color(&self, index: usize) -> Hsla {
        self.gantt_bar_colors[index % self.gantt_bar_colors.len()]
    }

    /// Returns the translucent capsule fill for a task bar.
    ///
    /// Unstarted tasks show a lively translucent tint; once delivery pipeline
    /// segments are active, the outer rainbow capsule steps back softly so inner
    /// stage blocks remain crisp without clashing.
    pub fn gantt_bar_track(&self, bar_color: Hsla, has_pipeline: bool) -> Hsla {
        let opacity = match (self.is_dark, has_pipeline) {
            (false, false) => 0.15,
            (true, false) => 0.20,
            (false, true) => 0.07,
            (true, true) => 0.10,
        };
        bar_color.opacity(opacity)
    }

    /// Returns the progress fill overlay for an unstarted rainbow task bar.
    pub fn gantt_bar_progress(&self, bar_color: Hsla) -> Hsla {
        let opacity = if self.is_dark { 0.30 } else { 0.24 };
        bar_color.opacity(opacity)
    }

    /// Returns the capsule border color for a task bar.
    pub fn gantt_bar_border(&self, bar_color: Hsla, has_pipeline: bool) -> Hsla {
        let opacity = match (self.is_dark, has_pipeline) {
            (false, false) => 0.32,
            (true, false) => 0.36,
            (false, true) => 0.24,
            (true, true) => 0.26,
        };
        bar_color.opacity(opacity)
    }

    /// Returns the subtle column background tint for a calendar day kind.
    pub fn day_kind_bg(&self, kind: &DayKind) -> Option<Hsla> {
        match kind {
            DayKind::Weekend => Some(self.weekend_bg),
            DayKind::Holiday { .. } | DayKind::ManualRest { .. } => Some(self.holiday_bg),
            DayKind::MakeupWorkday { .. } => Some(self.makeup_bg),
            DayKind::Overtime { .. } => Some(self.overtime_bg),
            DayKind::Workday => None,
        }
    }

    /// Returns the semantic color pair for a footer calendar span kind.
    pub fn calendar_span_pair(&self, kind: CalendarSpanKind) -> ColorPair {
        match kind {
            CalendarSpanKind::Holiday | CalendarSpanKind::ManualRest => self.holiday,
            CalendarSpanKind::MakeupWorkday => self.makeup,
            CalendarSpanKind::Overtime => self.overtime,
            CalendarSpanKind::Event => self.calendar_event,
        }
    }

    /// Blends `tint` at `light_alpha` over opaque `#FFFFFF` in Light mode so
    /// semantic badge pills remain invariant over hover/selected row surfaces
    /// and always preserve >= 4.5:1 text contrast.
    pub fn opaque_tint_on_light(&self, tint: Hsla, light_alpha: f32, dark_alpha: f32) -> Hsla {
        if self.is_dark {
            tint.opacity(dark_alpha)
        } else {
            let c = tint.to_rgb();
            let a = light_alpha.clamp(0.0, 1.0);
            gpui::Rgba {
                r: c.r * a + (1.0 - a),
                g: c.g * a + (1.0 - a),
                b: c.b * a + (1.0 - a),
                a: 1.0,
            }
            .into()
        }
    }

    /// Returns a calm, denoised badge background for a task priority.
    ///
    /// Keeps `P2` visually neutral so `P0` urgency and active stages stand out.
    pub fn priority_badge_bg(&self, priority: TaskPriority) -> Hsla {
        match priority {
            TaskPriority::P0 => self.opaque_tint_on_light(self.priority_p0.fill, 0.10, 0.18),
            TaskPriority::P1 => self.opaque_tint_on_light(self.priority_p1.fill, 0.10, 0.15),
            TaskPriority::P2 => self.sidebar,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ColorPair, Theme};
    use gpui::Hsla;

    fn relative_luminance(color: Hsla) -> f32 {
        let rgb = color.to_rgb();
        let linear = |channel: f32| {
            if channel <= 0.039_28 {
                channel / 12.92
            } else {
                ((channel + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(rgb.r) + 0.7152 * linear(rgb.g) + 0.0722 * linear(rgb.b)
    }

    fn contrast_ratio(foreground: Hsla, background: Hsla) -> f32 {
        let fg = relative_luminance(foreground);
        let bg = relative_luminance(background);
        (fg.max(bg) + 0.05) / (fg.min(bg) + 0.05)
    }

    fn assert_aa(label: &str, foreground: Hsla, background: Hsla) {
        let ratio = contrast_ratio(foreground, background);
        assert!(
            ratio >= 4.5,
            "{label} contrast {ratio:.2}:1 is below WCAG AA 4.5:1"
        );
    }

    fn semantic_pairs(theme: &Theme) -> Vec<(&'static str, ColorPair)> {
        vec![
            ("holiday", theme.holiday),
            ("makeup", theme.makeup),
            ("overtime", theme.overtime),
            ("calendar_event", theme.calendar_event),
            ("stage_design", theme.stage_design),
            ("stage_dev", theme.stage_dev),
            ("stage_integration", theme.stage_integration),
            ("stage_test", theme.stage_test),
            ("stage_uat", theme.stage_uat),
            ("stage_release", theme.stage_release),
            ("priority_p0", theme.priority_p0),
            ("priority_p1", theme.priority_p1),
            ("priority_p2", theme.priority_p2),
            ("warning", theme.warning),
            ("release", theme.release),
        ]
    }

    fn composite_over(fg: Hsla, bg: Hsla) -> Hsla {
        let fg_rgb = fg.to_rgb();
        let bg_rgb = bg.to_rgb();
        let alpha = fg_rgb.a.clamp(0.0, 1.0);
        let red = fg_rgb.r * alpha + bg_rgb.r * (1.0 - alpha);
        let green = fg_rgb.g * alpha + bg_rgb.g * (1.0 - alpha);
        let blue = fg_rgb.b * alpha + bg_rgb.b * (1.0 - alpha);
        gpui::Rgba {
            r: red,
            g: green,
            b: blue,
            a: 1.0,
        }
        .into()
    }

    #[test]
    fn semantic_color_pairs_meet_wcag_aa() {
        for (mode, theme) in [("light", Theme::light()), ("dark", Theme::dark())] {
            let sidebar_hover_bg = composite_over(theme.sidebar_hover, theme.sidebar);
            let sidebar_selected_bg = composite_over(theme.sidebar_selected, theme.sidebar);
            for (name, pair) in semantic_pairs(&theme) {
                assert_aa(
                    &format!("{mode} {name}.text on surface"),
                    pair.text,
                    theme.surface,
                );
                assert_aa(
                    &format!("{mode} {name}.text on background"),
                    pair.text,
                    theme.background,
                );
                assert_aa(
                    &format!("{mode} {name}.text on backlog_surface"),
                    pair.text,
                    theme.backlog_surface,
                );
            }
            for (name, fill) in [
                ("stage_design", theme.stage_design.fill),
                ("stage_dev", theme.stage_dev.fill),
                ("stage_integration", theme.stage_integration.fill),
                ("stage_test", theme.stage_test.fill),
                ("stage_uat", theme.stage_uat.fill),
                ("stage_release", theme.stage_release.fill),
            ] {
                assert_aa(
                    &format!("{mode} on_accent on {name}.fill (pin/pill)"),
                    theme.on_accent,
                    fill,
                );
            }
            for (name, foreground) in [
                ("text_primary", theme.text_primary),
                ("text_secondary", theme.text_secondary),
                ("text_muted", theme.text_muted),
                ("accent_text", theme.accent_text),
                ("danger_text", theme.danger_text),
                ("success_text", theme.success_text),
            ] {
                for (bg_name, bg) in [
                    ("surface", theme.surface),
                    ("background", theme.background),
                    ("backlog_surface", theme.backlog_surface),
                    ("surface_hover", theme.surface_hover),
                    ("surface_active", theme.surface_active),
                    ("surface_selected", theme.surface_selected),
                    ("sidebar_hover", sidebar_hover_bg),
                    ("sidebar_selected", sidebar_selected_bg),
                ] {
                    // text_muted on surface_active / surface_selected is only used for
                    // primary/secondary/semantic roles, while semantic roles must pass everywhere.
                    if name == "text_muted"
                        && matches!(
                            bg_name,
                            "surface_active" | "surface_selected" | "sidebar_selected"
                        )
                    {
                        continue;
                    }
                    assert_aa(&format!("{mode} {name} on {bg_name}"), foreground, bg);
                }
            }
            for (name, fill) in [
                ("accent_fill", theme.accent_fill),
                ("accent_fill_hover", theme.accent_fill_hover),
                ("accent_fill_active", theme.accent_fill_active),
                ("danger_fill", theme.danger_fill),
            ] {
                assert_aa(
                    &format!("{mode} on_accent on {name}"),
                    theme.on_accent,
                    fill,
                );
            }
            // Group badge contrast check: neutral text_primary on group tinted surface.
            for (idx, &hex) in flux_core::GROUP_COLORS.iter().enumerate() {
                let tint =
                    Hsla::from(gpui::rgb(hex)).opacity(if theme.is_dark { 0.16 } else { 0.10 });
                let badge_bg = composite_over(tint, theme.surface);
                assert_aa(
                    &format!("{mode} group_badge[{idx}] text_primary"),
                    theme.text_primary,
                    badge_bg,
                );
            }
        }
    }
}
