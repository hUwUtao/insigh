//! Band-limited low-end stereo correlation and Mid/Side ratio analyzer (< 150 Hz).
//!
//! Uses a 4th-order Linkwitz-Riley low-pass filter (two cascaded 2nd-order Butterworth
//! biquads at 150 Hz) on L and R to detect out-of-phase or overly wide bass that causes
//! mono-collapse, club-PA cancellation, or vinyl-cutting lathe issues.

use crate::layout::ChannelLayout;
use std::f64::consts::{FRAC_1_SQRT_2, PI};

/// Cutoff frequency for low-end mono compatibility check (Hz).
pub const LOW_END_CUTOFF_HZ: f64 = 150.0;

#[derive(Clone, Copy, Debug, Default)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl Biquad {
    fn butterworth_lp(fs: f64, fc: f64) -> Self {
        let w0 = 2.0 * PI * (fc / fs.max(8_000.0)).clamp(1e-4, 0.45);
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = sin_w0 / (2.0 * FRAC_1_SQRT_2); // Q = 1/sqrt(2)

        let a0 = 1.0 + alpha;
        let b0 = ((1.0 - cos_w0) * 0.5) / a0;
        let b1 = (1.0 - cos_w0) / a0;
        let b2 = b0;
        let a1 = (-2.0 * cos_w0) / a0;
        let a2 = (1.0 - alpha) / a0;
        Self {
            b0,
            b1,
            b2,
            a1,
            a2,
            z1: 0.0,
            z2: 0.0,
        }
    }

    #[inline]
    fn process(&mut self, x: f64) -> f64 {
        // Transposed Direct Form II
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }

    fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }
}

/// Low-end stereo metrics for a 100 ms slot.
#[derive(Clone, Copy, Debug)]
pub struct LowEndMetrics {
    /// Phase correlation below 150 Hz in `[-1.0, +1.0]`.
    pub corr_low: f32,
    /// Side-to-Mid energy ratio below 150 Hz in dB (`-inf` = pure mono, `0` = equal S/M).
    pub side_low_db: f32,
}

impl Default for LowEndMetrics {
    fn default() -> Self {
        Self {
            corr_low: 1.0,
            side_low_db: f32::NEG_INFINITY,
        }
    }
}

/// 4th-order Linkwitz-Riley low-end stereo analyzer.
pub struct LowEndAnalyzer {
    layout: ChannelLayout,
    lp_l: [Biquad; 2],
    lp_r: [Biquad; 2],
    alpha: f64,
    sum_lr: f64,
    sum_ll: f64,
    sum_rr: f64,
    sum_mid: f64,
    sum_side: f64,
    metrics: LowEndMetrics,
}

impl LowEndAnalyzer {
    /// Create an unprepared low-end stereo analyzer.
    pub fn new() -> Self {
        Self {
            layout: ChannelLayout::Stereo,
            lp_l: [Biquad::default(); 2],
            lp_r: [Biquad::default(); 2],
            alpha: 0.0001,
            sum_lr: 0.0,
            sum_ll: 0.0,
            sum_rr: 0.0,
            sum_mid: 0.0,
            sum_side: 0.0,
            metrics: LowEndMetrics::default(),
        }
    }

    /// Configure sample rate and channel layout, resetting filter state.
    pub fn prepare(&mut self, sample_rate: f64, layout: ChannelLayout) {
        let fs = sample_rate.max(8_000.0);
        self.layout = layout;
        let bq = Biquad::butterworth_lp(fs, LOW_END_CUTOFF_HZ);
        self.lp_l = [bq, bq];
        self.lp_r = [bq, bq];
        // 300 ms smoothing window
        self.alpha = 1.0 - (-1.0 / (fs * 0.3)).exp();
        self.reset();
    }

    /// Reset filter delay lines and accumulators.
    pub fn reset(&mut self) {
        for b in &mut self.lp_l {
            b.reset();
        }
        for b in &mut self.lp_r {
            b.reset();
        }
        self.sum_lr = 0.0;
        self.sum_ll = 0.0;
        self.sum_rr = 0.0;
        self.sum_mid = 0.0;
        self.sum_side = 0.0;
        self.metrics = LowEndMetrics::default();
    }

    /// Process a single interleaved frame (`frame.len() >= channels`).
    #[inline]
    pub fn process_frame(&mut self, frame: &[f32]) {
        let channels = frame.len();
        if channels == 0 {
            return;
        }
        let (l_idx, r_idx) = self.layout.stereo_pair();
        let is_ambi = self.layout.is_ambisonics() && channels >= 2;
        let (l, r) = if is_ambi {
            let w = frame[0] as f64;
            let y = frame[1] as f64;
            ((w + y) * FRAC_1_SQRT_2, (w - y) * FRAC_1_SQRT_2)
        } else if l_idx < channels && r_idx < channels && l_idx != r_idx {
            (frame[l_idx] as f64, frame[r_idx] as f64)
        } else {
            let m = frame[0] as f64;
            (m, m)
        };

        let yl0 = self.lp_l[0].process(l);
        let yl = self.lp_l[1].process(yl0);
        let yr0 = self.lp_r[0].process(r);
        let yr = self.lp_r[1].process(yr0);

        let mid = (yl + yr) * FRAC_1_SQRT_2;
        let side = (yl - yr) * FRAC_1_SQRT_2;

        let a = self.alpha;
        let oma = 1.0 - a;
        self.sum_lr = oma * self.sum_lr + a * (yl * yr);
        self.sum_ll = oma * self.sum_ll + a * (yl * yl);
        self.sum_rr = oma * self.sum_rr + a * (yr * yr);
        self.sum_mid = oma * self.sum_mid + a * (mid * mid);
        self.sum_side = oma * self.sum_side + a * (side * side);
    }

    /// Compute and return current low-end stereo metrics.
    pub fn metrics(&mut self) -> LowEndMetrics {
        let denom = (self.sum_ll * self.sum_rr).sqrt();
        let corr = if denom > 1e-14 {
            (self.sum_lr / denom).clamp(-1.0, 1.0)
        } else {
            1.0
        };
        let side_db = if self.sum_mid > 1e-14 {
            if self.sum_side <= 1e-18 {
                f32::NEG_INFINITY
            } else {
                (10.0 * (self.sum_side / self.sum_mid).log10()) as f32
            }
        } else {
            f32::NEG_INFINITY
        };
        self.metrics = LowEndMetrics {
            corr_low: corr as f32,
            side_low_db: side_db,
        };
        self.metrics
    }
}

impl Default for LowEndAnalyzer {
    fn default() -> Self {
        Self::new()
    }
}
