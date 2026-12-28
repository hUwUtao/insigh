//! Real-FFT spectrum analyzer with log-frequency display mapping and spectrogram row emission.

use crate::spectrogram::{SPECTROGRAM_WIDTH, SpectrogramRow};
use realfft::{RealFftPlanner, RealToComplex, num_complex::Complex};
use std::f32::consts::PI;
use std::sync::Arc;

/// Default number of log-spaced display bins in a [`SpectrumFrame`].
pub const DISPLAY_BINS: usize = 512;

/// Selectable FFT sizes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FftSize {
    /// 2048 samples (~42 ms at 48 kHz).
    N2048,
    /// 4096 samples (~85 ms at 48 kHz).
    #[default]
    N4096,
    /// 8192 samples (~170 ms at 48 kHz).
    N8192,
    /// 16384 samples (~341 ms at 48 kHz).
    N16384,
    /// 32768 samples (~682 ms at 48 kHz).
    N32768,
}

impl FftSize {
    /// Number of time-domain samples in the FFT.
    #[inline]
    pub const fn samples(self) -> usize {
        match self {
            Self::N2048 => 2048,
            Self::N4096 => 4096,
            Self::N8192 => 8192,
            Self::N16384 => 16_384,
            Self::N32768 => 32_768,
        }
    }

    /// Short display label.
    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::N2048 => "2048",
            Self::N4096 => "4096",
            Self::N8192 => "8192",
            Self::N16384 => "16k",
            Self::N32768 => "32k",
        }
    }

    /// Cycle to the next FFT size.
    #[inline]
    pub const fn next(self) -> Self {
        match self {
            Self::N2048 => Self::N4096,
            Self::N4096 => Self::N8192,
            Self::N8192 => Self::N16384,
            Self::N16384 => Self::N32768,
            Self::N32768 => Self::N2048,
        }
    }

    /// Cycle to the previous FFT size.
    #[inline]
    pub const fn prev(self) -> Self {
        match self {
            Self::N2048 => Self::N32768,
            Self::N4096 => Self::N2048,
            Self::N8192 => Self::N4096,
            Self::N16384 => Self::N8192,
            Self::N32768 => Self::N16384,
        }
    }
}

/// Frequency axis mapping for spectrum and spectrogram displays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FreqScale {
    /// Logarithmic (perceptual pitch/octave spacing).
    #[default]
    Log,
    /// Linear (equal Hz spacing).
    Linear,
}

impl FreqScale {
    /// Short display label.
    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Log => "LOG",
            Self::Linear => "LIN",
        }
    }

    /// Toggle between Log and Linear.
    #[inline]
    pub const fn toggle(self) -> Self {
        match self {
            Self::Log => Self::Linear,
            Self::Linear => Self::Log,
        }
    }
}

/// Selectable spectrum falloff / peak-hold decay rate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum DecayRate {
    /// Instantaneous (minimal smoothing).
    Fast,
    /// Balanced mastering/mixing response (default).
    #[default]
    Medium,
    /// Slow silky visual falloff.
    Slow,
    /// Very slow long-term averaging feel.
    VerySlow,
}

impl DecayRate {
    /// `(attack_coeff, release_coeff, hold_decay_per_hop)` triple.
    #[inline]
    pub const fn coeffs(self) -> (f32, f32, f32) {
        match self {
            Self::Fast => (0.55, 0.28, 0.010),
            Self::Medium => (0.32, 0.12, 0.0032),
            Self::Slow => (0.18, 0.055, 0.0014),
            Self::VerySlow => (0.09, 0.025, 0.0005),
        }
    }

    /// Short display label.
    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Fast => "FAST",
            Self::Medium => "MED",
            Self::Slow => "SLOW",
            Self::VerySlow => "LONG",
        }
    }

    /// Cycle to the next decay rate.
    #[inline]
    pub const fn next(self) -> Self {
        match self {
            Self::Fast => Self::Medium,
            Self::Medium => Self::Slow,
            Self::Slow => Self::VerySlow,
            Self::VerySlow => Self::Fast,
        }
    }

    /// Cycle to the previous decay rate.
    #[inline]
    pub const fn prev(self) -> Self {
        match self {
            Self::Fast => Self::VerySlow,
            Self::Medium => Self::Fast,
            Self::Slow => Self::Medium,
            Self::VerySlow => Self::Slow,
        }
    }
}

