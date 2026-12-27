//! Linear rolling timeline store that preserves what matters and discards extended digital silence.
//!
//! Design:
//! - Stores up to [`MAX_SLOTS`] active 100 ms slots (30 minutes of active audio) and
//!   [`MAX_WAVES`] 10 ms stereo waveform peaks (30 minutes).
//! - Extended digital silence (> 2.0 s) is discarded rather than burning timeline memory,
//!   while any clip/over/click or signal onset immediately resumes recording.
//! - New takes reset and overwrite cleanly via [`StoryStore::reset`].

use crate::profile::LintProfile;
use crate::rules::{Finding, RuleId, RuleScore, Severity};
use crate::sections::{Section, TimelineEvent};
use crate::story::StoryLine;
use insigh_dsp::{MACRO_BANDS, Slot, THIRD_OCT_BANDS, WavePeak};
use std::collections::VecDeque;

/// Maximum retained active 100 ms slots (30 minutes = 18,000 slots).
pub const MAX_SLOTS: usize = 18_000;
/// Maximum retained 10 ms waveform peaks (30 minutes = 180,000 peaks).
pub const MAX_WAVES: usize = MAX_SLOTS * 10;
/// Consecutive silent slots (100 ms each) kept at boundaries before discarding extended silence.
const SILENCE_KEEP_SLOTS: u32 = 20; // 2.0 s

/// Summary statistics for the active take.
#[derive(Clone, Debug)]
pub struct TakeSummary {
    /// Active sample rate in Hz.
    pub sample_rate: f64,
    /// Active channel count.
    pub channels: usize,
    /// Recorded active duration in seconds (`slots.len() * 0.1`).
    pub duration_s: f32,
    /// Number of extended-silence slots skipped to keep storage linear.
    pub skipped_silent_slots: u64,
    /// Final integrated loudness in LUFS.
    pub integrated_lufs: f32,
    /// Final loudness range in LU.
    pub lra_lu: f32,
    /// Program maximum true peak in dBTP.
    pub max_true_peak_db: f32,
    /// Program maximum sample peak in dBFS.
    pub max_sample_peak_db: f32,
    /// Program Peak-to-Loudness Ratio (`max_tp - integrated`) in dB.
    pub plr_db: f32,
    /// TT-DR score (3 s blocks, top-20% quadratic-mean RMS, 2nd-highest peak).
    pub dr_score: f32,
    /// Loudness-gated LTAS per macro band (dBFS).
    pub ltas_macro_db: [f32; MACRO_BANDS],
    /// Macro-band deviation from the active reference profile (dB).
    pub bands_dev_db: [f32; MACRO_BANDS],
    /// Loudness-gated LTAS per 1/3-octave band (dBFS).
    pub ltas_third_db: [f32; THIRD_OCT_BANDS],
    /// Measured spectral tilt (100 Hz .. 10 kHz) in dB/octave.
    pub tilt_db_per_oct: f32,
    /// Total clip events across the take.
    pub total_clips: u32,
    /// Total true-peak over events across the take.
    pub total_overs: u32,
    /// Total click events across the take.
    pub total_clicks: u32,
    /// Effective bit depth estimated from active LSBs (e.g., 16 or 24).
    pub effective_bits: u8,
    /// Estimated noise floor in quiet non-zero slots (dBFS).
    pub noise_floor_db: f32,
    /// Worst DC offset observed across active slots (dBFS).
    pub worst_dc_db: f32,
    /// Mean L/R loudness balance across active slots (dB).
    pub mean_balance_db: f32,
    /// Mean stereo correlation across active slots.
    pub mean_corr: f32,
    /// Mean low-end (< 150 Hz) correlation across active slots.
    pub mean_corr_low: f32,
}

