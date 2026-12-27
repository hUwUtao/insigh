//! Polyphase FIR true-peak meter (ITU-R BS.1770-4 Annex 2 style).
//!
//! Oversampling factor adapts to the sample rate:
//! - <= 96 kHz: 4x oversampling (4 polyphase branches, 12 taps/branch = 48-tap windowed sinc)
//! - <= 192 kHz: 2x oversampling
//! - > 192 kHz: 1x (direct sample peak)
//!
//! Uses a Kaiser-windowed sinc filter computed in `prepare`. Runtime-dispatched
//! SIMD can be added per branch; the scalar path is exact and zero-allocation.

use crate::layout::MAX_CHANNELS;
use std::f64::consts::PI;

const TAPS_PER_PHASE: usize = 12;
const MAX_PHASES: usize = 4;

#[inline]
fn lin_to_db(x: f64) -> f32 {
    if x <= 0.0 {
        f32::NEG_INFINITY
    } else {
        (20.0 * x.log10()) as f32
    }
}

/// Modified Bessel function I0 for Kaiser window design.
fn bessel_i0(x: f64) -> f64 {
    let mut sum = 1.0;
    let mut term = 1.0;
    let half_x_sq = (x * 0.5) * (x * 0.5);
    for k in 1..25 {
        term *= half_x_sq / ((k * k) as f64);
        sum += term;
        if term < 1e-15 * sum {
            break;
        }
    }
    sum
}

/// Build polyphase FIR coefficients for `factor`x oversampling.
fn build_polyphase_fir(factor: usize) -> [[f32; TAPS_PER_PHASE]; MAX_PHASES] {
    let mut coeffs = [[0.0f32; TAPS_PER_PHASE]; MAX_PHASES];
    let total_taps = factor * TAPS_PER_PHASE;
    let half = (total_taps - 1) as f64 * 0.5;
    let beta = 7.0; // ~70 dB stopband attenuation
    let i0_beta = bessel_i0(beta);
    let cutoff = 0.90 / (factor as f64); // slightly below Nyquist

    for p in 0..factor {
        let mut sum = 0.0f64;
        for t in 0..TAPS_PER_PHASE {
            let n = (t * factor + p) as f64;
            let x = n - half;
            let sinc = if x.abs() < 1e-12 {
                cutoff
            } else {
                (PI * cutoff * x).sin() / (PI * x)
            };
            let w_pos = (n - half) / half;
            let win_arg = (1.0 - w_pos * w_pos).max(0.0).sqrt();
            let w = bessel_i0(beta * win_arg) / i0_beta;
            let h = sinc * w;
            coeffs[p][t] = h as f32;
            sum += h;
        }
        // Normalize branch DC gain to 1.0
        if sum.abs() > 1e-12 {
            let inv = (1.0 / sum) as f32;
            for t in 0..TAPS_PER_PHASE {
                coeffs[p][t] *= inv;
            }
        }
    }
    coeffs
}

/// Multi-channel true-peak meter.
pub struct TruePeakMeter {
    factor: usize,
    coeffs: [[f32; TAPS_PER_PHASE]; MAX_PHASES],
    /// Circular delay lines per channel.
    history: [[f32; TAPS_PER_PHASE]; MAX_CHANNELS],
    hist_pos: usize,
    per_ch_max: [f32; MAX_CHANNELS],
    per_ch_max_db: [f32; MAX_CHANNELS],
    momentary_lin: f32,
    overall_max_lin: f32,
    slot_max_lin: f32,
    over_thresh_lin: f32,
    slot_overs: u16,
    in_over: bool,
    decay_coeff: f32,
    channels: usize,
}

impl TruePeakMeter {
    /// Create a new true-peak meter.
    pub fn new() -> Self {
        Self {
            factor: 4,
            coeffs: build_polyphase_fir(4),
            history: [[0.0; TAPS_PER_PHASE]; MAX_CHANNELS],
            hist_pos: 0,
            per_ch_max: [0.0; MAX_CHANNELS],
            per_ch_max_db: [f32::NEG_INFINITY; MAX_CHANNELS],
            momentary_lin: 0.0,
            overall_max_lin: 0.0,
            slot_max_lin: 0.0,
            over_thresh_lin: 0.891_250_9, // -1.0 dBTP
            slot_overs: 0,
            in_over: false,
            decay_coeff: 0.9999,
            channels: 2,
        }
    }

