//! Spectral band energy and centroid aggregator fed from `SpectrumAnalyzer`'s power bins.
//!
//! Computes:
//! - 6 macro bands (Sub, Bass, Low-Mid, Mid, Presence, Air)
//! - 31 ISO 1/3-octave bands (20 Hz .. 20 kHz) for tilt, resonance, and band-limit checks
//! - Subsonic (< 30 Hz) and ultrasonic (> 20 kHz, when Nyquist > 22 kHz) energy
//! - Spectral centroid (Hz)
//!
//! Zero heap allocations after [`BandAnalyzer::prepare`].

/// Number of macro tonal-balance bands.
pub const MACRO_BANDS: usize = 6;

/// Number of ISO 1/3-octave bands (20 Hz .. 20 kHz).
pub const THIRD_OCT_BANDS: usize = 31;

/// Macro band edges in Hz: Sub, Bass, Low-Mid, Mid, Presence, Air.
pub const MACRO_EDGES_HZ: [(f32, f32); MACRO_BANDS] = [
    (20.0, 60.0),
    (60.0, 250.0),
    (250.0, 500.0),
    (500.0, 2_000.0),
    (2_000.0, 6_000.0),
    (6_000.0, 20_000.0),
];

/// Short display names for the 6 macro bands.
pub const MACRO_LABELS: [&str; MACRO_BANDS] = ["SUB", "BASS", "LMID", "MID", "PRES", "AIR"];

/// ISO 1/3-octave center frequencies from 20 Hz to 20 kHz.
pub const THIRD_OCT_CENTERS_HZ: [f32; THIRD_OCT_BANDS] = [
    20.0, 25.0, 31.5, 40.0, 50.0, 63.0, 80.0, 100.0, 125.0, 160.0, 200.0, 250.0, 315.0, 400.0,
    500.0, 630.0, 800.0, 1_000.0, 1_250.0, 1_600.0, 2_000.0, 2_500.0, 3_150.0, 4_000.0, 5_000.0,
    6_300.0, 8_000.0, 10_000.0, 12_500.0, 16_000.0, 20_000.0,
];

/// Spectral band summary for a 100 ms slot.
#[derive(Clone, Copy, Debug)]
pub struct BandSlot {
    /// Mean power per macro band in dBFS.
    pub bands_db: [f32; MACRO_BANDS],
    /// Mean power per ISO 1/3-octave band in dBFS.
    pub third_oct_db: [f32; THIRD_OCT_BANDS],
    /// Energy below 30 Hz in dBFS.
    pub sub_30_db: f32,
    /// Energy above 20 kHz in dBFS (`-inf` when sample rate <= 44.1 kHz).
    pub ultra_20k_db: f32,
    /// Spectral centroid in Hz.
    pub centroid_hz: f32,
}

impl Default for BandSlot {
    fn default() -> Self {
        Self {
            bands_db: [f32::NEG_INFINITY; MACRO_BANDS],
            third_oct_db: [f32::NEG_INFINITY; THIRD_OCT_BANDS],
            sub_30_db: f32::NEG_INFINITY,
            ultra_20k_db: f32::NEG_INFINITY,
            centroid_hz: 0.0,
        }
    }
}

#[inline]
fn pow_to_db(p: f64) -> f32 {
    if p <= 1e-18 {
        f32::NEG_INFINITY
    } else {
        (10.0 * p.log10()) as f32
    }
}

/// Zero-allocation band energy accumulator driven by FFT power spectra.
pub struct BandAnalyzer {
    sample_rate: f64,
    fft_size: usize,
    macro_ranges: [(usize, usize); MACRO_BANDS],
    third_ranges: [(usize, usize); THIRD_OCT_BANDS],
    sub30_range: (usize, usize),
    ultra20k_range: Option<(usize, usize)>,
    // Per-slot accumulators
    macro_acc: [f64; MACRO_BANDS],
    third_acc: [f64; THIRD_OCT_BANDS],
    sub30_acc: f64,
    ultra20k_acc: f64,
    centroid_acc: f64,
    frames_in_slot: u32,
    last_slot: BandSlot,
}

impl BandAnalyzer {
    /// Create a new band analyzer.
    pub fn new() -> Self {
        Self {
            sample_rate: 48_000.0,
            fft_size: 4096,
            macro_ranges: [(1, 1); MACRO_BANDS],
            third_ranges: [(1, 1); THIRD_OCT_BANDS],
            sub30_range: (1, 1),
            ultra20k_range: None,
            macro_acc: [0.0; MACRO_BANDS],
            third_acc: [0.0; THIRD_OCT_BANDS],
            sub30_acc: 0.0,
            ultra20k_acc: 0.0,
            centroid_acc: 0.0,
            frames_in_slot: 0,
            last_slot: BandSlot::default(),
        }
    }

