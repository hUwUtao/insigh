//! EBU R128 / ITU-R BS.1770-4 loudness meter with fixed-memory histogram gating.
//!
//! Uses 100 ms sub-blocks:
//! - Momentary (M): 4 sub-blocks (400 ms)
//! - Short-term (S): 30 sub-blocks (3 s)
//! - Integrated (I): -70 LUFS absolute gate, -10 LU relative gate (histogram, O(1) memory)
//! - Loudness Range (LRA, EBU Tech 3342): -20 LU relative gate on short-term blocks, 10th–95th percentile

use crate::kweight::KWeightFilter;
use crate::layout::{ChannelLayout, MAX_CHANNELS};

const ABS_GATE_LUFS: f64 = -70.0;
const REL_GATE_INTEGRATED_LU: f64 = -10.0;
const REL_GATE_LRA_LU: f64 = -20.0;
const OFFSET_DB: f64 = -0.691;

/// Histogram spans -70.00 LUFS to +10.00 LUFS in 0.01 LU bins (8000 bins).
const HIST_MIN_LUFS: f64 = -70.0;
const HIST_BINS: usize = 8000;
const HIST_SCALE: f64 = 100.0; // 100 bins per LU

/// Standard loudness targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LoudnessTarget {
    /// Broadcast EBU R128 (-23 LUFS).
    #[default]
    Ebu23,
    /// Streaming (-14 LUFS).
    Streaming14,
    /// US Broadcast ATSC A/85 (-24 LUFS).
    Atsc24,
}

impl LoudnessTarget {
    /// Target value in LUFS.
    #[inline]
    pub const fn lufs(self) -> f32 {
        match self {
            Self::Ebu23 => -23.0,
            Self::Streaming14 => -14.0,
            Self::Atsc24 => -24.0,
        }
    }

    /// Short display label.
    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Ebu23 => "EBU -23",
            Self::Streaming14 => "Stream -14",
            Self::Atsc24 => "ATSC -24",
        }
    }

    /// Cycle to the next target preset.
    #[inline]
    pub const fn next(self) -> Self {
        match self {
            Self::Ebu23 => Self::Streaming14,
            Self::Streaming14 => Self::Atsc24,
            Self::Atsc24 => Self::Ebu23,
        }
    }

    /// Cycle to the previous target preset.
    #[inline]
    pub const fn prev(self) -> Self {
        match self {
            Self::Ebu23 => Self::Atsc24,
            Self::Streaming14 => Self::Ebu23,
            Self::Atsc24 => Self::Streaming14,
        }
    }
}

/// Instantaneous loudness readout snapshot.
#[derive(Clone, Copy, Debug)]
pub struct LoudnessMetrics {
    /// Momentary loudness (400 ms window) in LUFS.
    pub momentary_lufs: f32,
    /// Maximum momentary loudness since reset in LUFS.
    pub momentary_max_lufs: f32,
    /// Short-term loudness (3 s window) in LUFS.
    pub short_term_lufs: f32,
    /// Maximum short-term loudness since reset in LUFS.
    pub short_term_max_lufs: f32,
    /// Integrated (gated) loudness since reset in LUFS.
    pub integrated_lufs: f32,
    /// Loudness range (EBU 3342) in LU.
    pub lra_lu: f32,
}

impl Default for LoudnessMetrics {
    fn default() -> Self {
        Self {
            momentary_lufs: f32::NEG_INFINITY,
            momentary_max_lufs: f32::NEG_INFINITY,
            short_term_lufs: f32::NEG_INFINITY,
            short_term_max_lufs: f32::NEG_INFINITY,
            integrated_lufs: f32::NEG_INFINITY,
            lra_lu: 0.0,
        }
    }
}

#[inline]
fn energy_to_lufs(energy: f64) -> f64 {
    if energy <= 0.0 {
        f64::NEG_INFINITY
    } else {
        OFFSET_DB + 10.0 * energy.log10()
    }
}

#[inline]
fn lufs_to_bin(lufs: f64) -> Option<usize> {
    if lufs < HIST_MIN_LUFS || !lufs.is_finite() {
        return None;
    }
    let idx = ((lufs - HIST_MIN_LUFS) * HIST_SCALE) as isize;
    if idx < 0 {
        None
    } else {
        Some((idx as usize).min(HIST_BINS - 1))
    }
}

