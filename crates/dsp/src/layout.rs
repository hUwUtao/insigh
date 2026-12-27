//! Channel layout definitions for stereo, surround up to 8.1, and Ambisonics (IEM / ACN-SN3D).

/// Maximum supported channel count (covers 3rd-order Ambisonics = 16ch, 8.1 = 9ch).
pub const MAX_CHANNELS: usize = 16;

/// Supported audio channel layouts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ChannelLayout {
    /// 1 channel: C
    Mono,
    /// 2 channels: L, R
    #[default]
    Stereo,
    /// 6 channels: L, R, C, LFE, Ls, Rs (ITU-R BS.1770 weights)
    Surround51,
    /// 8 channels: L, R, C, LFE, Ls, Rs, Lrs, Rrs
    Surround71,
    /// 9 channels: L, R, C, LFE, Ls, Rs, Lrs, Rrs, Cs (general 8.1 surround)
    Surround81,
    /// 4 channels: First-Order Ambisonics (IEM: ACN / SN3D: W, Y, Z, X)
    AmbisonicsFoa,
    /// 9 channels: Second-Order Ambisonics (IEM: ACN / SN3D)
    AmbisonicsSoa,
    /// 16 channels: Third-Order Ambisonics (IEM: ACN / SN3D)
    AmbisonicsToa,
    /// Arbitrary channel count (1..=16), equal-weighted.
    Custom(usize),
}

impl ChannelLayout {
    /// Number of channels in this layout.
    #[inline]
    pub const fn channel_count(self) -> usize {
        match self {
            Self::Mono => 1,
            Self::Stereo => 2,
            Self::Surround51 => 6,
            Self::Surround71 => 8,
            Self::Surround81 => 9,
            Self::AmbisonicsFoa => 4,
            Self::AmbisonicsSoa => 9,
            Self::AmbisonicsToa => 16,
            Self::Custom(n) => {
                if n == 0 {
                    1
                } else if n > MAX_CHANNELS {
                    MAX_CHANNELS
                } else {
                    n
                }
            }
        }
    }

    /// Infer a default layout from a channel count.
    #[inline]
    pub const fn from_channel_count(n: usize) -> Self {
        match n {
            1 => Self::Mono,
            2 => Self::Stereo,
            4 => Self::AmbisonicsFoa,
            6 => Self::Surround51,
            8 => Self::Surround71,
            9 => Self::Surround81,
            16 => Self::AmbisonicsToa,
            other => Self::Custom(other),
        }
    }

    /// Reconcile a requested layout with the actual host channel count.
    #[inline]
    pub const fn reconcile(self, actual_channels: usize) -> Self {
        if self.channel_count() == actual_channels {
            self
        } else {
            Self::from_channel_count(actual_channels)
        }
    }

    /// Returns `true` for Ambisonics (IEM / ACN-SN3D) layouts.
    #[inline]
    pub const fn is_ambisonics(self) -> bool {
        matches!(
            self,
            Self::AmbisonicsFoa | Self::AmbisonicsSoa | Self::AmbisonicsToa
        )
    }

