//! Perceptually-inspired color palettes for spectrogram, 3D heightfield, and spectrum charts.

use crate::api::Color;

/// Selectable visualization color palette.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Palette {
    /// Deep purple -> magenta -> orange -> warm gold.
    #[default]
    Inferno,
    /// Deep navy -> teal -> electric cyan -> icy white.
    Cyan,
    /// Indigo -> ocean blue -> emerald -> warm yellow.
    Viridis,
    /// Violet -> crimson -> coral -> bright yellow.
    Plasma,
    /// Obsidian -> slate -> silver -> pure white.
    Mono,
}

/// High-contrast, 8-bit isomorphic console UI theme derived from a [`Palette`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    /// Deep main window background.
    pub bg: Color,
    /// Top bar / toolbar console deck background.
    pub bar_bg: Color,
    /// Timeline lane / plot inset surface.
    pub lane_bg: Color,
    /// Popover / modal console surface.
    pub panel_bg: Color,
    /// Crisp 1px divider hairline.
    pub hairline: Color,
    /// Default widget border.
    pub border: Color,
    /// Isometric console top-left highlight bevel.
    pub bevel_hi: Color,
    /// Isometric console bottom-right shadow bevel.
    pub bevel_lo: Color,
    /// Default button fill.
    pub btn_bg: Color,
    /// Hovered button fill.
    pub btn_hover: Color,
    /// Inactive tab fill.
    pub tab_bg: Color,
    /// Active tab fill.
    pub tab_active_bg: Color,
    /// Primary palette-matched high-contrast accent.
    pub accent: Color,
    /// High-contrast primary console text.
    pub text: Color,
    /// Secondary muted console text.
    pub muted: Color,
}

impl Default for Theme {
    fn default() -> Self {
        Palette::default().theme()
    }
}

impl Palette {
    /// Derive an extreme high-contrast, very dark, low-chroma 8-bit console [`Theme`] from this palette.
    #[inline]
    pub const fn theme(self) -> Theme {
        match self {
            Self::Inferno => Theme {
                bg: Color::rgb(4, 3, 5),
                bar_bg: Color::rgb(8, 7, 10),
                lane_bg: Color::rgb(5, 4, 6),
                panel_bg: Color::rgba(9, 8, 11, 252),
                hairline: Color::rgb(26, 23, 28),
                border: Color::rgb(38, 34, 40),
                bevel_hi: Color::rgb(56, 48, 54),
                bevel_lo: Color::rgb(2, 2, 3),
                btn_bg: Color::rgb(16, 14, 18),
                btn_hover: Color::rgb(30, 24, 28),
                tab_bg: Color::rgb(10, 9, 12),
                tab_active_bg: Color::rgb(40, 24, 10),
                accent: Color::rgb(255, 182, 46),
                text: Color::rgb(252, 250, 246),
                muted: Color::rgb(162, 156, 160),
            },
            Self::Cyan => Theme {
                bg: Color::rgb(3, 4, 6),
                bar_bg: Color::rgb(7, 9, 12),
                lane_bg: Color::rgb(4, 5, 7),
                panel_bg: Color::rgba(8, 10, 14, 252),
                hairline: Color::rgb(20, 26, 32),
                border: Color::rgb(32, 40, 48),
                bevel_hi: Color::rgb(48, 60, 70),
                bevel_lo: Color::rgb(2, 2, 3),
                btn_bg: Color::rgb(13, 17, 22),
                btn_hover: Color::rgb(22, 30, 40),
                tab_bg: Color::rgb(9, 11, 15),
                tab_active_bg: Color::rgb(10, 36, 48),
                accent: Color::rgb(64, 224, 255),
                text: Color::rgb(246, 252, 255),
                muted: Color::rgb(152, 166, 176),
            },
            Self::Viridis => Theme {
                bg: Color::rgb(3, 5, 4),
                bar_bg: Color::rgb(7, 10, 9),
                lane_bg: Color::rgb(4, 6, 5),
                panel_bg: Color::rgba(8, 11, 10, 252),
                hairline: Color::rgb(20, 28, 25),
                border: Color::rgb(32, 42, 38),
                bevel_hi: Color::rgb(48, 62, 56),
                bevel_lo: Color::rgb(2, 3, 2),
                btn_bg: Color::rgb(13, 18, 16),
                btn_hover: Color::rgb(22, 32, 28),
                tab_bg: Color::rgb(9, 12, 11),
                tab_active_bg: Color::rgb(14, 40, 26),
                accent: Color::rgb(110, 240, 146),
                text: Color::rgb(248, 253, 249),
                muted: Color::rgb(154, 170, 160),
            },
            Self::Plasma => Theme {
                bg: Color::rgb(4, 3, 6),
                bar_bg: Color::rgb(9, 7, 12),
                lane_bg: Color::rgb(5, 4, 7),
                panel_bg: Color::rgba(10, 8, 13, 252),
                hairline: Color::rgb(28, 22, 32),
                border: Color::rgb(40, 32, 46),
                bevel_hi: Color::rgb(58, 48, 66),
                bevel_lo: Color::rgb(2, 2, 3),
                btn_bg: Color::rgb(17, 13, 20),
                btn_hover: Color::rgb(32, 22, 36),
                tab_bg: Color::rgb(11, 9, 13),
                tab_active_bg: Color::rgb(46, 16, 36),
                accent: Color::rgb(255, 118, 198),
                text: Color::rgb(253, 248, 252),
                muted: Color::rgb(164, 154, 168),
            },
            Self::Mono => Theme {
                bg: Color::rgb(3, 3, 4),
                bar_bg: Color::rgb(8, 8, 10),
                lane_bg: Color::rgb(4, 4, 5),
                panel_bg: Color::rgba(9, 9, 11, 252),
                hairline: Color::rgb(24, 26, 30),
                border: Color::rgb(38, 40, 46),
                bevel_hi: Color::rgb(58, 60, 66),
                bevel_lo: Color::rgb(2, 2, 2),
                btn_bg: Color::rgb(15, 16, 18),
                btn_hover: Color::rgb(28, 30, 34),
                tab_bg: Color::rgb(10, 10, 12),
                tab_active_bg: Color::rgb(36, 38, 44),
                accent: Color::rgb(255, 255, 255),
                text: Color::rgb(255, 255, 255),
                muted: Color::rgb(160, 164, 170),
            },
        }
    }

