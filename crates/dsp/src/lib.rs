//! Pure-Rust, zero-allocation (after `prepare`) audio analysis engine for Insigh.
//!
//! Supports mono, stereo, surround up to 8.1 (5.1, 7.1, 8.1), and Ambisonics
//! (IEM / ACN-SN3D: FOA 4ch, SOA 9ch, TOA 16ch). Uses only MIT/Apache algorithms
//! and dependencies; no LGPL code.

#![warn(missing_docs)]

pub mod kweight;
pub mod layout;
pub mod levels;
pub mod loudness;
pub mod spectrogram;
pub mod spectrum;
pub mod stereo;
pub mod truepeak;

use insigh_rt::DenormalGuard;
pub use layout::{ChannelLayout, MAX_CHANNELS};
pub use levels::{LevelMetrics, LevelsMeter};
pub use loudness::{LoudnessMeter, LoudnessMetrics, LoudnessTarget};
pub use spectrogram::SpectrogramRow;
pub use spectrum::{
    AnalysisMode, DISPLAY_BINS, DecayRate, FftSize, FreqScale, SpectrumAnalyzer, SpectrumFrame,
    TransformMode, WindowKind,
};
pub use stereo::{StereoAnalyzer, StereoMetrics, VecPoint, MAX_VEC_POINTS};
pub use truepeak::TruePeakMeter;

/// Maximum number of channels supported by [`Analyzer`].
pub const MAX_FFT_SIZE: usize = 32_768;

/// Configuration for [`Analyzer::prepare`].
#[derive(Clone, Debug)]
pub struct AnalyzerConfig {
    /// Channel layout interpretation (Mono, Stereo, 5.1, 7.1, 8.1, Ambisonics).
    pub layout: ChannelLayout,
    /// FFT size for spectrum and spectrogram.
    pub fft_size: FftSize,
    /// Window function for FFT.
    pub window: WindowKind,
    /// Multi-channel downmix mode for spectral analysis.
    pub analysis_mode: AnalysisMode,
    /// Overlap factor (e.g., 0.75 = 75% overlap, hop = N / 4).
    pub overlap: f32,
    /// Number of horizontal bins in the output spectrum curve.
    pub spectrum_bins: usize,
    /// dB floor for spectrum and spectrogram normalization (e.g., -96.0).
    pub db_floor: f32,
    /// dB ceiling for spectrum and spectrogram normalization (e.g., 0.0).
    pub db_ceil: f32,
    /// Spectral tilt in dB/octave (e.g., 0.0 flat, 4.5 pink-flat).
    pub tilt_db_per_oct: f32,
    /// Whether to compute spectral analysis (FFT + spectrogram). Can be disabled when UI is closed.
    pub spectral_enabled: bool,
}

impl Default for AnalyzerConfig {
    fn default() -> Self {
        Self {
            layout: ChannelLayout::Stereo,
            fft_size: FftSize::N4096,
            window: WindowKind::Hann,
            analysis_mode: AnalysisMode::Mono,
            overlap: 0.75,
            spectrum_bins: DISPLAY_BINS,
            db_floor: -96.0,
            db_ceil: 0.0,
            tilt_db_per_oct: 0.0,
            spectral_enabled: true,
        }
    }
}

/// Aggregated snapshot of scalar / meter outputs from a processing call.
#[derive(Clone, Copy, Debug)]
pub struct AnalysisSnapshot {
    /// Loudness metrics (EBU R128 / ITU-R BS.1770-4).
    pub loudness: LoudnessMetrics,
    /// Sample peak, RMS, true peak, PLR/PSR.
    pub levels: LevelMetrics,
    /// Stereo / spatial correlation, balance, width.
    pub stereo: StereoMetrics,
    /// Active sample rate.
    pub sample_rate: f64,
    /// Active channel count.
    pub channels: usize,
    /// Active channel layout.
    pub layout: ChannelLayout,
    /// Total frames analyzed since creation/prepare.
    pub frames_processed: u64,
}

impl Default for AnalysisSnapshot {
    fn default() -> Self {
        Self {
            loudness: LoudnessMetrics::default(),
            levels: LevelMetrics::default(),
            stereo: StereoMetrics::default(),
            sample_rate: 48_000.0,
            channels: 2,
            layout: ChannelLayout::Stereo,
            frames_processed: 0,
        }
    }
}

/// Outputs sink passed to [`Analyzer::process`].
pub struct Outputs<'a> {
    /// Updated scalar metrics snapshot.
    pub snapshot: &'a mut AnalysisSnapshot,
    /// Optional spectrum curve output (written when a new FFT frame completes).
    pub spectrum: Option<&'a mut SpectrumFrame>,
    /// Optional spectrogram row callback (called once per completed FFT hop).
    pub on_spectrogram_row: Option<&'a mut dyn FnMut(&SpectrogramRow)>,
    /// Optional vectorscope point buffer (written with decimated M/S points).
    pub vectorscope: Option<&'a mut Vec<VecPoint>>,
}