    /// Configure oversampling factor based on `sample_rate` and reset state.
    pub fn prepare(&mut self, sample_rate: f64, channels: usize) {
        self.channels = channels.clamp(1, MAX_CHANNELS);
        self.factor = if sample_rate <= 96_000.0 {
            4
        } else if sample_rate <= 192_000.0 {
            2
        } else {
            1
        };
        if self.factor > 1 {
            self.coeffs = build_polyphase_fir(self.factor);
        }
        // ~300 ms exponential release for momentary TP readout
        self.decay_coeff = (-1.0 / (sample_rate.max(8_000.0) * 0.3)).exp() as f32;
        self.reset();
    }

    /// Reset delay lines and peak holds.
    pub fn reset(&mut self) {
        self.history = [[0.0; TAPS_PER_PHASE]; MAX_CHANNELS];
        self.hist_pos = 0;
        self.per_ch_max = [0.0; MAX_CHANNELS];
        self.per_ch_max_db = [f32::NEG_INFINITY; MAX_CHANNELS];
        self.momentary_lin = 0.0;
        self.overall_max_lin = 0.0;
        self.slot_max_lin = 0.0;
        self.slot_overs = 0;
        self.in_over = false;
    }

    /// Set the true-peak over detection threshold in dBTP (default `-1.0`).
    #[inline]
    pub fn set_over_threshold_db(&mut self, db: f32) {
        self.over_thresh_lin = 10.0_f32.powf(db / 20.0);
    }

    /// Drain per-slot maximum true peak (dBTP) and over-event count.
    #[inline]
    pub fn take_slot_stats(&mut self) -> (f32, u16) {
        let tp_db = lin_to_db(self.slot_max_lin as f64);
        let overs = self.slot_overs;
        self.slot_max_lin = 0.0;
        self.slot_overs = 0;
        (tp_db, overs)
    }

    /// Process a single interleaved audio frame (`frame.len() >= channels`).
    #[inline]
    pub fn process_frame(&mut self, frame: &[f32]) {
        let ch = frame.len().min(MAX_CHANNELS);
        let factor = self.factor;
        let write_pos = self.hist_pos;
        let mut frame_max = 0.0f32;

        for c in 0..ch {
            let s = frame[c];
            self.history[c][write_pos] = s;
            let mut ch_peak = s.abs();

            if factor > 1 {
                let hist = &self.history[c];
                for p in 0..factor {
                    let c_row = &self.coeffs[p];
                    let mut acc = 0.0f32;
                    let mut idx = write_pos;
                    for &tap in c_row {
                        acc += hist[idx] * tap;
                        idx = if idx == 0 {
                            TAPS_PER_PHASE - 1
                        } else {
                            idx - 1
                        };
                    }
                    let a = acc.abs();
                    if a > ch_peak {
                        ch_peak = a;
                    }
                }
            }

            if ch_peak > self.per_ch_max[c] {
                self.per_ch_max[c] = ch_peak;
                self.per_ch_max_db[c] = lin_to_db(ch_peak as f64);
            }
            if ch_peak > frame_max {
                frame_max = ch_peak;
            }
        }

        self.hist_pos = (write_pos + 1) % TAPS_PER_PHASE;
        if frame_max > self.overall_max_lin {
            self.overall_max_lin = frame_max;
        }
        if frame_max > self.slot_max_lin {
            self.slot_max_lin = frame_max;
        }
        if frame_max > self.over_thresh_lin {
            if !self.in_over {
                self.slot_overs = self.slot_overs.saturating_add(1);
                self.in_over = true;
            }
        } else {
            self.in_over = false;
        }
        if frame_max > self.momentary_lin {
            self.momentary_lin = frame_max;
        } else {
            self.momentary_lin *= self.decay_coeff;
        }
    }

    /// Process interleaved audio frames (zero allocations).
    pub fn process_interleaved(&mut self, samples: &[f32], channels: usize) {
        let frames = samples.len() / channels;
        for f in 0..frames {
            let base = f * channels;
            self.process_frame(&samples[base..base + channels]);
        }
    }

    /// Maximum true peak since last reset in dBTP.
    #[inline]
    pub fn max_db(&self) -> f32 {
        lin_to_db(self.overall_max_lin as f64)
    }

    /// Decaying momentary true peak in dBTP.
    #[inline]
    pub fn momentary_db(&self) -> f32 {
        lin_to_db(self.momentary_lin as f64)
    }

    /// Per-channel maximum true peaks in dBTP.
    #[inline]
    pub fn per_channel_max_db(&self) -> &[f32; MAX_CHANNELS] {
        &self.per_ch_max_db
    }

    /// Active oversampling factor (1, 2, or 4).
    #[inline]
    pub fn oversampling_factor(&self) -> usize {
        self.factor
    }
}

impl Default for TruePeakMeter {
    fn default() -> Self {
        Self::new()
    }
}