#[inline]
fn bin_to_energy(bin: usize) -> f64 {
    let lufs = HIST_MIN_LUFS + (bin as f64 + 0.5) / HIST_SCALE;
    10.0_f64.powf((lufs - OFFSET_DB) / 10.0)
}

/// Per-100ms block summary emitted when a BS.1770 sub-block commits.
#[derive(Clone, Copy, Debug, Default)]
pub struct LoudnessBlockEvent {
    /// 0-based index of this 100 ms block since prepare/reset.
    pub block_idx: u64,
    /// Updated loudness metrics snapshot.
    pub metrics: LoudnessMetrics,
    /// L/R K-weighted loudness balance in dB (`+` = right louder, `-` = left louder).
    pub balance_db: f32,
    /// Loudness lost when folded to mono (`stereo_lufs - mono_lufs`) in LU.
    pub mono_loss_lu: f32,
}

/// Multi-channel EBU R128 loudness meter.
pub struct LoudnessMeter {
    filter: KWeightFilter,
    mono_filter: KWeightFilter,
    layout: ChannelLayout,
    weights: [f64; MAX_CHANNELS],
    samples_per_block: usize, // 100 ms in frames
    block_frame_count: usize,
    cur_block_sq: [f64; MAX_CHANNELS],
    cur_mono_sq: f64,

    /// Circular history of last 30 100 ms weighted mean-square energies (3 s).
    ring_100ms: [f64; 30],
    ring_pos: usize,
    blocks_seen: usize,

    /// Fixed-memory histogram for Integrated gating (momentary 400 ms blocks).
    hist_m: Box<[u64; HIST_BINS]>,
    total_m_count: u64,
    sum_m_energy: f64,

    /// Fixed-memory histogram for LRA (short-term 3 s blocks).
    hist_s: Box<[u64; HIST_BINS]>,
    total_s_count: u64,
    sum_s_energy: f64,

    metrics: LoudnessMetrics,
}

impl LoudnessMeter {
    /// Create a new loudness meter.
    pub fn new() -> Self {
        let layout = ChannelLayout::Stereo;
        Self {
            filter: KWeightFilter::new(),
            mono_filter: KWeightFilter::new(),
            layout,
            weights: layout.bs1770_weights(),
            samples_per_block: 4800,
            block_frame_count: 0,
            cur_block_sq: [0.0; MAX_CHANNELS],
            cur_mono_sq: 0.0,
            ring_100ms: [0.0; 30],
            ring_pos: 0,
            blocks_seen: 0,
            hist_m: Box::new([0u64; HIST_BINS]),
            total_m_count: 0,
            sum_m_energy: 0.0,
            hist_s: Box::new([0u64; HIST_BINS]),
            total_s_count: 0,
            sum_s_energy: 0.0,
            metrics: LoudnessMetrics::default(),
        }
    }

    /// Configure sample rate and channel layout, clearing all accumulated state.
    pub fn prepare(&mut self, sample_rate: f64, layout: ChannelLayout) {
        self.filter.prepare(sample_rate);
        self.mono_filter.prepare(sample_rate);
        self.layout = layout;
        self.weights = layout.bs1770_weights();
        self.samples_per_block = (sample_rate * 0.1).round().max(1.0) as usize;
        self.reset();
    }

    /// Update the channel layout weights without clearing sample rate.
    pub fn set_layout(&mut self, layout: ChannelLayout) {
        self.layout = layout;
        self.weights = layout.bs1770_weights();
    }

    /// Reset all accumulated loudness history and metrics.
    pub fn reset(&mut self) {
        self.filter.reset();
        self.mono_filter.reset();
        self.block_frame_count = 0;
        self.cur_block_sq = [0.0; MAX_CHANNELS];
        self.cur_mono_sq = 0.0;
        self.ring_100ms = [0.0; 30];
        self.ring_pos = 0;
        self.blocks_seen = 0;
        self.hist_m.fill(0);
        self.total_m_count = 0;
        self.sum_m_energy = 0.0;
        self.hist_s.fill(0);
        self.total_s_count = 0;
        self.sum_s_energy = 0.0;
        self.metrics = LoudnessMetrics::default();
    }