/// Complete multi-channel audio analyzer engine.
///
/// After [`Self::prepare`], [`Self::process`] performs zero heap allocations.
pub struct Analyzer {
    sample_rate: f64,
    channels: usize,
    layout: ChannelLayout,
    spectral_enabled: bool,
    analysis_mode: AnalysisMode,
    fft_size: FftSize,
    window: WindowKind,
    overlap: f32,
    spectrum_bins: usize,
    db_floor: f32,
    db_ceil: f32,
    tilt_db_per_oct: f32,
    loudness: LoudnessMeter,
    levels: LevelsMeter,
    truepeak: TruePeakMeter,
    spectrum: SpectrumAnalyzer,
    stereo: StereoAnalyzer,
    mono_scratch: Vec<f32>,
    frames_processed: u64,
}

impl Analyzer {
    /// Create an unprepared analyzer (call [`Self::prepare`] before processing).
    pub fn new() -> Self {
        Self {
            sample_rate: 48_000.0,
            channels: 2,
            layout: ChannelLayout::Stereo,
            spectral_enabled: true,
            analysis_mode: AnalysisMode::Mono,
            fft_size: FftSize::N4096,
            window: WindowKind::Hann,
            overlap: 0.75,
            spectrum_bins: DISPLAY_BINS,
            db_floor: -96.0,
            db_ceil: 0.0,
            tilt_db_per_oct: 0.0,
            loudness: LoudnessMeter::new(),
            levels: LevelsMeter::new(),
            truepeak: TruePeakMeter::new(),
            spectrum: SpectrumAnalyzer::new(),
            stereo: StereoAnalyzer::new(),
            mono_scratch: Vec::new(),
            frames_processed: 0,
        }
    }

    /// Pre-allocate all internal state for `sample_rate`, `channels`, and `cfg`.
    pub fn prepare(&mut self, sample_rate: f64, channels: usize, cfg: &AnalyzerConfig) {
        let ch = channels.clamp(1, MAX_CHANNELS);
        self.sample_rate = sample_rate.max(8_000.0);
        self.channels = ch;
        self.layout = cfg.layout.reconcile(ch);
        self.spectral_enabled = cfg.spectral_enabled;
        self.analysis_mode = cfg.analysis_mode;
        self.fft_size = cfg.fft_size;
        self.window = cfg.window;
        self.overlap = cfg.overlap;
        self.spectrum_bins = cfg.spectrum_bins;
        self.db_floor = cfg.db_floor;
        self.db_ceil = cfg.db_ceil;
        self.tilt_db_per_oct = cfg.tilt_db_per_oct;

        self.loudness.prepare(self.sample_rate, self.layout);
        self.levels.prepare(self.sample_rate, ch);
        self.truepeak.prepare(self.sample_rate, ch);
        self.spectrum.prepare(
            self.sample_rate,
            cfg.fft_size,
            cfg.window,
            cfg.overlap,
            cfg.spectrum_bins,
            cfg.db_floor,
            cfg.db_ceil,
            cfg.tilt_db_per_oct,
        );
        self.stereo.prepare(self.sample_rate, self.layout);
        self.mono_scratch.resize(4096, 0.0);
        self.frames_processed = 0;
    }

    /// Enable or disable spectral analysis (FFT + spectrogram) without reallocating.
    #[inline]
    pub fn set_spectral_enabled(&mut self, enabled: bool) {
        self.spectral_enabled = enabled;
    }

    /// Change the channel layout interpretation. Reconciles channel count.
    pub fn set_layout(&mut self, layout: ChannelLayout) {
        let reconciled = layout.reconcile(self.channels);
        self.layout = reconciled;
        self.loudness.set_layout(reconciled);
        self.stereo.prepare(self.sample_rate, reconciled);
    }

    /// Change frequency axis scale (logarithmic or linear).
    #[inline]
    pub fn set_freq_scale(&mut self, scale: FreqScale) {
        self.spectrum.set_freq_scale(scale);
    }

    /// Change spectrum release and peak-hold decay rate.
    #[inline]
    pub fn set_decay_rate(&mut self, rate: DecayRate) {
        self.spectrum.set_decay_rate(rate);
    }

    /// Reconfigure FFT size and/or window function on the worker thread.
    pub fn set_fft_config(&mut self, fft_size: FftSize, window: WindowKind) {
        self.fft_size = fft_size;
        self.window = window;
        self.spectrum.prepare(
            self.sample_rate,
            fft_size,
            window,
            self.overlap,
            self.spectrum_bins,
            self.db_floor,
            self.db_ceil,
            self.tilt_db_per_oct,
        );
    }

    /// Switch Fourier / spectral transform algorithm (`STFT` / `CQT` / `PSD` / `HARM`).
    #[inline]
    pub fn set_transform_mode(&mut self, mode: TransformMode) {
        self.spectrum.set_transform_mode(mode);
    }

    /// Change multi-channel spectral analysis downmix mode (Mono / Mid / Side / Peak).
    #[inline]
    pub fn set_analysis_mode(&mut self, mode: AnalysisMode) {
        self.analysis_mode = mode;
    }

