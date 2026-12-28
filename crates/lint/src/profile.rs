//! Delivery platform targets and heuristic tonal-balance reference profiles.
//!
//! Delivery targets follow published specs:
//! - ITU-R BS.1770-4/-5, EBU R128 v5 (-23 LUFS, -1 dBTP)
//! - ATSC A/85 (-24 LUFS, -2 dBTP)
//! - AES TD1008 / AES77 (-16 LUFS track, -1 dBTP)
//! - Spotify (-14 LUFS; -1 dBTP, or -2 dBTP when integrated > -14 LUFS; turns quiet tracks up)
//! - Apple Music (-16 LUFS, -1 dBTP)
//! - YouTube / Tidal (-14 LUFS, -1 dBTP)
//! - Deezer (-15 LUFS, -1 dBTP)
//! - Amazon Music (-14 LUFS, -2 dBTP)
//! - Vinyl pre-master (stricter low-end mono and true-peak checks)
//!
//! Reference balance profiles combine the documented commercial LTAS slope
//! (~4.5 dB/octave in FFT-bin display; Pestana et al., AES 135, 2013) with
//! clearly labeled heuristic macro-band offsets and wide tolerances (±3 / ±6 dB).

use insigh_dsp::MACRO_BANDS;

/// Target delivery platform or mastering standard.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum DeliveryProfile {
    /// Spotify (-14 LUFS, -1 dBTP or -2 dBTP if I > -14, boosts quiet tracks).
    #[default]
    Spotify,
    /// Apple Music / Apple Digital Masters (-16 LUFS, -1 dBTP).
    Apple,
    /// YouTube / YouTube Music (-14 LUFS, -1 dBTP, turn-down only).
    YouTube,
    /// Tidal (-14 LUFS, -1 dBTP).
    Tidal,
    /// Deezer (-15 LUFS, -1 dBTP).
    Deezer,
    /// Amazon Music (-14 LUFS, -2 dBTP).
    Amazon,
    /// AES TD1008 / AES77 streaming track (-16 LUFS, -1 dBTP).
    Aes77,
    /// EBU R128 broadcast (-23 LUFS ±0.5 LU, -1 dBTP).
    EbuR128,
    /// ATSC A/85 US broadcast (-24 LUFS ±1.0 LU, -2 dBTP).
    AtscA85,
    /// Vinyl pre-master (stricter low-end mono and dynamics).
    Vinyl,
}

impl DeliveryProfile {
    /// All supported delivery profiles in cycling order.
    pub const ALL: [Self; 10] = [
        Self::Spotify,
        Self::Apple,
        Self::YouTube,
        Self::Tidal,
        Self::Deezer,
        Self::Amazon,
        Self::Aes77,
        Self::EbuR128,
        Self::AtscA85,
        Self::Vinyl,
    ];

