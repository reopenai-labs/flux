use flux_config::ThemeMode;
use flux_core::{GanttTask, StageKey, TaskPriority, TaskStatus};
use gpui::{Global, Hsla, WindowAppearance, rgb};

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

/// Centralized macOS semantic design tokens stored as a GPUI `Global`.
///
/// Colors follow Apple HIG contrast targets (>= 4.5:1 for body and button text)
/// in both Light and Dark appearances.
#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub background: Hsla,
    pub sidebar: Hsla,
    pub surface: Hsla,
    pub surface_hover: Hsla,
    pub surface_active: Hsla,
    pub surface_selected: Hsla,
    pub border: Hsla,
    pub grid_line: Hsla,
    pub weekend_bg: Hsla,
    pub text_primary: Hsla,
    pub text_secondary: Hsla,
    pub text_muted: Hsla,
    pub accent: Hsla,
    pub accent_fill: Hsla,
    pub accent_fill_hover: Hsla,
    pub accent_fill_active: Hsla,
    pub accent_text: Hsla,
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
}

impl Global for Theme {}

impl Theme {
    /// macOS Light appearance palette.
    pub fn light() -> Self {
        Self {
            background: rgb(0x00F5_F5F7).into(),
            sidebar: rgb(0x00EC_EDF0).into(),
            surface: rgb(0x00FF_FFFF).into(),
            surface_hover: rgb(0x00E4_E6EB).into(),
            surface_active: rgb(0x00D8_DBE2).into(),
            surface_selected: rgb(0x00DC_E8FC).into(),
            border: rgb(0x00D8_DAE0).into(),
            grid_line: rgb(0x00EA_ECEF).into(),
            weekend_bg: rgb(0x00F2_F3F6).into(),
            text_primary: rgb(0x001D_1D1F).into(),
            text_secondary: rgb(0x0048_484A).into(),
            text_muted: rgb(0x0058_585E).into(),
            accent: rgb(0x0000_7AFF).into(),
            accent_fill: rgb(0x0000_71EC).into(),
            accent_fill_hover: rgb(0x0000_62CE).into(),
            accent_fill_active: rgb(0x0000_51AC).into(),
            accent_text: rgb(0x0000_62CE).into(),
            danger: rgb(0x00C9_2A2A).into(),
            success: rgb(0x0015_803D).into(),
            stage_design: pair(0x000F_766E, 0x0011_5E59),
            stage_dev: pair(0x0025_63EB, 0x001D_4ED8),
            stage_integration: pair(0x000E_7490, 0x0015_5E75),
            stage_test: pair(0x007C_3AED, 0x006D_28D9),
            stage_uat: pair(0x00C2_410C, 0x009A_3412),
            stage_release: pair(0x0004_7857, 0x0006_5F46),
            priority_p0: pair(0x00DC_2626, 0x00B9_1C1C),
            priority_p1: pair(0x00D9_7706, 0x0092_400E),
            priority_p2: pair(0x0064_748B, 0x0047_5569),
            warning: pair(0x00D9_7706, 0x0092_400E),
            release: pair(0x007C_3AED, 0x006D_28D9),
        }
    }

    /// macOS Dark appearance palette.
    pub fn dark() -> Self {
        Self {
            background: rgb(0x0014_1416).into(),
            sidebar: rgb(0x001A_1A1D).into(),
            surface: rgb(0x001F_1F23).into(),
            surface_hover: rgb(0x002A_2A2F).into(),
            surface_active: rgb(0x0033_3339).into(),
            surface_selected: rgb(0x001B_3252).into(),
            border: rgb(0x0032_3238).into(),
            grid_line: rgb(0x0026_262B).into(),
            weekend_bg: rgb(0x0018_181B).into(),
            text_primary: rgb(0x00F5_F5F7).into(),
            text_secondary: rgb(0x00C7_C7CC).into(),
            text_muted: rgb(0x0098_989F).into(),
            accent: rgb(0x000A_84FF).into(),
            accent_fill: rgb(0x0009_74DF).into(),
            accent_fill_hover: rgb(0x001A_84EC).into(),
            accent_fill_active: rgb(0x0007_5EB6).into(),
            accent_text: rgb(0x005A_B0FF).into(),
            danger: rgb(0x00FF_6961).into(),
            success: rgb(0x0032_D74B).into(),
            stage_design: pair(0x000F_766E, 0x002D_D4BF),
            stage_dev: pair(0x0025_63EB, 0x0060_A5FA),
            stage_integration: pair(0x000E_7490, 0x0022_D3EE),
            stage_test: pair(0x007C_3AED, 0x00A7_8BFA),
            stage_uat: pair(0x00C2_410C, 0x00FD_BA74),
            stage_release: pair(0x0004_7857, 0x0034_D399),
            priority_p0: pair(0x00DC_2626, 0x00FF_7A7A),
            priority_p1: pair(0x00D9_7706, 0x00FB_BF24),
            priority_p2: pair(0x0064_748B, 0x0094_A3B8),
            warning: pair(0x00D9_7706, 0x00FB_BF24),
            release: pair(0x007C_3AED, 0x00A7_8BFA),
        }
    }

    /// Resolves the active theme from user preference and macOS system appearance.
    pub fn resolve(mode: ThemeMode, appearance: WindowAppearance) -> Self {
        match mode {
            ThemeMode::Light => Self::light(),
            ThemeMode::Dark => Self::dark(),
            ThemeMode::System => match appearance {
                WindowAppearance::Dark | WindowAppearance::VibrantDark => Self::dark(),
                WindowAppearance::Light | WindowAppearance::VibrantLight => Self::light(),
            },
        }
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
}