    /// Reset integrated loudness, LRA, true-peak max, and sample-peak hold.
    pub fn reset_integrated(&mut self) {
        self.loudness.reset();
        self.levels.reset_holds();
        self.truepeak.reset();
    }

    /// Process interleaved audio frames `[f0_c0, f0_c1, ..., f1_c0, f1_c1, ...]`.
    ///
    /// Performs zero heap allocations when `outputs.vectorscope` already has capacity.
    pub fn process(&mut self, interleaved: &[f32], out: &mut Outputs<'_>) {
        let _guard = DenormalGuard::new();
        let ch = self.channels;
        if ch == 0 || interleaved.len() < ch {
            return;
        }
        let num_frames = interleaved.len() / ch;
        let samples = &interleaved[..num_frames * ch];

        // Loudness (BS.1770-4 / EBU R128)
        self.loudness.process_interleaved(samples, ch);

        // True peak (4x <=96kHz, 2x <=192kHz, 1x >192kHz polyphase FIR)
        self.truepeak.process_interleaved(samples, ch);

        // Sample peak + RMS
        self.levels.process_interleaved(samples, ch);

        // Stereo / spatial correlation & vectorscope
        self.stereo
            .process_interleaved(samples, ch, out.vectorscope.as_deref_mut());

        // Downmix to mono for spectrum/spectrogram when enabled
        if self.spectral_enabled {
            let is_ambi = self.layout.is_ambisonics();
            let mode = self.analysis_mode;
            let inv = 1.0 / (ch as f32).sqrt();
            const INV_SQRT2: f32 = std::f32::consts::FRAC_1_SQRT_2;
            let mut offset = 0;
            while offset < num_frames {
                let chunk = (num_frames - offset).min(self.mono_scratch.len());
                let scratch = &mut self.mono_scratch[..chunk];
                let src = &samples[offset * ch..(offset + chunk) * ch];
                match mode {
                    AnalysisMode::Mid if ch >= 2 => {
                        for (i, d) in scratch.iter_mut().enumerate() {
                            let base = i * ch;
                            *d = (src[base] + src[base + 1]) * INV_SQRT2;
                        }
                    }
                    AnalysisMode::Side if ch >= 2 => {
                        for (i, d) in scratch.iter_mut().enumerate() {
                            let base = i * ch;
                            *d = (src[base] - src[base + 1]) * INV_SQRT2;
                        }
                    }
                    AnalysisMode::Peak => {
                        for (i, d) in scratch.iter_mut().enumerate() {
                            let base = i * ch;
                            let mut best = 0.0f32;
                            for c in 0..ch {
                                let v = src[base + c];
                                if v.abs() > best.abs() {
                                    best = v;
                                }
                            }
                            *d = best;
                        }
                    }
                    _ if is_ambi => {
                        for (i, d) in scratch.iter_mut().enumerate() {
                            *d = src[i * ch];
                        }
                    }
                    _ => {
                        for (i, d) in scratch.iter_mut().enumerate() {
                            let base = i * ch;
                            let mut sum = 0.0f32;
                            for c in 0..ch {
                                sum += src[base + c];
                            }
                            *d = sum * inv;
                        }
                    }
                }
                let spec_out = out.spectrum.as_deref_mut();
                let row_cb: Option<&mut dyn FnMut(&SpectrogramRow)> =
                    match out.on_spectrogram_row.as_deref_mut() {
                        Some(cb) => Some(cb),
                        None => None,
                    };
                self.spectrum.process_mono(scratch, spec_out, row_cb);
                offset += chunk;
            }
        }

        self.frames_processed = self.frames_processed.wrapping_add(num_frames as u64);

        let loud = self.loudness.metrics();
        let mut lvl = self.levels.metrics();
        let tp_max = self.truepeak.max_db();
        let tp_inst = self.truepeak.momentary_db();
        lvl.true_peak_db = tp_inst;
        lvl.true_peak_max_db = tp_max;
        lvl.per_ch_true_peak_db = *self.truepeak.per_channel_max_db();
        if loud.short_term_lufs.is_finite() && tp_max.is_finite() {
            lvl.psr_db = tp_max - loud.short_term_lufs;
        }
        if loud.integrated_lufs.is_finite() && tp_max.is_finite() {
            lvl.plr_db = tp_max - loud.integrated_lufs;
        }

        *out.snapshot = AnalysisSnapshot {
            loudness: loud,
            levels: lvl,
            stereo: self.stereo.metrics(),
            sample_rate: self.sample_rate,
            channels: ch,
            layout: self.layout,
            frames_processed: self.frames_processed,
        };
    }

    /// Return the current channel count.
    #[inline]
    pub fn channels(&self) -> usize {
        self.channels
    }

    /// Return the current sample rate.
    #[inline]
    pub fn sample_rate(&self) -> f64 {
        self.sample_rate
    }

    /// Return the active channel layout.
    #[inline]
    pub fn layout(&self) -> ChannelLayout {
        self.layout
    }
}

impl Default for Analyzer {
    fn default() -> Self {
        Self::new()
    }
}