/// FFT window function.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum WindowKind {
    /// Hann window (balanced resolution/leakage).
    #[default]
    Hann,
    /// Hamming window (slightly narrower main lobe).
    Hamming,
    /// 4-term Blackman-Harris window (very low sidelobes).
    BlackmanHarris,
    /// Flat-top window (best amplitude accuracy).
    FlatTop,
}

impl WindowKind {
    /// Short display label.
    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Hann => "HANN",
            Self::Hamming => "HAMMING",
            Self::BlackmanHarris => "BLK-HAR",
            Self::FlatTop => "FLATTOP",
        }
    }

    /// Cycle to the next window function.
    #[inline]
    pub const fn next(self) -> Self {
        match self {
            Self::Hann => Self::Hamming,
            Self::Hamming => Self::BlackmanHarris,
            Self::BlackmanHarris => Self::FlatTop,
            Self::FlatTop => Self::Hann,
        }
    }

    /// Cycle to the previous window function.
    #[inline]
    pub const fn prev(self) -> Self {
        match self {
            Self::Hann => Self::FlatTop,
            Self::Hamming => Self::Hann,
            Self::BlackmanHarris => Self::Hamming,
            Self::FlatTop => Self::BlackmanHarris,
        }
    }
}

/// Spectral transform / Fourier algorithm mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TransformMode {
    /// Standard STFT (uniform bin width real-FFT).
    #[default]
    Fft,
    /// Constant-Q-style logarithmic Gaussian kernel transform (showcqt-inspired, crisp bass pitch).
    Cqt,
    /// Power Spectral Density (`+3 dB/oct` pink-flat energy density weighting).
    Psd,
    /// Enhanced peak-preserving high-contrast magnitude transform.
    Harmonic,
}

impl TransformMode {
    /// Short display label.
    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Fft => "STFT",
            Self::Cqt => "CQT",
            Self::Psd => "PSD",
            Self::Harmonic => "HARM",
        }
    }

    /// Cycle to the next Fourier / spectral transform mode.
    #[inline]
    pub const fn next(self) -> Self {
        match self {
            Self::Fft => Self::Cqt,
            Self::Cqt => Self::Psd,
            Self::Psd => Self::Harmonic,
            Self::Harmonic => Self::Fft,
        }
    }

    /// Cycle to the previous Fourier / spectral transform mode.
    #[inline]
    pub const fn prev(self) -> Self {
        match self {
            Self::Fft => Self::Harmonic,
            Self::Cqt => Self::Fft,
            Self::Psd => Self::Cqt,
            Self::Harmonic => Self::Psd,
        }
    }
}

/// Multi-channel downmix mode for spectral analysis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AnalysisMode {
    /// Equal-power sum across channels (W for Ambisonics IEM).
    #[default]
    Mono,
    /// Mid channel `(L + R) / sqrt(2)`.
    Mid,
    /// Side channel `(L - R) / sqrt(2)`.
    Side,
    /// Per-sample max-magnitude envelope across channels.
    Peak,
}

impl AnalysisMode {
    /// Short display label.
    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Mono => "MONO",
            Self::Mid => "MID",
            Self::Side => "SIDE",
            Self::Peak => "PEAK",
        }
    }

    /// Cycle to the next analysis mode.
    #[inline]
    pub const fn next(self) -> Self {
        match self {
            Self::Mono => Self::Mid,
            Self::Mid => Self::Side,
            Self::Side => Self::Peak,
            Self::Peak => Self::Mono,
        }
    }

    /// Cycle to the previous analysis mode.
    #[inline]
    pub const fn prev(self) -> Self {
        match self {
            Self::Mono => Self::Peak,
            Self::Mid => Self::Mono,
            Self::Side => Self::Mid,
            Self::Peak => Self::Side,
        }
    }
}

/// Log-frequency mapped spectrum snapshot ready for GPU upload.
#[derive(Clone, Debug)]
pub struct SpectrumFrame {
    /// Normalized magnitudes `[0.0, 1.0]` mapped to `[db_floor, db_ceil]`.
    pub bins: Vec<f32>,
    /// Peak-hold normalized magnitudes `[0.0, 1.0]`.
    pub hold: Vec<f32>,
    /// Active sample rate.
    pub sample_rate: f64,
    /// Minimum frequency represented (Hz).
    pub min_freq: f32,
    /// Maximum frequency represented (Hz).
    pub max_freq: f32,
    /// Monotonic frame sequence counter.
    pub seq: u64,
}

