//! Pure-Rust, zero-allocation (after `prepare`) audio analysis engine for Insigh.
//!
//! Supports mono, stereo, surround up to 8.1 (5.1, 7.1, 8.1), and Ambisonics
//! (IEM / ACN-SN3D: FOA 4ch, SOA 9ch, TOA 16ch). Uses only MIT/Apache algorithms
//! and dependencies; no LGPL code.

#![warn(missing_docs)]

pub mod bands;
pub mod integrity;
pub mod kweight;
pub mod layout;
pub mod levels;
pub mod loudness;
pub mod lowend;
pub mod spectrogram;
pub mod spectrum;
pub mod stereo;
pub mod timeline;
pub mod truepeak;

pub use bands::{BandAnalyzer, BandSlot, MACRO_BANDS, MACRO_EDGES_HZ, MACRO_LABELS, THIRD_OCT_BANDS, THIRD_OCT_CENTERS_HZ};
use insigh_rt::DenormalGuard;
pub use integrity::{IntegrityAnalyzer, IntegritySlot};
pub use layout::{ChannelLayout, MAX_CHANNELS};
pub use levels::{LevelMetrics, LevelsMeter};
pub use loudness::{LoudnessBlockEvent, LoudnessMeter, LoudnessMetrics, LoudnessTarget};
pub use lowend::{LOW_END_CUTOFF_HZ, LowEndAnalyzer, LowEndMetrics};
pub use spectrogram::SpectrogramRow;
pub use spectrum::{
    AnalysisMode, DISPLAY_BINS, DecayRate, FftSize, FreqScale, SpectrumAnalyzer, SpectrumFrame,
    TransformMode, WindowKind,
};
pub use stereo::{StereoAnalyzer, StereoMetrics, VecPoint, MAX_VEC_POINTS};
pub use timeline::{Slot, WavePeak, WavePeakBuilder};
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
    /// Optional 100 ms timeline analysis slot callback.
    pub on_slot: Option<&'a mut dyn FnMut(&Slot)>,
    /// Optional 10 ms stereo waveform peak callback.
    pub on_wave: Option<&'a mut dyn FnMut(&WavePeak)>,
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
    integrity: IntegrityAnalyzer,
    lowend: LowEndAnalyzer,
    bands: BandAnalyzer,
    wave_builder: WavePeakBuilder,
    tp_ring_3s: [f32; 30],
    tp_ring_pos: usize,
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
            integrity: IntegrityAnalyzer::new(),
            lowend: LowEndAnalyzer::new(),
            bands: BandAnalyzer::new(),
            wave_builder: WavePeakBuilder::new(),
            tp_ring_3s: [f32::NEG_INFINITY; 30],
            tp_ring_pos: 0,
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
        self.integrity.prepare(self.sample_rate, ch);
        self.lowend.prepare(self.sample_rate, self.layout);
        self.bands.prepare(self.sample_rate, cfg.fft_size.samples());
        self.wave_builder.prepare(self.sample_rate, self.layout);
        self.tp_ring_3s = [f32::NEG_INFINITY; 30];
        self.tp_ring_pos = 0;
        self.mono_scratch.resize(4096, 0.0);
        self.frames_processed = 0;
    }

    /// Re-prepare sample rate, channel count, and layout while preserving user FFT/analysis settings.
    pub fn reprepare(&mut self, sample_rate: f64, channels: usize, layout: ChannelLayout) {
        let cfg = AnalyzerConfig {
            layout,
            fft_size: self.fft_size,
            window: self.window,
            analysis_mode: self.analysis_mode,
            overlap: self.overlap,
            spectrum_bins: self.spectrum_bins,
            db_floor: self.db_floor,
            db_ceil: self.db_ceil,
            tilt_db_per_oct: self.tilt_db_per_oct,
            spectral_enabled: self.spectral_enabled,
        };
        self.prepare(sample_rate, channels, &cfg);
    }

    /// Set true-peak over detection ceiling in dBTP (default `-1.0`).
    #[inline]
    pub fn set_true_peak_ceiling_db(&mut self, db: f32) {
        self.truepeak.set_over_threshold_db(db);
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
        self.lowend.prepare(self.sample_rate, reconciled);
        self.wave_builder.prepare(self.sample_rate, reconciled);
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
        self.bands.prepare(self.sample_rate, fft_size.samples());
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
        self.integrity.reset();
        self.lowend.reset();
        self.bands.reset();
        self.wave_builder.reset();
        self.tp_ring_3s = [f32::NEG_INFINITY; 30];
        self.tp_ring_pos = 0;
    }

    fn feed_spectral_slice(&mut self, samples: &[f32], ch: usize, out: &mut Outputs<'_>) {
        let num_frames = samples.len() / ch;
        if num_frames == 0 {
            return;
        }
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
            let bands = &mut self.bands;
            let mut on_power = |pow: &[f32], bin_hz: f32| {
                bands.push_power_frame(pow, bin_hz);
            };
            let row_cb: Option<&mut dyn FnMut(&SpectrogramRow)> =
                match out.on_spectrogram_row.as_deref_mut() {
                    Some(cb) => Some(cb),
                    None => None,
                };
            self.spectrum.process_mono_with_power(
                scratch,
                out.spectrum.as_deref_mut(),
                row_cb,
                Some(&mut on_power),
            );
            offset += chunk;
        }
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

        // Sample peak + RMS (full block)
        self.levels.process_interleaved(samples, ch);

        // Stereo / spatial correlation & vectorscope (full block)
        self.stereo
            .process_interleaved(samples, ch, out.vectorscope.as_deref_mut());

        // Frame-stepped loudness, true-peak, integrity, low-end, waveform peaks, and 100 ms slot emission
        let mut spec_cursor = 0usize;
        for f in 0..num_frames {
            let base = f * ch;
            let frame = &samples[base..base + ch];

            self.truepeak.process_frame(frame);
            self.integrity.process_frame(frame);
            self.lowend.process_frame(frame);

            if let Some(wp) = self.wave_builder.push_frame(frame) {
                if let Some(cb) = out.on_wave.as_deref_mut() {
                    cb(&wp);
                }
            }

            if let Some(block_ev) = self.loudness.process_frame(frame) {
                // Advance spectral analysis up to this exact 100 ms boundary so bands align with the slot
                if self.spectral_enabled && (f + 1) > spec_cursor {
                    self.feed_spectral_slice(&samples[spec_cursor * ch..(f + 1) * ch], ch, out);
                    spec_cursor = f + 1;
                }

                let integ = self.integrity.take_slot();
                let (tp_db, overs) = self.truepeak.take_slot_stats();
                let band_slot = self.bands.take_slot();
                let low = self.lowend.metrics();
                let stereo_m = self.stereo.metrics();

                // 3-second rolling max true peak for instantaneous PSR (matching Dynameter)
                self.tp_ring_3s[self.tp_ring_pos] = tp_db;
                self.tp_ring_pos = (self.tp_ring_pos + 1) % 30;
                let mut tp_3s_max = f32::NEG_INFINITY;
                for &v in &self.tp_ring_3s {
                    if v > tp_3s_max {
                        tp_3s_max = v;
                    }
                }
                let psr_db = if block_ev.metrics.short_term_lufs.is_finite() && tp_3s_max.is_finite()
                {
                    tp_3s_max - block_ev.metrics.short_term_lufs
                } else {
                    f32::NAN
                };

                let is_silent = (!integ.slot_peak_db.is_finite() || integ.slot_peak_db < -90.0)
                    && integ.clips == 0
                    && overs == 0
                    && integ.clicks == 0;

                if let Some(cb) = out.on_slot.as_deref_mut() {
                    let slot = Slot {
                        idx: block_ev.block_idx,
                        m_lufs: block_ev.metrics.momentary_lufs,
                        s_lufs: block_ev.metrics.short_term_lufs,
                        i_lufs: block_ev.metrics.integrated_lufs,
                        lra_lu: block_ev.metrics.lra_lu,
                        peak_db: integ.slot_peak_db,
                        rms_db: integ.slot_rms_db,
                        tp_db,
                        psr_db,
                        bands_db: band_slot.bands_db,
                        third_oct_db: band_slot.third_oct_db,
                        sub_30_db: band_slot.sub_30_db,
                        ultra_20k_db: band_slot.ultra_20k_db,
                        centroid_hz: band_slot.centroid_hz,
                        corr: stereo_m.correlation,
                        corr_low: low.corr_low,
                        side_low_db: low.side_low_db,
                        balance_db: block_ev.balance_db,
                        mono_loss_lu: block_ev.mono_loss_lu,
                        clips: integ.clips,
                        overs,
                        clicks: integ.clicks,
                        dc_db: integ.dc_db,
                        zero_run_ms: integ.zero_run_max_ms,
                        cur_zero_run_ms: integ.cur_zero_run_ms,
                        lsb_mask: integ.lsb_mask,
                        is_silent,
                    };
                    cb(&slot);
                }
            }
        }

        // Flush any remaining frames after the last 100 ms boundary into the spectral analyzer
        if self.spectral_enabled && num_frames > spec_cursor {
            self.feed_spectral_slice(&samples[spec_cursor * ch..num_frames * ch], ch, out);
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
