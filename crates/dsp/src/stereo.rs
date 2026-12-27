//! Stereo & spatial phase correlation, balance, width, and vectorscope point decimation.
//!
//! For Ambisonics (IEM ACN/SN3D: W=0, Y=1, ...), synthesizes virtual stereo
//! `L = W + Y, R = W - Y` so the vectorscope and correlation meter work seamlessly.

use crate::layout::ChannelLayout;

/// Maximum vectorscope points emitted per frame.
pub const MAX_VEC_POINTS: usize = 2048;

/// A single 45-degree rotated M/S point for the phosphor vectorscope, in `[-1, 1]`.
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct VecPoint {
    /// Side axis `(L - R) / sqrt(2)`.
    pub x: f32,
    /// Mid axis `(L + R) / sqrt(2)`.
    pub y: f32,
}

/// Instantaneous stereo / spatial metrics.
#[derive(Clone, Copy, Debug, Default)]
pub struct StereoMetrics {
    /// Pearson phase correlation in `[-1.0, +1.0]` (~300 ms exponential window).
    pub correlation: f32,
    /// L/R balance in `[-1.0, +1.0]` (`-1` = hard left, `+1` = hard right).
    pub balance: f32,
    /// Perceived stereo width in `[0.0, 1.0]`.
    pub width: f32,
}

/// Stereo / spatial analyzer.
pub struct StereoAnalyzer {
    layout: ChannelLayout,
    alpha: f64,
    sum_lr: f64,
    sum_ll: f64,
    sum_rr: f64,
    decim_counter: usize,
    decim_step: usize,
    metrics: StereoMetrics,
}

impl StereoAnalyzer {
    /// Create a new stereo analyzer.
    pub fn new() -> Self {
        Self {
            layout: ChannelLayout::Stereo,
            alpha: 0.0001,
            sum_lr: 0.0,
            sum_ll: 0.0,
            sum_rr: 0.0,
            decim_counter: 0,
            decim_step: 1,
            metrics: StereoMetrics::default(),
        }
    }

    /// Configure sample rate and channel layout.
    pub fn prepare(&mut self, sample_rate: f64, layout: ChannelLayout) {
        let fs = sample_rate.max(8_000.0);
        self.layout = layout;
        // 300 ms exponential smoothing window
        self.alpha = 1.0 - (-1.0 / (fs * 0.3)).exp();
        self.decim_step = ((fs / 24_000.0).round() as usize).max(1);
        self.sum_lr = 0.0;
        self.sum_ll = 0.0;
        self.sum_rr = 0.0;
        self.decim_counter = 0;
        self.metrics = StereoMetrics::default();
    }

    /// Process interleaved samples and optionally append decimated vectorscope points.
    pub fn process_interleaved(
        &mut self,
        samples: &[f32],
        channels: usize,
        mut points_out: Option<&mut Vec<VecPoint>>,
    ) {
        let frames = samples.len() / channels;
        let (l_idx, r_idx) = self.layout.stereo_pair();
        let is_ambi = self.layout.is_ambisonics() && channels >= 2;
        let alpha = self.alpha;
        let one_minus_alpha = 1.0 - alpha;
        const INV_SQRT2: f32 = std::f32::consts::FRAC_1_SQRT_2;

        for f in 0..frames {
            let base = f * channels;
            let (l, r) = if is_ambi {
                let w = samples[base];
                let y = samples[base + 1];
                ((w + y) * INV_SQRT2, (w - y) * INV_SQRT2)
            } else if l_idx < channels && r_idx < channels {
                (samples[base + l_idx], samples[base + r_idx])
            } else {
                (samples[base], samples[base])
            };

            let ld = l as f64;
            let rd = r as f64;
            self.sum_lr = one_minus_alpha * self.sum_lr + alpha * (ld * rd);
            self.sum_ll = one_minus_alpha * self.sum_ll + alpha * (ld * ld);
            self.sum_rr = one_minus_alpha * self.sum_rr + alpha * (rd * rd);

            self.decim_counter += 1;
            if self.decim_counter >= self.decim_step {
                self.decim_counter = 0;
                if let Some(pts) = points_out.as_deref_mut() {
                    if pts.len() < pts.capacity() && pts.len() < MAX_VEC_POINTS {
                        pts.push(VecPoint {
                            x: (l - r) * INV_SQRT2,
                            y: (l + r) * INV_SQRT2,
                        });
                    }
                }
            }
        }

        let denom = (self.sum_ll * self.sum_rr).sqrt();
        let corr = if denom > 1e-18 {
            (self.sum_lr / denom).clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let energy_sum = self.sum_ll + self.sum_rr;
        let bal = if energy_sum > 1e-18 {
            ((self.sum_rr - self.sum_ll) / energy_sum).clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let width = ((1.0 - corr) * 0.5).clamp(0.0, 1.0);
        self.metrics = StereoMetrics {
            correlation: corr as f32,
            balance: bal as f32,
            width: width as f32,
        };
    }

    /// Current stereo / spatial metrics.
    #[inline]
    pub fn metrics(&self) -> StereoMetrics {
        self.metrics
    }
}

impl Default for StereoAnalyzer {
    fn default() -> Self {
        Self::new()
    }
}