    /// Feed a single interleaved frame (`frame.len() >= channels`).
    /// Returns `Some(LoudnessBlockEvent)` whenever a 100 ms sub-block commits.
    #[inline]
    pub fn process_frame(&mut self, frame: &[f32]) -> Option<LoudnessBlockEvent> {
        let ch = frame.len().min(MAX_CHANNELS);
        for c in 0..ch {
            if self.weights[c] == 0.0 {
                continue;
            }
            let y = self.filter.process_sample(c, frame[c] as f64);
            self.cur_block_sq[c] += y * y;
        }
        // Track mono-fold K-weighted energy on L/R pair (or W±Y for Ambisonics)
        let (l_idx, r_idx) = self.layout.stereo_pair();
        if ch >= 2 && l_idx < ch && r_idx < ch && l_idx != r_idx {
            let (l, r) = if self.layout.is_ambisonics() {
                let w = frame[0] as f64;
                let y = frame[1] as f64;
                const INV: f64 = std::f64::consts::FRAC_1_SQRT_2;
                ((w + y) * INV, (w - y) * INV)
            } else {
                (frame[l_idx] as f64, frame[r_idx] as f64)
            };
            let mono_in = 0.5 * (l + r);
            let ym = self.mono_filter.process_sample(0, mono_in);
            // Mono played back on 2 speakers has energy 2 * ym^2 vs stereo yl^2 + yr^2
            self.cur_mono_sq += 2.0 * ym * ym;
        }
        self.block_frame_count += 1;
        if self.block_frame_count >= self.samples_per_block {
            Some(self.commit_100ms_block(ch))
        } else {
            None
        }
    }

    /// Feed interleaved samples (zero allocations).
    pub fn process_interleaved(&mut self, samples: &[f32], channels: usize) {
        let frames = samples.len() / channels;
        for f in 0..frames {
            let base = f * channels;
            let _ = self.process_frame(&samples[base..base + channels]);
        }
    }

    fn commit_100ms_block(&mut self, ch: usize) -> LoudnessBlockEvent {
        let inv = 1.0 / (self.block_frame_count as f64);
        let (l_idx, r_idx) = self.layout.stereo_pair();
        let l_energy = if l_idx < ch { self.cur_block_sq[l_idx] * inv } else { 0.0 };
        let r_energy = if r_idx < ch { self.cur_block_sq[r_idx] * inv } else { 0.0 };
        let mono_energy = self.cur_mono_sq * inv;
        self.cur_mono_sq = 0.0;

        let balance_db = if l_energy > 1e-14 && r_energy > 1e-14 && l_idx != r_idx {
            (10.0 * (r_energy / l_energy).log10()).clamp(-24.0, 24.0) as f32
        } else {
            0.0
        };
        let stereo_pair_energy = l_energy + r_energy;
        let mono_loss_lu = if stereo_pair_energy > 1e-14 && mono_energy > 1e-16 && l_idx != r_idx {
            (10.0 * (stereo_pair_energy / mono_energy).log10()).clamp(-6.0, 24.0) as f32
        } else {
            0.0
        };

        let mut weighted_energy = 0.0f64;
        for c in 0..ch {
            weighted_energy += self.weights[c] * (self.cur_block_sq[c] * inv);
            self.cur_block_sq[c] = 0.0;
        }
        self.block_frame_count = 0;

        self.ring_100ms[self.ring_pos] = weighted_energy;
        self.ring_pos = (self.ring_pos + 1) % 30;
        let block_idx = self.blocks_seen as u64;
        self.blocks_seen += 1;

        // Momentary (400 ms = 4 x 100 ms blocks; warm-up over available blocks for immediate live display)
        let m_win = self.blocks_seen.min(4);
        {
            let mut m_sum = 0.0;
            for i in 1..=m_win {
                let idx = (self.ring_pos + 30 - i) % 30;
                m_sum += self.ring_100ms[idx];
            }
            let m_energy = m_sum / (m_win as f64);
            let m_lufs = energy_to_lufs(m_energy);
            self.metrics.momentary_lufs = m_lufs as f32;
            if self.blocks_seen >= 4 {
                if (m_lufs as f32) > self.metrics.momentary_max_lufs {
                    self.metrics.momentary_max_lufs = m_lufs as f32;
                }
                if m_lufs >= ABS_GATE_LUFS {
                    if let Some(bin) = lufs_to_bin(m_lufs) {
                        self.hist_m[bin] += 1;
                        self.total_m_count += 1;
                        self.sum_m_energy += m_energy;
                        self.recompute_integrated();
                    }
                }
            }
        }

        // Short-term (3 s = 30 x 100 ms blocks; warm-up over available blocks for immediate live display)
        let s_win = self.blocks_seen.min(30);
        {
            let mut s_sum = 0.0;
            for i in 1..=s_win {
                let idx = (self.ring_pos + 30 - i) % 30;
                s_sum += self.ring_100ms[idx];
            }
            let s_energy = s_sum / (s_win as f64);
            let s_lufs = energy_to_lufs(s_energy);
            self.metrics.short_term_lufs = s_lufs as f32;
            if self.blocks_seen >= 30 {
                if (s_lufs as f32) > self.metrics.short_term_max_lufs {
                    self.metrics.short_term_max_lufs = s_lufs as f32;
                }
                if s_lufs >= ABS_GATE_LUFS {
                    if let Some(bin) = lufs_to_bin(s_lufs) {
                        self.hist_s[bin] += 1;
                        self.total_s_count += 1;
                        self.sum_s_energy += s_energy;
                        self.recompute_lra();
                    }
                }
            }
        }

        LoudnessBlockEvent {
            block_idx,
            metrics: self.metrics,
            balance_db,
            mono_loss_lu,
        }
    }