impl Default for TakeSummary {
    fn default() -> Self {
        Self {
            sample_rate: 48_000.0,
            channels: 2,
            duration_s: 0.0,
            skipped_silent_slots: 0,
            integrated_lufs: f32::NEG_INFINITY,
            lra_lu: 0.0,
            max_true_peak_db: f32::NEG_INFINITY,
            max_sample_peak_db: f32::NEG_INFINITY,
            plr_db: 0.0,
            dr_score: 0.0,
            ltas_macro_db: [f32::NEG_INFINITY; MACRO_BANDS],
            bands_dev_db: [0.0; MACRO_BANDS],
            ltas_third_db: [f32::NEG_INFINITY; THIRD_OCT_BANDS],
            tilt_db_per_oct: 0.0,
            total_clips: 0,
            total_overs: 0,
            total_clicks: 0,
            effective_bits: 0,
            noise_floor_db: f32::NEG_INFINITY,
            worst_dc_db: f32::NEG_INFINITY,
            mean_balance_db: 0.0,
            mean_corr: 1.0,
            mean_corr_low: 1.0,
        }
    }
}

/// Complete lint, section, and narrative report produced by [`crate::LintEngine`].
#[derive(Clone, Debug, Default)]
pub struct LintReport {
    /// Active profile used to generate this report.
    pub profile: LintProfile,
    /// Aggregate summary numbers.
    pub summary: TakeSummary,
    /// Per-rule pass/info/warn/fail scorecard (20 entries).
    pub scorecard: Vec<RuleScore>,
    /// Detailed timestamped findings.
    pub findings: Vec<Finding>,
    /// Detected structural sections.
    pub sections: Vec<Section>,
    /// Detected timeline events (drops, breakdowns, fades, silences).
    pub events: Vec<TimelineEvent>,
    /// Generated narrative lines telling the story of the audio.
    pub story: Vec<StoryLine>,
}

impl LintReport {
    /// Count of `(fail, warn, info)` findings.
    pub fn severity_counts(&self) -> (usize, usize, usize) {
        let mut f = 0;
        let mut w = 0;
        let mut i = 0;
        for item in &self.findings {
            match item.severity {
                Severity::Fail => f += 1,
                Severity::Warn => w += 1,
                Severity::Info => i += 1,
            }
        }
        (f, w, i)
    }

    /// Look up the worst status for a given rule ID.
    pub fn rule_status(&self, id: RuleId) -> Option<&RuleScore> {
        self.scorecard.iter().find(|r| r.rule == id)
    }
}

/// Shared rolling history store + latest lint report.
pub struct StoryStore {
    /// Active 100 ms slots (extended digital silence > 2 s discarded).
    pub slots: VecDeque<Slot>,
    /// Matching 10 ms stereo waveform peaks (10 per retained slot).
    pub waves: VecDeque<WavePeak>,
    /// Active lint profile.
    pub profile: LintProfile,
    /// Latest computed lint/section/story report.
    pub report: LintReport,
    /// Monotonic version counter incremented on every mutation (for UI change detection).
    pub version: u64,
    /// Sample rate of the current take.
    pub sample_rate: f64,
    /// Channel count of the current take.
    pub channels: usize,
    /// Last exported JSON report path (displayed in UI after export).
    pub last_export_path: Option<String>,
    /// Pending 10 ms waveform peaks for the in-progress 100 ms slot (also visible live at 60 FPS).
    pub pending_waves: Vec<WavePeak>,
    /// Count of consecutive silent slots currently observed.
    consec_silent: u32,
    /// Total silent slots skipped in this take.
    skipped_silent_slots: u64,
    /// Slots pushed since last lint pass.
    slots_since_lint: u32,
}

impl StoryStore {
    /// Create a new empty store with default profiles.
    pub fn new() -> Self {
        Self {
            slots: VecDeque::with_capacity(2048),
            waves: VecDeque::with_capacity(20_480),
            profile: LintProfile::default(),
            report: LintReport::default(),
            version: 0,
            sample_rate: 48_000.0,
            channels: 2,
            last_export_path: None,
            pending_waves: Vec::with_capacity(16),
            consec_silent: 0,
            skipped_silent_slots: 0,
            slots_since_lint: 0,
        }
    }

