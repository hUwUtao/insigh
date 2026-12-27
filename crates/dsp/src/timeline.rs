//! Fixed-cadence timeline data records emitted by [`crate::Analyzer`].
//!
//! - [`Slot`]: 100 ms analysis record aligned to ITU-R BS.1770 100 ms loudness blocks.
//! - [`WavePeak`]: 10 ms stereo min/max waveform envelope for crisp timeline rendering.

use crate::bands::{MACRO_BANDS, THIRD_OCT_BANDS};
use crate::layout::ChannelLayout;
use std::f32::consts::FRAC_1_SQRT_2;

/// 100 ms timeline analysis slot emitted once per BS.1770 sub-block.
#[derive(Clone, Copy, Debug)]
pub struct Slot {
    /// Monotonic 100 ms block index since prepare/reset.
    pub idx: u64,
    /// Momentary loudness (400 ms) in LUFS.
    pub m_lufs: f32,
    /// Short-term loudness (3 s) in LUFS.
    pub s_lufs: f32,
    /// Running integrated loudness in LUFS.
    pub i_lufs: f32,
    /// Running loudness range (LRA) in LU.
    pub lra_lu: f32,
    /// Max sample peak during this 100 ms slot in dBFS.
    pub peak_db: f32,
    /// RMS across channels during this 100 ms slot in dBFS.
    pub rms_db: f32,
    /// Max true peak during this 100 ms slot in dBTP.
    pub tp_db: f32,
    /// Instantaneous PSR (`slot_tp_max_3s - s_lufs` or `tp_db - s_lufs`) in dB.
    pub psr_db: f32,
    /// 6 macro tonal-balance band levels in dBFS (Sub, Bass, Low-Mid, Mid, Presence, Air).
    pub bands_db: [f32; MACRO_BANDS],
    /// 31 ISO 1/3-octave band levels in dBFS (20 Hz .. 20 kHz).
    pub third_oct_db: [f32; THIRD_OCT_BANDS],
    /// Subsonic (< 30 Hz) energy in dBFS.
    pub sub_30_db: f32,
    /// Ultrasonic (> 20 kHz) energy in dBFS (`-inf` at <= 44.1 kHz).
    pub ultra_20k_db: f32,
    /// Spectral centroid in Hz.
    pub centroid_hz: f32,
    /// Full-band stereo phase correlation `[-1, +1]`.
    pub corr: f32,
    /// Low-end (< 150 Hz) stereo phase correlation `[-1, +1]`.
    pub corr_low: f32,
    /// Low-end (< 150 Hz) Side-to-Mid ratio in dB.
    pub side_low_db: f32,
    /// L/R loudness balance in dB (`+` = right louder, `-` = left louder).
    pub balance_db: f32,
    /// Loudness lost when folded to mono (`stereo_lufs - mono_lufs`) in LU.
    pub mono_loss_lu: f32,
    /// Flat-top / ceiling clip events in this slot.
    pub clips: u16,
    /// True-peak over events in this slot.
    pub overs: u16,
    /// Discontinuity click events in this slot.
    pub clicks: u16,
    /// Worst-channel DC offset in dBFS.
    pub dc_db: f32,
    /// Longest digital-zero run observed in this slot, in ms.
    pub zero_run_ms: f32,
    /// Ongoing digital-zero run at the end of this slot, in ms.
    pub cur_zero_run_ms: f32,
    /// Bitwise OR of 24-bit integer sample magnitudes in this slot.
    pub lsb_mask: u32,
    /// Whether this slot is effectively silent (peak < -90 dBFS and no events).
    pub is_silent: bool,
}