    /// Precompute FFT bin ranges for `sample_rate` and `fft_size`.
    pub fn prepare(&mut self, sample_rate: f64, fft_size: usize) {
        self.sample_rate = sample_rate.max(8_000.0);
        self.fft_size = fft_size.max(64);
        let max_bin = self.fft_size / 2;
        let bin_hz = self.sample_rate / self.fft_size as f64;

        let hz_to_range = |f_lo: f64, f_hi: f64| -> (usize, usize) {
            let b0 = ((f_lo / bin_hz).floor() as usize).clamp(1, max_bin);
            let b1 = ((f_hi / bin_hz).ceil() as usize).clamp(b0, max_bin);
            (b0, b1)
        };

        for (i, &(lo, hi)) in MACRO_EDGES_HZ.iter().enumerate() {
            self.macro_ranges[i] = hz_to_range(lo as f64, hi as f64);
        }

        // 1/3-octave factor: 2^(1/6) ≈ 1.122462
        let half_third = 2.0_f64.powf(1.0 / 6.0);
        for (i, &fc) in THIRD_OCT_CENTERS_HZ.iter().enumerate() {
            let f_lo = fc as f64 / half_third;
            let f_hi = fc as f64 * half_third;
            self.third_ranges[i] = hz_to_range(f_lo, f_hi);
        }

        self.sub30_range = hz_to_range(5.0, 30.0);
        if self.sample_rate * 0.5 > 21_500.0 {
            let u0 = ((20_000.0 / bin_hz).ceil() as usize).clamp(1, max_bin);
            self.ultra20k_range = Some((u0, max_bin));
        } else {
            self.ultra20k_range = None;
        }
        self.reset();
    }

    /// Reset per-slot accumulators.
    pub fn reset(&mut self) {
        self.macro_acc = [0.0; MACRO_BANDS];
        self.third_acc = [0.0; THIRD_OCT_BANDS];
        self.sub30_acc = 0.0;
        self.ultra20k_acc = 0.0;
        self.centroid_acc = 0.0;
        self.frames_in_slot = 0;
        self.last_slot = BandSlot::default();
    }

    /// Accumulate one FFT power spectrum frame (zero allocations).
    pub fn push_power_frame(&mut self, mag_pow: &[f32], bin_hz: f32) {
        if mag_pow.len() < 4 {
            return;
        }
        let max_bin = mag_pow.len() - 1;

        for (i, &(b0, b1)) in self.macro_ranges.iter().enumerate() {
            let lo = b0.min(max_bin);
            let hi = b1.min(max_bin);
            let mut sum = 0.0f64;
            for &p in &mag_pow[lo..=hi] {
                sum += p as f64;
            }
            self.macro_acc[i] += sum;
        }

        for (i, &(b0, b1)) in self.third_ranges.iter().enumerate() {
            let lo = b0.min(max_bin);
            let hi = b1.min(max_bin);
            let mut sum = 0.0f64;
            for &p in &mag_pow[lo..=hi] {
                sum += p as f64;
            }
            // Mean power per bin in the 1/3-octave band so spectrum tilt matches FFT-bin slope
            let cnt = (hi - lo + 1) as f64;
            self.third_acc[i] += sum / cnt;
        }

        let (s0, s1) = (self.sub30_range.0.min(max_bin), self.sub30_range.1.min(max_bin));
        let mut sub_sum = 0.0f64;
        for &p in &mag_pow[s0..=s1] {
            sub_sum += p as f64;
        }
        self.sub30_acc += sub_sum;

        if let Some((u0, u1)) = self.ultra20k_range {
            let lo = u0.min(max_bin);
            let hi = u1.min(max_bin);
            let mut usum = 0.0f64;
            for &p in &mag_pow[lo..=hi] {
                usum += p as f64;
            }
            self.ultra20k_acc += usum;
        }

        // Spectral centroid over 20 Hz .. min(20 kHz, Nyquist)
        let mut num = 0.0f64;
        let mut den = 0.0f64;
        let k_max = ((20_000.0 / bin_hz.max(1e-3)).floor() as usize).min(max_bin);
        for k in 1..=k_max {
            let p = mag_pow[k] as f64;
            if p > 1e-18 {
                let mag = p.sqrt();
                num += (k as f64 * bin_hz as f64) * mag;
                den += mag;
            }
        }
        if den > 1e-12 {
            self.centroid_acc += num / den;
        }

        self.frames_in_slot = self.frames_in_slot.saturating_add(1);
    }

    /// Drain accumulated band metrics for the completed 100 ms slot.
    pub fn take_slot(&mut self) -> BandSlot {
        if self.frames_in_slot == 0 {
            return self.last_slot;
        }
        let inv = 1.0 / (self.frames_in_slot as f64);
        let mut out = BandSlot::default();
        for i in 0..MACRO_BANDS {
            out.bands_db[i] = pow_to_db(self.macro_acc[i] * inv);
            self.macro_acc[i] = 0.0;
        }
        for i in 0..THIRD_OCT_BANDS {
            out.third_oct_db[i] = pow_to_db(self.third_acc[i] * inv);
            self.third_acc[i] = 0.0;
        }
        out.sub_30_db = pow_to_db(self.sub30_acc * inv);
        out.ultra_20k_db = if self.ultra20k_range.is_some() {
            pow_to_db(self.ultra20k_acc * inv)
        } else {
            f32::NEG_INFINITY
        };
        out.centroid_hz = (self.centroid_acc * inv) as f32;

        self.sub30_acc = 0.0;
        self.ultra20k_acc = 0.0;
        self.centroid_acc = 0.0;
        self.frames_in_slot = 0;
        self.last_slot = out;
        out
    }
}

impl Default for BandAnalyzer {
    fn default() -> Self {
        Self::new()
    }
}