    /// Human-readable short label.
    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Mono => "Mono",
            Self::Stereo => "Stereo",
            Self::Surround51 => "5.1",
            Self::Surround71 => "7.1",
            Self::Surround81 => "8.1",
            Self::AmbisonicsFoa => "FOA (IEM)",
            Self::AmbisonicsSoa => "SOA (IEM)",
            Self::AmbisonicsToa => "TOA (IEM)",
            Self::Custom(_) => "Custom",
        }
    }

    /// Short channel names for meter labels.
    pub fn channel_names(self) -> &'static [&'static str] {
        match self {
            Self::Mono => &["M"],
            Self::Stereo => &["L", "R"],
            Self::Surround51 => &["L", "R", "C", "LFE", "Ls", "Rs"],
            Self::Surround71 => &["L", "R", "C", "LFE", "Ls", "Rs", "Lr", "Rr"],
            Self::Surround81 => &["L", "R", "C", "LFE", "Ls", "Rs", "Lr", "Rr", "Cs"],
            Self::AmbisonicsFoa => &["W", "Y", "Z", "X"],
            Self::AmbisonicsSoa => &["W", "Y", "Z", "X", "V", "T", "R", "S", "U"],
            Self::AmbisonicsToa => &[
                "W", "Y", "Z", "X", "V", "T", "R", "S", "U", "Q", "O", "M", "K", "L", "N", "P",
            ],
            Self::Custom(_) => &[
                "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15",
                "16",
            ],
        }
    }

    /// ITU-R BS.1770-4 channel energy weights `G_i` (applied to mean-square).
    ///
    /// - Front L/R/C: 1.0 (0 dB)
    /// - LFE: 0.0 (excluded)
    /// - Surround Ls/Rs/Lrs/Rrs/Cs: 1.4125375 (+1.5 dB)
    /// - Ambisonics (IEM ACN/SN3D): diffuse-field / SN3D energy weights. For
    ///   omnidirectional W we use 1.0 and attenuate higher orders appropriately
    ///   so total energy matches an equivalent speaker decode.
    pub fn bs1770_weights(self) -> [f64; MAX_CHANNELS] {
        let mut w = [0.0f64; MAX_CHANNELS];
        const SURR: f64 = 1.4125375446227544; // 10^(1.5/10)
        match self {
            Self::Mono => {
                w[0] = 1.0;
            }
            Self::Stereo => {
                w[0] = 1.0;
                w[1] = 1.0;
            }
            Self::Surround51 => {
                w[0] = 1.0; // L
                w[1] = 1.0; // R
                w[2] = 1.0; // C
                w[3] = 0.0; // LFE
                w[4] = SURR; // Ls
                w[5] = SURR; // Rs
            }
            Self::Surround71 => {
                w[0] = 1.0; // L
                w[1] = 1.0; // R
                w[2] = 1.0; // C
                w[3] = 0.0; // LFE
                w[4] = SURR; // Ls
                w[5] = SURR; // Rs
                w[6] = SURR; // Lrs
                w[7] = SURR; // Rrs
            }
            Self::Surround81 => {
                w[0] = 1.0; // L
                w[1] = 1.0; // R
                w[2] = 1.0; // C
                w[3] = 0.0; // LFE
                w[4] = SURR; // Ls
                w[5] = SURR; // Rs
                w[6] = SURR; // Lrs
                w[7] = SURR; // Rrs
                w[8] = SURR; // Cs
            }
            Self::AmbisonicsFoa => {
                // ACN/SN3D diffuse-field weighting: W=1, Y/Z/X=1/3 (since each order l has 2l+1 channels).
                w[0] = 1.0;
                w[1] = 1.0 / 3.0;
                w[2] = 1.0 / 3.0;
                w[3] = 1.0 / 3.0;
            }
            Self::AmbisonicsSoa => {
                w[0] = 1.0;
                for item in &mut w[1..4] {
                    *item = 1.0 / 3.0;
                }
                for item in &mut w[4..9] {
                    *item = 1.0 / 5.0;
                }
            }
            Self::AmbisonicsToa => {
                w[0] = 1.0;
                for item in &mut w[1..4] {
                    *item = 1.0 / 3.0;
                }
                for item in &mut w[4..9] {
                    *item = 1.0 / 5.0;
                }
                for item in &mut w[9..16] {
                    *item = 1.0 / 7.0;
                }
            }
            Self::Custom(n) => {
                let count = n.clamp(1, MAX_CHANNELS);
                for item in &mut w[..count] {
                    *item = 1.0;
                }
            }
        }
        w
    }

    /// Indices of the `(L, R)` pair used for correlation / vectorscope.
    /// For Ambisonics (IEM ACN: W=0, Y=1, Z=2, X=3), returns `(0, 1)` so the
    /// meter analyzes virtual L = W + Y, R = W - Y.
    #[inline]
    pub const fn stereo_pair(self) -> (usize, usize) {
        if self.is_ambisonics() {
            (0, 1) // W, Y
        } else if self.channel_count() >= 2 {
            (0, 1)
        } else {
            (0, 0)
        }
    }
}