    /// Reset and overwrite the current take (preserves profile selection).
    pub fn reset(&mut self, sample_rate: f64, channels: usize) {
        self.slots.clear();
        self.waves.clear();
        self.pending_waves.clear();
        self.consec_silent = 0;
        self.skipped_silent_slots = 0;
        self.slots_since_lint = 0;
        self.sample_rate = sample_rate;
        self.channels = channels;
        self.report = LintReport {
            profile: self.profile,
            summary: TakeSummary {
                sample_rate,
                channels,
                ..TakeSummary::default()
            },
            ..LintReport::default()
        };
        self.version = self.version.wrapping_add(1);
    }

    /// Buffer a 10 ms waveform peak until its enclosing 100 ms slot commits.
    /// Bumps `version` immediately when signal is active so the UI streams smoothly at 60 FPS.
    pub fn push_wave(&mut self, wp: WavePeak) {
        let active = wp.max[0].abs() > 1e-5
            || wp.min[0].abs() > 1e-5
            || wp.max[1].abs() > 1e-5
            || wp.min[1].abs() > 1e-5;
        if self.pending_waves.len() < 16 {
            self.pending_waves.push(wp);
        }
        if active || (!self.slots.is_empty() && self.consec_silent <= SILENCE_KEEP_SLOTS) {
            self.version = self.version.wrapping_add(1);
        }
    }

    /// Commit a 100 ms slot, discarding extended digital silence (> 2 s) while always
    /// retaining active audio, boundary silence, and any clip/over/click events.
    ///
    /// Returns `true` when it is time to run a periodic lint pass (on first slot, then every 200 ms).
    pub fn push_slot(&mut self, slot: Slot) -> bool {
        let has_event = slot.clips > 0 || slot.overs > 0 || slot.clicks > 0;
        if slot.is_silent && !has_event {
            self.consec_silent = self.consec_silent.saturating_add(1);
            // Discard extended idle digital silence beyond 2.0 s
            if self.consec_silent > SILENCE_KEEP_SLOTS {
                self.skipped_silent_slots = self.skipped_silent_slots.saturating_add(1);
                self.pending_waves.clear();
                return false;
            }
        } else {
            self.consec_silent = 0;
        }

        // Enforce linear memory bound
        if self.slots.len() >= MAX_SLOTS {
            self.slots.pop_front();
            for _ in 0..10 {
                self.waves.pop_front();
            }
        }
        self.slots.push_back(slot);

        // Normalize to exactly 10 wave peaks per retained 100 ms slot so waveform & lanes align 1:1
        if self.pending_waves.is_empty() {
            for _ in 0..10 {
                self.waves.push_back(WavePeak::default());
            }
        } else {
            let n = self.pending_waves.len();
            for i in 0..10 {
                let idx = (i * n / 10).min(n - 1);
                self.waves.push_back(self.pending_waves[idx]);
            }
            self.pending_waves.clear();
        }
        while self.waves.len() > MAX_WAVES {
            self.waves.pop_front();
        }

        self.version = self.version.wrapping_add(1);
        self.slots_since_lint = self.slots_since_lint.saturating_add(1);
        if self.slots.len() == 1 || self.slots_since_lint >= 2 {
            self.slots_since_lint = 0;
            true
        } else {
            false
        }
    }

    /// Total silent slots skipped in this take.
    #[inline]
    pub fn skipped_silent_slots(&self) -> u64 {
        self.skipped_silent_slots
    }

    /// Update the active lint profile and bump version.
    pub fn set_profile(&mut self, profile: LintProfile) {
        if self.profile != profile {
            self.profile = profile;
            self.version = self.version.wrapping_add(1);
        }
    }
}

impl Default for StoryStore {
    fn default() -> Self {
        Self::new()
    }
}
