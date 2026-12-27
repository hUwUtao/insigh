//! ITU-R BS.1770-4 K-weighting biquad cascade (pre-filter high-shelf + RLB high-pass).
//!
//! Coefficients are derived analytically for any sample rate via the bilinear
//! transform formulas from ITU-R BS.1770-4 (exact match at 48 kHz, accurate across
//! 8 kHz–768 kHz). Clean MIT/Apache implementation.

use crate::layout::MAX_CHANNELS;
use std::f64::consts::PI;

#[derive(Clone, Copy, Debug, Default)]
struct BiquadCoeffs {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

#[derive(Clone, Copy, Debug, Default)]
struct BiquadState {
    z1: f64,
    z2: f64,
}

impl BiquadState {
    #[inline]
    fn process(&mut self, c: &BiquadCoeffs, x: f64) -> f64 {
        let y = c.b0 * x + self.z1;
        self.z1 = c.b1 * x - c.a1 * y + self.z2;
        self.z2 = c.b2 * x - c.a2 * y;
        y
    }

    #[inline]
    fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }
}

/// Multi-channel K-weighting filter bank.
pub struct KWeightFilter {
    stage1: BiquadCoeffs, // High-shelf acoustic head model
    stage2: BiquadCoeffs, // RLB high-pass filter
    state1: [BiquadState; MAX_CHANNELS],
    state2: [BiquadState; MAX_CHANNELS],
}

impl KWeightFilter {
    /// Create a new filter bank (call [`Self::prepare`] before use).
    pub fn new() -> Self {
        let mut f = Self {
            stage1: BiquadCoeffs::default(),
            stage2: BiquadCoeffs::default(),
            state1: [BiquadState::default(); MAX_CHANNELS],
            state2: [BiquadState::default(); MAX_CHANNELS],
        };
        f.prepare(48_000.0);
        f
    }

    /// Compute K-weighting coefficients for `sample_rate` and reset states.
    pub fn prepare(&mut self, sample_rate: f64) {
        let fs = sample_rate.max(8_000.0);

        // Stage 1: pre-filter high-shelf (f0 = 1681.974450955533, G = 3.999843853973347 dB, Q = 0.7071752369554196)
        let db = 3.999_843_853_973_347_f64;
        let f0 = 1681.974_450_955_533_f64;
        let q = 0.707_175_236_955_419_6_f64;
        let k = (PI * f0 / fs).tan();
        let vh = 10.0_f64.powf(db / 20.0);
        let vb = vh.powf(0.499_666_774_154_541_6);
        let a0 = 1.0 + k / q + k * k;
        self.stage1 = BiquadCoeffs {
            b0: (vh + vb * k / q + k * k) / a0,
            b1: 2.0 * (k * k - vh) / a0,
            b2: (vh - vb * k / q + k * k) / a0,
            a1: 2.0 * (k * k - 1.0) / a0,
            a2: (1.0 - k / q + k * k) / a0,
        };

        // Stage 2: RLB weighting high-pass (f0 = 38.13547087602444, Q = 0.5003270373238773)
        let f0 = 38.135_470_876_024_44_f64;
        let q = 0.500_327_037_323_877_3_f64;
        let k = (PI * f0 / fs).tan();
        let a0 = 1.0 + k / q + k * k;
        self.stage2 = BiquadCoeffs {
            b0: 1.0 / a0,
            b1: -2.0 / a0,
            b2: 1.0 / a0,
            a1: 2.0 * (k * k - 1.0) / a0,
            a2: (1.0 - k / q + k * k) / a0,
        };

        self.reset();
    }

    /// Clear filter delay lines.
    pub fn reset(&mut self) {
        for s in &mut self.state1 {
            s.reset();
        }
        for s in &mut self.state2 {
            s.reset();
        }
    }

    /// Filter a single sample on channel `ch` (`ch < MAX_CHANNELS`).
    #[inline]
    pub fn process_sample(&mut self, ch: usize, x: f64) -> f64 {
        let s1 = self.state1[ch].process(&self.stage1, x);
        self.state2[ch].process(&self.stage2, s1)
    }
}

impl Default for KWeightFilter {
    fn default() -> Self {
        Self::new()
    }
}