impl SpectrumFrame {
    /// Allocate a spectrum frame of `num_bins` bins.
    pub fn new(num_bins: usize) -> Self {
        Self {
            bins: vec![0.0; num_bins],
            hold: vec![0.0; num_bins],
            sample_rate: 48_000.0,
            min_freq: 20.0,
            max_freq: 20_000.0,
            seq: 0,
        }
    }
}

impl Default for SpectrumFrame {
    fn default() -> Self {
        Self::new(DISPLAY_BINS)
    }
}

#[derive(Clone, Copy, Debug)]
struct BinMap {
    i0: usize,
    i1: usize,
    frac: f32,
    fc: f32,
    tilt_oct: f32,
}

/// Pure-Rust FFT spectrum + spectrogram row analyzer.
pub struct SpectrumAnalyzer {
    fft: Option<Arc<dyn RealToComplex<f32>>>,
    fft_size: usize,
    hop_size: usize,
    sample_rate: f64,
    window: Vec<f32>,
    window_sum: f32,
    input_ring: Vec<f32>,
    write_pos: usize,
    since_hop: usize,
    fft_in: Vec<f32>,
    fft_out: Vec<Complex<f32>>,
    fft_scratch: Vec<Complex<f32>>,
    mag_pow: Vec<f32>,
    display_bins: usize,
    freq_scale: FreqScale,
    transform_mode: TransformMode,
    disp_lut: Vec<BinMap>,
    row_lut: Vec<BinMap>,
    display_norm: Vec<f32>,
    display_hold: Vec<f32>,
    db_floor: f32,
    db_ceil: f32,
    tilt_db_per_oct: f32,
    attack: f32,
    release: f32,
    hold_decay: f32,
    seq: u64,
    row_scratch: SpectrogramRow,
}

impl SpectrumAnalyzer {
    /// Create an unprepared spectrum analyzer.
    pub fn new() -> Self {
        Self {
            fft: None,
            fft_size: 4096,
            hop_size: 1024,
            sample_rate: 48_000.0,
            window: Vec::new(),
            window_sum: 1.0,
            input_ring: Vec::new(),
            write_pos: 0,
            since_hop: 0,
            fft_in: Vec::new(),
            fft_out: Vec::new(),
            fft_scratch: Vec::new(),
            mag_pow: Vec::new(),
            display_bins: DISPLAY_BINS,
            freq_scale: FreqScale::Log,
            transform_mode: TransformMode::Fft,
            disp_lut: Vec::new(),
            row_lut: Vec::new(),
            display_norm: Vec::new(),
            display_hold: Vec::new(),
            db_floor: -96.0,
            db_ceil: 0.0,
            tilt_db_per_oct: 0.0,
            attack: 0.32,
            release: 0.12,
            hold_decay: 0.0032,
            seq: 0,
            row_scratch: SpectrogramRow::default(),
        }
    }