    /// Short display label.
    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Inferno => "INFERNO",
            Self::Cyan => "CYAN",
            Self::Viridis => "VIRIDIS",
            Self::Plasma => "PLASMA",
            Self::Mono => "MONO",
        }
    }

    /// Cycle to the next palette.
    #[inline]
    pub const fn next(self) -> Self {
        match self {
            Self::Inferno => Self::Cyan,
            Self::Cyan => Self::Viridis,
            Self::Viridis => Self::Plasma,
            Self::Plasma => Self::Mono,
            Self::Mono => Self::Inferno,
        }
    }

    /// Cycle to the previous palette.
    #[inline]
    pub const fn prev(self) -> Self {
        match self {
            Self::Inferno => Self::Mono,
            Self::Cyan => Self::Inferno,
            Self::Viridis => Self::Cyan,
            Self::Plasma => Self::Viridis,
            Self::Mono => Self::Plasma,
        }
    }

    /// Primary bright accent color matching this palette (for spectrum curve / active highlights).
    #[inline]
    pub const fn accent(self) -> Color {
        match self {
            Self::Inferno => Color::rgb(252, 165, 48),
            Self::Cyan => Color::rgb(56, 200, 235),
            Self::Viridis => Color::rgb(94, 212, 128),
            Self::Plasma => Color::rgb(240, 108, 178),
            Self::Mono => Color::rgb(220, 228, 240),
        }
    }

    /// Sample normalized intensity `t` in `[0.0, 1.0]` using this palette.
    #[inline]
    pub fn sample(self, t: f32) -> Color {
        let stops: &[(f32, f32, f32); 6] = match self {
            Self::Inferno => &[
                (6.0, 4.0, 18.0),
                (62.0, 14.0, 102.0),
                (147.0, 38.0, 103.0),
                (221.0, 81.0, 58.0),
                (252.0, 165.0, 10.0),
                (252.0, 255.0, 164.0),
            ],
            Self::Cyan => &[
                (6.0, 10.0, 22.0),
                (10.0, 42.0, 74.0),
                (16.0, 96.0, 128.0),
                (38.0, 166.0, 202.0),
                (118.0, 226.0, 244.0),
                (226.0, 250.0, 255.0),
            ],
            Self::Viridis => &[
                (14.0, 6.0, 34.0),
                (44.0, 52.0, 128.0),
                (36.0, 114.0, 142.0),
                (42.0, 168.0, 124.0),
                (136.0, 214.0, 74.0),
                (252.0, 236.0, 64.0),
            ],
            Self::Plasma => &[
                (12.0, 6.0, 48.0),
                (82.0, 12.0, 148.0),
                (162.0, 32.0, 152.0),
                (224.0, 82.0, 108.0),
                (250.0, 156.0, 54.0),
                (244.0, 248.0, 68.0),
            ],
            Self::Mono => &[
                (8.0, 10.0, 14.0),
                (42.0, 46.0, 56.0),
                (92.0, 100.0, 116.0),
                (152.0, 162.0, 180.0),
                (212.0, 220.0, 232.0),
                (252.0, 253.0, 255.0),
            ],
        };
        let x = t.clamp(0.0, 1.0);
        let scaled = x * (stops.len() - 1) as f32;
        let idx = (scaled.floor() as usize).min(stops.len() - 2);
        let frac = scaled - idx as f32;
        let (r0, g0, b0) = stops[idx];
        let (r1, g1, b1) = stops[idx + 1];
        Color::rgb(
            (r0 + (r1 - r0) * frac) as u8,
            (g0 + (g1 - g0) * frac) as u8,
            (b0 + (b1 - b0) * frac) as u8,
        )
    }
}

/// Backward-compatible Inferno helper.
#[inline]
pub fn inferno(t: f32) -> Color {
    Palette::Inferno.sample(t)
}
