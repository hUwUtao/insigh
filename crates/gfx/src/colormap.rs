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

impl Palette {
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