impl Default for Slot {
    fn default() -> Self {
        Self {
            idx: 0,
            m_lufs: f32::NEG_INFINITY,
            s_lufs: f32::NEG_INFINITY,
            i_lufs: f32::NEG_INFINITY,
            lra_lu: 0.0,
            peak_db: f32::NEG_INFINITY,
            rms_db: f32::NEG_INFINITY,
            tp_db: f32::NEG_INFINITY,
            psr_db: f32::NAN,
            bands_db: [f32::NEG_INFINITY; MACRO_BANDS],
            third_oct_db: [f32::NEG_INFINITY; THIRD_OCT_BANDS],
            sub_30_db: f32::NEG_INFINITY,
            ultra_20k_db: f32::NEG_INFINITY,
            centroid_hz: 0.0,
            corr: 1.0,
            corr_low: 1.0,
            side_low_db: f32::NEG_INFINITY,
            balance_db: 0.0,
            mono_loss_lu: 0.0,
            clips: 0,
            overs: 0,
            clicks: 0,
            dc_db: f32::NEG_INFINITY,
            zero_run_ms: 0.0,
            cur_zero_run_ms: 0.0,
            lsb_mask: 0,
            is_silent: true,
        }
    }
}

/// 10 ms stereo min/max waveform peak record.
#[derive(Clone, Copy, Debug, Default)]
pub struct WavePeak {
    /// Minimum sample value for `[L, R]` in this 10 ms window.
    pub min: [f32; 2],
    /// Maximum sample value for `[L, R]` in this 10 ms window.
    pub max: [f32; 2],
}

/// Accumulates 10 ms stereo [`WavePeak`] blocks without allocations.
pub struct WavePeakBuilder {
    layout: ChannelLayout,
    frames_per_peak: usize,
    frame_count: usize,
    min: [f32; 2],
    max: [f32; 2],
}

impl WavePeakBuilder {
    /// Create a new waveform peak builder.
    pub fn new() -> Self {
        Self {
            layout: ChannelLayout::Stereo,
            frames_per_peak: 480,
            frame_count: 0,
            min: [0.0; 2],
            max: [0.0; 2],
        }
    }

    /// Configure sample rate (10 ms blocks) and channel layout.
    pub fn prepare(&mut self, sample_rate: f64, layout: ChannelLayout) {
        self.layout = layout;
        self.frames_per_peak = (sample_rate.max(8_000.0) * 0.01).round().max(1.0) as usize;
        self.reset();
    }

    /// Reset current accumulator.
    pub fn reset(&mut self) {
        self.frame_count = 0;
        self.min = [0.0; 2];
        self.max = [0.0; 2];
    }

    /// Feed a single interleaved frame; returns `Some(WavePeak)` every 10 ms.
    #[inline]
    pub fn push_frame(&mut self, frame: &[f32]) -> Option<WavePeak> {
        let ch = frame.len();
        if ch == 0 {
            return None;
        }
        let (l_idx, r_idx) = self.layout.stereo_pair();
        let is_ambi = self.layout.is_ambisonics() && ch >= 2;
        let (l, r) = if is_ambi {
            let w = frame[0];
            let y = frame[1];
            ((w + y) * FRAC_1_SQRT_2, (w - y) * FRAC_1_SQRT_2)
        } else if l_idx < ch && r_idx < ch && l_idx != r_idx {
            (frame[l_idx], frame[r_idx])
        } else {
            (frame[0], frame[0])
        };

        if self.frame_count == 0 {
            self.min = [l, r];
            self.max = [l, r];
        } else {
            if l < self.min[0] {
                self.min[0] = l;
            }
            if l > self.max[0] {
                self.max[0] = l;
            }
            if r < self.min[1] {
                self.min[1] = r;
            }
            if r > self.max[1] {
                self.max[1] = r;
            }
        }

        self.frame_count += 1;
        if self.frame_count >= self.frames_per_peak {
            let out = WavePeak {
                min: self.min,
                max: self.max,
            };
            self.frame_count = 0;
            Some(out)
        } else {
            None
        }
    }
}

impl Default for WavePeakBuilder {
    fn default() -> Self {
        Self::new()
    }
}