    /// Pre-allocate all FFT buffers and window coefficients.
    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        sample_rate: f64,
        fft_size: FftSize,
        window_kind: WindowKind,
        overlap: f32,
        display_bins: usize,
        db_floor: f32,
        db_ceil: f32,
        tilt_db_per_oct: f32,
    ) {
        let n = fft_size.samples();
        self.fft_size = n;
        self.sample_rate = sample_rate.max(8_000.0);
        // Decouple visual update cadence from FFT size: target ~60 Hz (~800 samples at 48 kHz)
        // so 16k/32k FFTs update just as smoothly as 2048/4096.
        let target_hop = (self.sample_rate / 60.0).round() as usize;
        let ov = overlap.clamp(0.0, 0.95);
        let overlap_hop = ((n as f32) * (1.0 - ov)).round().max(256.0) as usize;
        self.hop_size = target_hop.min(overlap_hop).clamp(256, 1024);
        self.display_bins = display_bins.max(32);
        self.db_floor = db_floor;
        self.db_ceil = db_ceil.max(db_floor + 6.0);
        self.tilt_db_per_oct = tilt_db_per_oct;

        let mut planner = RealFftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(n);
        let scratch_len = fft.get_scratch_len();
        self.fft_out.resize(n / 2 + 1, Complex::new(0.0, 0.0));
        self.fft_scratch.resize(scratch_len, Complex::new(0.0, 0.0));
        self.fft = Some(fft);

        self.window.resize(n, 0.0);
        let mut w_sum = 0.0f32;
        let denom = (n - 1) as f32;
        for (i, w) in self.window.iter_mut().enumerate() {
            let phase = 2.0 * PI * (i as f32) / denom;
            *w = match window_kind {
                WindowKind::Hann => 0.5 * (1.0 - phase.cos()),
                WindowKind::Hamming => 0.54 - 0.46 * phase.cos(),
                WindowKind::BlackmanHarris => {
                    0.35875 - 0.48829 * phase.cos() + 0.14128 * (2.0 * phase).cos()
                        - 0.01168 * (3.0 * phase).cos()
                }
                WindowKind::FlatTop => {
                    0.21557895 - 0.41663158 * phase.cos() + 0.277263158 * (2.0 * phase).cos()
                        - 0.083578947 * (3.0 * phase).cos()
                        + 0.006947368 * (4.0 * phase).cos()
                }
            };
            w_sum += *w;
        }
        self.window_sum = w_sum.max(1.0);

        self.input_ring.clear();
        self.input_ring.resize(n, 0.0);
        self.fft_in.resize(n, 0.0);
        self.mag_pow.resize(n / 2 + 1, 0.0);
        self.display_norm.clear();
        self.display_norm.resize(self.display_bins, 0.0);
        self.display_hold.clear();
        self.display_hold.resize(self.display_bins, 0.0);
        self.write_pos = 0;
        self.since_hop = 0;
        self.seq = 0;
        self.rebuild_luts();
    }

    fn rebuild_luts(&mut self) {
        if self.mag_pow.is_empty() {
            return;
        }
        let bin_hz = (self.sample_rate as f32) / (self.fft_size as f32);
        let min_f = 20.0f32;
        let max_f = (self.sample_rate * 0.5).min(20_000.0) as f32;
        let log_min = min_f.ln();
        let log_span = (max_f.ln() - log_min).max(1e-4);
        let lin_span = (max_f - min_f).max(1.0);
        let max_bin = self.mag_pow.len() - 1;
        let ref_freq = 1000.0f32;

        let build = |count: usize, scale: FreqScale| -> Vec<BinMap> {
            let mut lut = Vec::with_capacity(count);
            for i in 0..count {
                let t0 = (i as f32) / (count as f32);
                let t1 = ((i + 1) as f32) / (count as f32);
                let (f0, f1) = match scale {
                    FreqScale::Log => (
                        (log_min + t0 * log_span).exp(),
                        (log_min + t1 * log_span).exp(),
                    ),
                    FreqScale::Linear => (min_f + t0 * lin_span, min_f + t1 * lin_span),
                };
                let fc = (f0 + f1) * 0.5;
                let b0 = (f0 / bin_hz).clamp(0.0, max_bin as f32);
                let b1 = (f1 / bin_hz).clamp(0.0, max_bin as f32);
                let i0 = b0.floor() as usize;
                let i1 = (b1.ceil() as usize).min(max_bin);
                let frac = b0 - (i0 as f32);
                let tilt_oct = if fc > 0.0 { (fc / ref_freq).log2() } else { 0.0 };
                lut.push(BinMap {
                    i0,
                    i1,
                    frac,
                    fc,
                    tilt_oct,
                });
            }
            lut
        };

        self.disp_lut = build(self.display_bins, self.freq_scale);
        self.row_lut = build(SPECTROGRAM_WIDTH, self.freq_scale);
    }

    /// Switch Fourier / spectral transform algorithm (`STFT` / `CQT` / `PSD` / `HARM`).
    #[inline]
    pub fn set_transform_mode(&mut self, mode: TransformMode) {
        self.transform_mode = mode;
    }

    /// Switch frequency axis mapping between logarithmic and linear.
    #[inline]
    pub fn set_freq_scale(&mut self, scale: FreqScale) {
        if self.freq_scale != scale {
            self.freq_scale = scale;
            self.rebuild_luts();
        }
    }

    /// Set spectrum attack, release, and peak-hold decay rate.
    #[inline]
    pub fn set_decay_rate(&mut self, rate: DecayRate) {
        let (atk, rel, hold) = rate.coeffs();
        self.attack = atk;
        self.release = rel;
        self.hold_decay = hold;
    }

    /// Feed mono samples; updates `spectrum_out` and invokes `on_row` on each completed FFT hop.
    pub fn process_mono(
        &mut self,
        mono: &[f32],
        spectrum_out: Option<&mut SpectrumFrame>,
        on_row: Option<&mut dyn FnMut(&SpectrogramRow)>,
    ) {
        self.process_mono_with_power(mono, spectrum_out, on_row, None);
    }

    /// Feed mono samples, also invoking `on_power(&mag_pow, bin_hz)` on each completed FFT hop.
    pub fn process_mono_with_power(
        &mut self,
        mono: &[f32],
        mut spectrum_out: Option<&mut SpectrumFrame>,
        mut on_row: Option<&mut dyn FnMut(&SpectrogramRow)>,
        mut on_power: Option<&mut dyn FnMut(&[f32], f32)>,
    ) {
        if self.fft.is_none() || self.input_ring.is_empty() {
            return;
        }
        let n = self.fft_size;
        let bin_hz = (self.sample_rate as f32) / (n as f32);
        for &s in mono {
            self.input_ring[self.write_pos] = s;
            self.write_pos += 1;
            if self.write_pos >= n {
                self.write_pos = 0;
            }
            self.since_hop += 1;
            if self.since_hop >= self.hop_size {
                self.since_hop = 0;
                self.compute_frame();
                if let Some(cb) = on_power.as_deref_mut() {
                    cb(&self.mag_pow, bin_hz);
                }
                if let Some(out) = spectrum_out.as_deref_mut() {
                    if out.bins.len() != self.display_norm.len() {
                        out.bins.resize(self.display_norm.len(), 0.0);
                        out.hold.resize(self.display_hold.len(), 0.0);
                    }
                    out.bins.copy_from_slice(&self.display_norm);
                    out.hold.copy_from_slice(&self.display_hold);
                    out.sample_rate = self.sample_rate;
                    out.min_freq = 20.0;
                    out.max_freq = (self.sample_rate * 0.5).min(20_000.0) as f32;
                    out.seq = self.seq;
                }
                if let Some(cb) = on_row.as_deref_mut() {
                    self.fill_spectrogram_row();
                    cb(&self.row_scratch);
                }
            }
        }
    }

    fn compute_frame(&mut self) {
        let Some(fft) = &self.fft else { return };
        let n = self.fft_size;
        let start = self.write_pos;
        let first = n - start;
        for i in 0..first {
            self.fft_in[i] = self.input_ring[start + i] * self.window[i];
        }
        for i in 0..start {
            self.fft_in[first + i] = self.input_ring[i] * self.window[first + i];
        }

        let _ = fft.process_with_scratch(&mut self.fft_in, &mut self.fft_out, &mut self.fft_scratch);

        // Coherent gain compensation squared (for power spectrum: zero sqrt, zero log10 in hot loop!)
        let norm_scale = 2.0 / self.window_sum;
        let norm_scale_sq = norm_scale * norm_scale;
        let bin_hz = (self.sample_rate as f32) / (n as f32);
        let tilt = self.tilt_db_per_oct;
        let is_psd = self.transform_mode == TransformMode::Psd;

        for (k, c) in self.fft_out.iter().enumerate() {
            self.mag_pow[k] = (c.re * c.re + c.im * c.im) * norm_scale_sq;
        }

        // Map to display bins using precomputed LUT (zero exp()/ln()/log2() per hop!)
        let inv_db_span = 1.0 / (self.db_ceil - self.db_floor).max(1.0);
        let max_bin = self.mag_pow.len() - 1;
        let num_out = self.disp_lut.len().min(self.display_norm.len());

        for i in 0..num_out {
            let m = self.disp_lut[i];
            let i0 = m.i0;
            let i1 = m.i1;

            let mut db = match self.transform_mode {
                TransformMode::Cqt => {
                    // Constant-Q Gaussian kernel over linear power bins (zero powf(), bounded width).
                    let bw = (m.fc / 18.0).max(bin_hz * 0.65);
                    let kc = m.fc / bin_hz;
                    let half = ((bw * 2.0) / bin_hz).ceil().clamp(1.0, 24.0) as isize;
                    let lo = (kc.floor() as isize - half).max(1) as usize;
                    let hi = (kc.ceil() as isize + half).min(max_bin as isize) as usize;
                    let inv_var = 0.5 / (bw / bin_hz).max(0.5).powi(2);
                    let mut psum = 0.0f32;
                    let mut wsum = 0.0f32;
                    for k in lo..=hi {
                        let d = k as f32 - kc;
                        let w = (-d * d * inv_var).exp();
                        psum += self.mag_pow[k] * w;
                        wsum += w;
                    }
                    if wsum > 1e-8 && psum > 1e-20 {
                        10.0 * (psum / wsum).log10()
                    } else {
                        self.db_floor
                    }
                }
                TransformMode::Harmonic => {
                    let mut peak = self.mag_pow[i0];
                    let mut sum = 0.0f32;
                    let cnt = (i1 - i0 + 1) as f32;
                    for &p in &self.mag_pow[i0..=i1] {
                        if p > peak {
                            peak = p;
                        }
                        sum += p;
                    }
                    let avg = sum / cnt;
                    let m_db = if peak > 1e-20 { 10.0 * peak.log10() } else { -200.0 };
                    let a_db = if avg > 1e-20 { 10.0 * avg.log10() } else { -200.0 };
                    m_db + (m_db - a_db).clamp(0.0, 12.0) * 0.35
                }
                TransformMode::Fft | TransformMode::Psd => {
                    let pow = if i1 > i0 + 1 {
                        // Energy-weighted RMS/peak blend: keeps narrow resonances visible
                        // while eliminating high-frequency random bin-to-bin twitching.
                        let mut peak = self.mag_pow[i0];
                        let mut sum = self.mag_pow[i0];
                        let cnt = (i1 - i0 + 1) as f32;
                        for &p in &self.mag_pow[i0 + 1..=i1] {
                            if p > peak {
                                peak = p;
                            }
                            sum += p;
                        }
                        let avg = sum / cnt;
                        0.65 * avg + 0.35 * peak
                    } else {
                        let p0 = self.mag_pow[i0];
                        let p1 = self.mag_pow[(i0 + 1).min(max_bin)];
                        p0 + (p1 - p0) * m.frac
                    };
                    if pow > 1e-20 { 10.0 * pow.log10() } else { -200.0 }
                }
            };

            if tilt != 0.0 {
                db += tilt * m.tilt_oct;
            }
            if is_psd {
                db += 3.0103 * m.tilt_oct;
            }

            let target = ((db - self.db_floor) * inv_db_span).clamp(0.0, 1.0);
            let prev = self.display_norm[i];
            let next = if target > prev {
                prev + (target - prev) * self.attack
            } else {
                prev + (target - prev) * self.release
            };
            self.display_norm[i] = next;

            let hold = self.display_hold[i];
            if next >= hold {
                self.display_hold[i] = next;
            } else {
                self.display_hold[i] = (hold - self.hold_decay).max(next);
            }
        }

        self.seq = self.seq.wrapping_add(1);
    }

    fn fill_spectrogram_row(&mut self) {
        let inv_db_span = 1.0 / (self.db_ceil - self.db_floor).max(1.0);
        let tilt = self.tilt_db_per_oct;
        let is_psd = self.transform_mode == TransformMode::Psd;
        let count = self.row_lut.len().min(SPECTROGRAM_WIDTH);

        for i in 0..count {
            let m = self.row_lut[i];
            let mut peak = self.mag_pow[m.i0];
            for &p in &self.mag_pow[m.i0..=m.i1] {
                if p > peak {
                    peak = p;
                }
            }
            let mut db = if peak > 1e-20 { 10.0 * peak.log10() } else { -200.0 };
            if tilt != 0.0 {
                db += tilt * m.tilt_oct;
            }
            if is_psd {
                db += 3.0103 * m.tilt_oct;
            }
            let norm = ((db - self.db_floor) * inv_db_span).clamp(0.0, 1.0);
            self.row_scratch.data[i] = (norm * 65535.0) as u16;
        }
    }
}

impl Default for SpectrumAnalyzer {
    fn default() -> Self {
        Self::new()
    }
}