    /// Short uppercase UI label.
    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Spotify => "SPOTIFY",
            Self::Apple => "APPLE",
            Self::YouTube => "YOUTUBE",
            Self::Tidal => "TIDAL",
            Self::Deezer => "DEEZER",
            Self::Amazon => "AMAZON",
            Self::Aes77 => "AES77",
            Self::EbuR128 => "EBU R128",
            Self::AtscA85 => "ATSC A85",
            Self::Vinyl => "VINYL",
        }
    }

    /// Lowercase machine-readable JSON identifier.
    #[inline]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Spotify => "spotify",
            Self::Apple => "apple",
            Self::YouTube => "youtube",
            Self::Tidal => "tidal",
            Self::Deezer => "deezer",
            Self::Amazon => "amazon",
            Self::Aes77 => "aes77",
            Self::EbuR128 => "ebu_r128",
            Self::AtscA85 => "atsc_a85",
            Self::Vinyl => "vinyl",
        }
    }

    /// Integrated loudness target in LUFS.
    #[inline]
    pub const fn target_lufs(self) -> f32 {
        match self {
            Self::Spotify | Self::YouTube | Self::Tidal | Self::Amazon => -14.0,
            Self::Deezer => -15.0,
            Self::Apple | Self::Aes77 | Self::Vinyl => -16.0,
            Self::EbuR128 => -23.0,
            Self::AtscA85 => -24.0,
        }
    }

    /// Base true-peak ceiling in dBTP (Spotify lowers to -2 dBTP when integrated > -14 LUFS).
    #[inline]
    pub fn true_peak_ceiling(self, integrated_lufs: f32) -> f32 {
        match self {
            Self::Spotify => {
                if integrated_lufs.is_finite() && integrated_lufs > -14.0 {
                    -2.0
                } else {
                    -1.0
                }
            }
            Self::Amazon | Self::AtscA85 => -2.0,
            Self::Vinyl => -1.5,
            _ => -1.0,
        }
    }

    /// Whether this profile is a strict broadcast specification (fails on loudness deviation).
    #[inline]
    pub const fn is_broadcast(self) -> bool {
        matches!(self, Self::EbuR128 | Self::AtscA85)
    }

    /// Broadcast loudness tolerance in LU (only used when [`Self::is_broadcast`] is true).
    #[inline]
    pub const fn broadcast_tol_lu(self) -> f32 {
        match self {
            Self::EbuR128 => 0.5,
            Self::AtscA85 => 1.0,
            _ => 2.0,
        }
    }

    /// Whether the platform applies positive normalization gain to quiet tracks.
    #[inline]
    pub const fn turns_up_quiet(self) -> bool {
        matches!(self, Self::Spotify | Self::Tidal | Self::Deezer | Self::Apple)
    }

    /// Cycle to the next delivery profile.
    #[inline]
    pub const fn next(self) -> Self {
        match self {
            Self::Spotify => Self::Apple,
            Self::Apple => Self::YouTube,
            Self::YouTube => Self::Tidal,
            Self::Tidal => Self::Deezer,
            Self::Deezer => Self::Amazon,
            Self::Amazon => Self::Aes77,
            Self::Aes77 => Self::EbuR128,
            Self::EbuR128 => Self::AtscA85,
            Self::AtscA85 => Self::Vinyl,
            Self::Vinyl => Self::Spotify,
        }
    }

    /// Cycle to the previous delivery profile.
    #[inline]
    pub const fn prev(self) -> Self {
        match self {
            Self::Spotify => Self::Vinyl,
            Self::Apple => Self::Spotify,
            Self::YouTube => Self::Apple,
            Self::Tidal => Self::YouTube,
            Self::Deezer => Self::Tidal,
            Self::Amazon => Self::Deezer,
            Self::Aes77 => Self::Amazon,
            Self::EbuR128 => Self::Aes77,
            Self::AtscA85 => Self::EbuR128,
            Self::Vinyl => Self::AtscA85,
        }
    }

    /// Convert from persisted byte index.
    #[inline]
    pub const fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::Spotify,
            1 => Self::Apple,
            2 => Self::YouTube,
            3 => Self::Tidal,
            4 => Self::Deezer,
            5 => Self::Amazon,
            6 => Self::Aes77,
            7 => Self::EbuR128,
            8 => Self::AtscA85,
            9 => Self::Vinyl,
            _ => Self::Spotify,
        }
    }

    /// Convert to persisted byte index.
    #[inline]
    pub const fn to_u8(self) -> u8 {
        match self {
            Self::Spotify => 0,
            Self::Apple => 1,
            Self::YouTube => 2,
            Self::Tidal => 3,
            Self::Deezer => 4,
            Self::Amazon => 5,
            Self::Aes77 => 6,
            Self::EbuR128 => 7,
            Self::AtscA85 => 8,
            Self::Vinyl => 9,
        }
    }
}

/// Built-in analytic / heuristic tonal-balance reference curves.
///
/// Relative target levels per macro band `[Sub, Bass, Low-Mid, Mid, Presence, Air]`
/// normalized to 0 dB mean across the 6 bands, derived from the commercial 4.5 dB/oct
/// LTAS slope plus broad heuristic genre offsets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ReferenceProfile {
    /// Commercial 4.5 dB/oct baseline (Pop / General Modern; Pestana 2013 + analyzer slope).
    #[default]
    Commercial45,
    /// Bass-heavy heuristic (Hip-Hop / Trap / Club EDM: elevated Sub & Bass, crisp Air).
    BassHeavy,
    /// Band / Rock heuristic (stronger Low-Mid & Mid body, slightly gentler Air).
    BandRock,
    /// Acoustic / Orchestral heuristic (natural acoustic roll-off, lighter Sub & Air).
    AcousticOrchestral,
}

