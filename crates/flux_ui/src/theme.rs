use flux_config::{AppConfig, DEFAULT_SIDEBAR_TRANSPARENCY, FontSizePreset, ThemeMode};
use flux_core::{CalendarSpanKind, DayKind, GanttTask, StageKey, TaskPriority, TaskStatus};
use gpui::{Global, Hsla, Pixels, WindowAppearance, px, rgb};

/// A semantic color pair distinguishing decorative fills from accessible text colors.
#[derive(Debug, Clone, Copy)]
pub struct ColorPair {
    /// Saturated fill color for bars, blocks, and flags (used with white foreground text).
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
    pub success: Hsla,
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
            text_muted: rgb(0x0058_585E).into(),
            accent: rgb(0x0000_7AFF).into(),
            accent_fill: rgb(0x0000_71EC).into(),
            accent_fill_hover: rgb(0x0000_62CE).into(),
            accent_fill_active: rgb(0x0000_51AC).into(),
            accent_text: rgb(0x0000_62CE).into(),
            on_accent: rgb(0x00FF_FFFF).into(),
            danger: rgb(0x00C9_2A2A).into(),
            success: rgb(0x0015_803D).into(),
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
        let sidebar: Hsla = rgb(0x001A_1A1D).into();
        Self {
            is_dark: true,
            font_delta: 0.0,
            background: rgb(0x0014_1416).into(),
            sidebar,
            sidebar_vibrant: sidebar_vibrant_for(sidebar, DEFAULT_SIDEBAR_TRANSPARENCY),
            sidebar_control: gpui::white().opacity(0.08),
            sidebar_hover: gpui::white().opacity(0.07),
            sidebar_active: gpui::white().opacity(0.13),
            sidebar_selected: Hsla::from(rgb(0x000A_84FF)).opacity(0.22),
            surface: rgb(0x001F_1F23).into(),
            surface_elevated: rgb(0x0026_272C).into(),
            surface_hover: rgb(0x002A_2A2F).into(),
            surface_active: rgb(0x0033_3339).into(),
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
            text_muted: rgb(0x0098_989F).into(),
            accent: rgb(0x000A_84FF).into(),
            accent_fill: rgb(0x0009_74DF).into(),
            accent_fill_hover: rgb(0x001A_84EC).into(),
            accent_fill_active: rgb(0x0007_5EB6).into(),
            accent_text: rgb(0x005A_B0FF).into(),
            on_accent: rgb(0x00FF_FFFF).into(),
            danger: rgb(0x00FF_6961).into(),
            success: rgb(0x0032_D74B).into(),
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

    /// Resolves the active theme from user preference and macOS system appearance.
    pub fn resolve(mode: ThemeMode, appearance: WindowAppearance) -> Self {
        Self::resolve_with_options(
            mode,
            FontSizePreset::Medium,
            DEFAULT_SIDEBAR_TRANSPARENCY,
            appearance,
        )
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

    /// Returns the stage color pair representing a task's current display stage.
    pub fn task_stage_pair(&self, task: &GanttTask) -> ColorPair {
        if task.stages.is_empty() {
            match task.status {
                TaskStatus::Pending => self.priority_p2,
                TaskStatus::InProgress => self.stage_dev,
                TaskStatus::Testing => self.stage_test,
                TaskStatus::Uat => self.stage_uat,
                TaskStatus::Done => self.stage_release,
            }
        } else {
            let key = task
                .current_stage()
                .map_or(StageKey::Release, |stage| stage.stage_key);
            self.stage_pair(key)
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

    /// Returns the semantic fill/text color pair for a calendar day kind.
    pub fn day_kind_pair(&self, kind: &DayKind) -> ColorPair {
        match kind {
            DayKind::Holiday { .. } | DayKind::ManualRest { .. } => self.holiday,
            DayKind::MakeupWorkday { .. } => self.makeup,
            DayKind::Overtime { .. } => self.overtime,
            DayKind::Workday | DayKind::Weekend => self.priority_p2,
        }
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

    /// Returns a calm, denoised badge background for a task priority.
    ///
    /// Keeps `P2` visually neutral so `P0` urgency and active stages stand out.
    pub fn priority_badge_bg(&self, priority: TaskPriority) -> Hsla {
        match priority {
            TaskPriority::P0 => {
                self.priority_p0
                    .fill
                    .opacity(if self.is_dark { 0.18 } else { 0.12 })
            }
            TaskPriority::P1 => {
                self.priority_p1
                    .fill
                    .opacity(if self.is_dark { 0.15 } else { 0.11 })
            }
            TaskPriority::P2 => self.sidebar,
        }
    }
}
