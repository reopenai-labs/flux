use flux_config::ThemeMode;
use gpui::{Global, Hsla, WindowAppearance, rgb};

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
}