impl ReferenceProfile {
    /// Short uppercase UI label (explicitly indicates heuristic genre offsets).
    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Commercial45 => "COMM 4.5 (HEUR)",
            Self::BassHeavy => "BASS HVY (HEUR)",
            Self::BandRock => "ROCK/BND (HEUR)",
            Self::AcousticOrchestral => "ACOUSTIC (HEUR)",
        }
    }

    /// Lowercase JSON identifier.
    #[inline]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Commercial45 => "commercial_4_5",
            Self::BassHeavy => "bass_heavy",
            Self::BandRock => "band_rock",
            Self::AcousticOrchestral => "acoustic_orchestral",
        }
    }

    /// Target spectral tilt in dB/octave (in FFT-bin power display, 100 Hz .. 10 kHz).
    #[inline]
    pub const fn target_tilt_db_per_oct(self) -> f32 {
        match self {
            Self::Commercial45 => -4.5,
            Self::BassHeavy => -5.0,
            Self::BandRock => -4.4,
            Self::AcousticOrchestral => -5.5,
        }
    }

    /// Target relative energy profile (dB, zero-mean across 6 macro bands):
    /// `[Sub 20-60, Bass 60-250, Low-Mid 250-500, Mid 0.5-2k, Presence 2-6k, Air 6-20k]`.
    ///
    /// Note: These are macro-band *integrated power* targets (wide bands integrate more
    /// FFT bins, which partially offsets the -4.5 dB/oct per-bin roll-off).
    /// Heuristic offsets are marked clearly in the UI.
    #[inline]
    pub const fn macro_target_rel_db(self) -> [f32; MACRO_BANDS] {
        match self {
            // Baseline commercial 4.5 dB/oct integrated across macro band widths
            Self::Commercial45 => [0.5, 4.5, 1.5, 0.5, -2.5, -4.5],
            // Heuristic: heavier sub/bass, lean low-mid, crisp top
            Self::BassHeavy => [4.0, 5.5, -1.0, -1.5, -3.0, -4.0],
            // Heuristic: fuller low-mid/mid guitars, moderate sub, controlled air
            Self::BandRock => [-1.5, 3.5, 3.0, 2.0, -1.5, -5.5],
            // Heuristic: natural acoustic roll-off, lighter sub and air, rich mids
            Self::AcousticOrchestral => [-5.0, 2.0, 3.5, 3.5, 0.0, -4.0],
        }
    }

    /// Warning tolerance in dB for macro-band deviation.
    #[inline]
    pub const fn warn_tol_db(self) -> f32 {
        3.0
    }

    /// Failure tolerance in dB for macro-band deviation.
    #[inline]
    pub const fn fail_tol_db(self) -> f32 {
        6.0
    }

    /// Cycle to the next reference profile.
    #[inline]
    pub const fn next(self) -> Self {
        match self {
            Self::Commercial45 => Self::BassHeavy,
            Self::BassHeavy => Self::BandRock,
            Self::BandRock => Self::AcousticOrchestral,
            Self::AcousticOrchestral => Self::Commercial45,
        }
    }

    /// Cycle to the previous reference profile.
    #[inline]
    pub const fn prev(self) -> Self {
        match self {
            Self::Commercial45 => Self::AcousticOrchestral,
            Self::BassHeavy => Self::Commercial45,
            Self::BandRock => Self::BassHeavy,
            Self::AcousticOrchestral => Self::BandRock,
        }
    }

    /// Convert from persisted byte index.
    #[inline]
    pub const fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::Commercial45,
            1 => Self::BassHeavy,
            2 => Self::BandRock,
            3 => Self::AcousticOrchestral,
            _ => Self::Commercial45,
        }
    }

    /// Convert to persisted byte index.
    #[inline]
    pub const fn to_u8(self) -> u8 {
        match self {
            Self::Commercial45 => 0,
            Self::BassHeavy => 1,
            Self::BandRock => 2,
            Self::AcousticOrchestral => 3,
        }
    }
}

/// Complete linter configuration combining delivery & tonal reference targets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LintProfile {
    /// Delivery loudness & peak profile.
    pub delivery: DeliveryProfile,
    /// Tonal-balance reference profile.
    pub reference: ReferenceProfile,
}
