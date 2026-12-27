//! Per-channel sample peak, RMS (300 ms), peak hold, PLR, and PSR meters.

use crate::layout::MAX_CHANNELS;

#[inline]
fn lin_to_db(x: f64) -> f32 {
    if x <= 0.0 {
        f32::NEG_INFINITY
    } else {
        (20.0 * x.log10()) as f32
    }
}

/// Snapshot of level meter values across all channels.
#[derive(Clone, Copy, Debug)]
pub struct LevelMetrics {
    /// Per-channel decaying sample peak in dBFS.
    pub per_ch_peak_db: [f32; MAX_CHANNELS],
    /// Per-channel held sample peak in dBFS.
    pub per_ch_hold_db: [f32; MAX_CHANNELS],
    /// Per-channel RMS (300 ms) in dBFS.
    pub per_ch_rms_db: [f32; MAX_CHANNELS],
    /// Per-channel maximum true peak in dBTP (populated by `Analyzer`).
    pub per_ch_true_peak_db: [f32; MAX_CHANNELS],
    /// Overall momentary true peak in dBTP (populated by `Analyzer`).
    pub true_peak_db: f32,
    /// Overall max true peak in dBTP (populated by `Analyzer`).
    pub true_peak_max_db: f32,
    /// Peak-to-Loudness Ratio (TP max − I) in dB.
    pub plr_db: f32,
    /// Peak-to-Short-term-Loudness Ratio (TP max − S) in dB.
    pub psr_db: f32,
}

impl Default for LevelMetrics {
    fn default() -> Self {
        Self {
            per_ch_peak_db: [f32::NEG_INFINITY; MAX_CHANNELS],
            per_ch_hold_db: [f32::NEG_INFINITY; MAX_CHANNELS],
            per_ch_rms_db: [f32::NEG_INFINITY; MAX_CHANNELS],
            per_ch_true_peak_db: [f32::NEG_INFINITY; MAX_CHANNELS],
            true_peak_db: f32::NEG_INFINITY,
            true_peak_max_db: f32::NEG_INFINITY,
            plr_db: 0.0,
            psr_db: 0.0,
        }
    }
}

/// Multi-channel sample peak and RMS meter.
pub struct LevelsMeter {
    channels: usize,
    peak_lin: [f32; MAX_CHANNELS],
    hold_lin: [f32; MAX_CHANNELS],
    rms_sq: [f64; MAX_CHANNELS],
    peak_decay: f32,
    rms_alpha: f64,
}

impl LevelsMeter {
    /// Create a new level meter.
    pub fn new() -> Self {
        Self {
            channels: 2,
            peak_lin: [0.0; MAX_CHANNELS],
            hold_lin: [0.0; MAX_CHANNELS],
            rms_sq: [0.0; MAX_CHANNELS],
            peak_decay: 0.9999,
            rms_alpha: 0.0001,
        }
    }

    /// Configure sample rate and channel count, clearing state.
    pub fn prepare(&mut self, sample_rate: f64, channels: usize) {
        let fs = sample_rate.max(8_000.0);
        self.channels = channels.clamp(1, MAX_CHANNELS);
        // ~20 dB / 1.5 s ballistic falloff
        self.peak_decay = (-2.302_585_09 / (fs * 1.5)).exp() as f32;
        // 300 ms RMS time constant
        self.rms_alpha = 1.0 - (-1.0 / (fs * 0.3)).exp();
        self.reset();
    }

    /// Reset all meter values and holds.
    pub fn reset(&mut self) {
        self.peak_lin = [0.0; MAX_CHANNELS];
        self.hold_lin = [0.0; MAX_CHANNELS];
        self.rms_sq = [0.0; MAX_CHANNELS];
    }

    /// Reset peak holds only.
    pub fn reset_holds(&mut self) {
        self.hold_lin = [0.0; MAX_CHANNELS];
    }

    /// Process interleaved audio frames (zero allocations).
    pub fn process_interleaved(&mut self, samples: &[f32], channels: usize) {
        let ch = channels.min(self.channels);
        let frames = samples.len() / channels;
        let alpha = self.rms_alpha;
        let one_minus_alpha = 1.0 - alpha;
        let decay = self.peak_decay;

        for f in 0..frames {
            let base = f * channels;
            for c in 0..ch {
                let s = samples[base + c];
                let a = s.abs();
                if a > self.peak_lin[c] {
                    self.peak_lin[c] = a;
                } else {
                    self.peak_lin[c] *= decay;
                }
                if a > self.hold_lin[c] {
                    self.hold_lin[c] = a;
                }
                let sq = (s as f64) * (s as f64);
                self.rms_sq[c] = one_minus_alpha * self.rms_sq[c] + alpha * sq;
            }
        }
    }

    /// Read current level metrics.
    pub fn metrics(&self) -> LevelMetrics {
        let mut m = LevelMetrics::default();
        for c in 0..self.channels {
            m.per_ch_peak_db[c] = lin_to_db(self.peak_lin[c] as f64);
            m.per_ch_hold_db[c] = lin_to_db(self.hold_lin[c] as f64);
            m.per_ch_rms_db[c] = lin_to_db(self.rms_sq[c].sqrt());
        }
        m
    }
}

impl Default for LevelsMeter {
    fn default() -> Self {
        Self::new()
    }
}