    fn recompute_integrated(&mut self) {
        if self.total_m_count == 0 {
            return;
        }
        let abs_mean = self.sum_m_energy / (self.total_m_count as f64);
        let rel_gate = energy_to_lufs(abs_mean) + REL_GATE_INTEGRATED_LU;
        let start_bin = lufs_to_bin(rel_gate).unwrap_or(0);

        let mut gated_sum = 0.0f64;
        let mut gated_cnt = 0u64;
        for (i, &c) in self.hist_m[start_bin..].iter().enumerate() {
            if c > 0 {
                gated_sum += bin_to_energy(start_bin + i) * (c as f64);
                gated_cnt += c;
            }
        }
        if gated_cnt > 0 {
            self.metrics.integrated_lufs = energy_to_lufs(gated_sum / gated_cnt as f64) as f32;
        }
    }

    fn recompute_lra(&mut self) {
        if self.total_s_count < 2 {
            return;
        }
        let abs_mean = self.sum_s_energy / (self.total_s_count as f64);
        let rel_gate = energy_to_lufs(abs_mean) + REL_GATE_LRA_LU;
        let start_bin = lufs_to_bin(rel_gate).unwrap_or(0);

        let mut gated_cnt = 0u64;
        for &c in &self.hist_s[start_bin..] {
            gated_cnt += c;
        }
        if gated_cnt < 2 {
            self.metrics.lra_lu = 0.0;
            return;
        }

        let target_lo = ((gated_cnt as f64) * 0.10).floor() as u64;
        let target_hi = ((gated_cnt as f64) * 0.95).ceil() as u64;
        let mut acc = 0u64;
        let mut lo_lufs = HIST_MIN_LUFS;
        let mut hi_lufs = HIST_MIN_LUFS;
        let mut got_lo = false;

        for (i, &c) in self.hist_s[start_bin..].iter().enumerate() {
            if c == 0 {
                continue;
            }
            acc += c;
            let lufs = HIST_MIN_LUFS + ((start_bin + i) as f64 + 0.5) / HIST_SCALE;
            if !got_lo && acc >= target_lo {
                lo_lufs = lufs;
                got_lo = true;
            }
            if acc >= target_hi {
                hi_lufs = lufs;
                break;
            }
        }
        self.metrics.lra_lu = (hi_lufs - lo_lufs).max(0.0) as f32;
    }

    /// Current loudness metrics.
    #[inline]
    pub fn metrics(&self) -> LoudnessMetrics {
        self.metrics
    }
}

impl Default for LoudnessMeter {
    fn default() -> Self {
        Self::new()
    }
}
