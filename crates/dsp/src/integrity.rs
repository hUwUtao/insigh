//! Per-sample audio integrity detector: flat-top clipping, DC offset,
//! effective bit depth (LSB usage), discontinuity clicks, and digital-zero dropouts.
//!
//! Zero heap allocations after [`IntegrityAnalyzer::prepare`].

use crate::layout::MAX_CHANNELS;

/// Threshold for flat-top clipping detection (~ -0.1 dBFS).
const CLIP_LEVEL: f32 = 0.988_553_1;
/// Consecutive flat-top / ceiling samples required to count as a clip event.
const CLIP_RUN_LEN: u32 = 3;
/// Digital silence threshold (-140 dBFS).
const ZERO_THRESH: f32 = 1e-7;
/// Minimum 2nd-difference magnitude for a click to avoid noise-floor false positives.
const CLICK_MIN_D2: f32 = 0.04;
/// Multiplier over local 2nd-difference RMS to flag a click outlier.
const CLICK_SIGMA: f64 = 8.0;

/// Per-slot integrity summary drained every 100 ms.
#[derive(Clone, Copy, Debug, Default)]
pub struct IntegritySlot {
    /// Number of flat-top / ceiling clip events detected in this slot.
    pub clips: u16,
    /// Number of discontinuity click events detected in this slot.
    pub clicks: u16,
    /// Worst-channel DC offset magnitude in this slot, in dBFS.
    pub dc_db: f32,
    /// Longest digital-zero run observed during this slot, in ms.
    pub zero_run_max_ms: f32,
    /// Ongoing digital-zero run at the end of this slot, in ms.
    pub cur_zero_run_ms: f32,
    /// Bitwise OR of 24-bit integer sample magnitudes (for effective bit depth).
    pub lsb_mask: u32,
    /// Peak sample magnitude in this slot, in dBFS.
    pub slot_peak_db: f32,
    /// Mean-square RMS across channels in this slot, in dBFS.
    pub slot_rms_db: f32,
}

#[inline]
fn lin_to_db(x: f64) -> f32 {
    if x <= 1e-12 {
        f32::NEG_INFINITY
    } else {
        (20.0 * x.log10()) as f32
    }
}

/// Zero-allocation per-sample integrity analyzer.
pub struct IntegrityAnalyzer {
    sample_rate: f64,
    channels: usize,
    // Clipping state per channel
    prev_sample: [f32; MAX_CHANNELS],
    clip_run: [u32; MAX_CHANNELS],
    slot_clips: u16,
    // Click detector state per channel (2nd difference x[n] - 2x[n-1] + x[n-2])
    prev2_sample: [f32; MAX_CHANNELS],
    d2_rms_sq: [f64; MAX_CHANNELS],
    d2_alpha: f64,
    click_cooldown_samples: u32,
    click_cooldown: [u32; MAX_CHANNELS],
    slot_clicks: u16,
    // DC offset low-pass EMA per channel (~1 s time constant so 55 Hz bass never leaks as DC)
    dc_ema: [f64; MAX_CHANNELS],
    dc_alpha: f64,
    slot_frames: u32,
    // Digital zero run length (in frames)
    cur_zero_frames: u32,
    slot_max_zero_frames: u32,
    // Effective bit depth (24-bit fixed-point OR mask)
    slot_lsb_mask: u32,
    // Per-slot peak & RMS
    slot_peak_lin: f32,
    slot_sq_sum: f64,
}

impl IntegrityAnalyzer {
    /// Create an unprepared integrity analyzer.
    pub fn new() -> Self {
        Self {
            sample_rate: 48_000.0,
            channels: 2,
            prev_sample: [0.0; MAX_CHANNELS],
            clip_run: [0; MAX_CHANNELS],
            slot_clips: 0,
            prev2_sample: [0.0; MAX_CHANNELS],
            d2_rms_sq: [1e-8; MAX_CHANNELS],
            d2_alpha: 0.0005,
            click_cooldown_samples: 240,
            click_cooldown: [0; MAX_CHANNELS],
            slot_clicks: 0,
            dc_ema: [0.0; MAX_CHANNELS],
            dc_alpha: 0.00002,
            slot_frames: 0,
            cur_zero_frames: 0,
            slot_max_zero_frames: 0,
            slot_lsb_mask: 0,
            slot_peak_lin: 0.0,
            slot_sq_sum: 0.0,
        }
    }

    /// Configure sample rate and channel count, clearing all state.
    pub fn prepare(&mut self, sample_rate: f64, channels: usize) {
        self.sample_rate = sample_rate.max(8_000.0);
        self.channels = channels.clamp(1, MAX_CHANNELS);
        // ~0.25 s low-pass EMA for DC offset (rejects bass while converging within 1 s)
        self.dc_alpha = 1.0 - (-1.0 / (self.sample_rate * 0.25)).exp();
        // ~50 ms EMA for local 2nd-difference RMS
        self.d2_alpha = 1.0 - (-1.0 / (self.sample_rate * 0.05)).exp();
        // 5 ms click cooldown per channel so one transient doesn't double-count
        self.click_cooldown_samples = (self.sample_rate * 0.005).round().max(1.0) as u32;
        self.reset();
    }

    /// Reset all running and per-slot state.
    pub fn reset(&mut self) {
        self.prev_sample = [0.0; MAX_CHANNELS];
        self.clip_run = [0; MAX_CHANNELS];
        self.slot_clips = 0;
        self.prev2_sample = [0.0; MAX_CHANNELS];
        self.d2_rms_sq = [1e-8; MAX_CHANNELS];
        self.click_cooldown = [0; MAX_CHANNELS];
        self.slot_clicks = 0;
        self.dc_ema = [0.0; MAX_CHANNELS];
        self.slot_frames = 0;
        self.cur_zero_frames = 0;
        self.slot_max_zero_frames = 0;
        self.slot_lsb_mask = 0;
        self.slot_peak_lin = 0.0;
        self.slot_sq_sum = 0.0;
    }

    /// Process a single interleaved frame (`frame.len() >= self.channels`).
    #[inline]
    pub fn process_frame(&mut self, frame: &[f32]) {
        let ch = self.channels.min(frame.len());
        let mut all_zero = true;
        let alpha = self.d2_alpha;
        let one_minus_alpha = 1.0 - alpha;

        for c in 0..ch {
            let s = frame[c];
            let a = s.abs();

            if a > ZERO_THRESH {
                all_zero = false;
                // Map [-1, 1] to 24-bit signed integer and accumulate active bit mask.
                let q = (s.clamp(-1.0, 1.0) * 8_388_608.0).round() as i32;
                self.slot_lsb_mask |= q.unsigned_abs() & 0x00FF_FFFF;
            }

            if a > self.slot_peak_lin {
                self.slot_peak_lin = a;
            }
            self.slot_sq_sum += (s as f64) * (s as f64);
            self.dc_ema[c] = (1.0 - self.dc_alpha) * self.dc_ema[c] + self.dc_alpha * (s as f64);

            // 1. Flat-top / ceiling clip detection
            let prev = self.prev_sample[c];
            let at_ceil = a >= CLIP_LEVEL;
            let flat_top = at_ceil && ((s - prev).abs() <= 1e-4 || a >= 0.9999);
            if flat_top {
                self.clip_run[c] = self.clip_run[c].saturating_add(1);
                if self.clip_run[c] == CLIP_RUN_LEN {
                    self.slot_clips = self.slot_clips.saturating_add(1);
                }
            } else if at_ceil {
                self.clip_run[c] = 1;
            } else {
                self.clip_run[c] = 0;
            }

            // 2. Discontinuity click detection via 2nd difference
            let d2 = (s - 2.0 * prev + self.prev2_sample[c]).abs();
            let d2_f64 = d2 as f64;
            let local_rms = self.d2_rms_sq[c].sqrt().max(1e-4);
            if self.click_cooldown[c] > 0 {
                self.click_cooldown[c] -= 1;
            } else if d2 > CLICK_MIN_D2 && d2_f64 > CLICK_SIGMA * local_rms {
                self.slot_clicks = self.slot_clicks.saturating_add(1);
                self.click_cooldown[c] = self.click_cooldown_samples;
            }
            // Update local 2nd-diff RMS (clamped so a giant click doesn't blind the detector)
            let clamped = d2_f64.min(local_rms * 4.0);
            self.d2_rms_sq[c] = one_minus_alpha * self.d2_rms_sq[c] + alpha * (clamped * clamped);

            self.prev2_sample[c] = prev;
            self.prev_sample[c] = s;
        }

        if all_zero {
            self.cur_zero_frames = self.cur_zero_frames.saturating_add(1);
            if self.cur_zero_frames > self.slot_max_zero_frames {
                self.slot_max_zero_frames = self.cur_zero_frames;
            }
        } else {
            self.cur_zero_frames = 0;
        }

        self.slot_frames = self.slot_frames.saturating_add(1);
    }

    /// Drain the accumulated integrity metrics for the completed 100 ms slot.
    pub fn take_slot(&mut self) -> IntegritySlot {
        let frames = self.slot_frames.max(1) as f64;
        let ch = self.channels.max(1);
        let mut worst_dc = 0.0f64;
        for &v in self.dc_ema.iter().take(ch) {
            let m = v.abs();
            if m > worst_dc {
                worst_dc = m;
            }
        }
        let rms = (self.slot_sq_sum / (frames * ch as f64)).sqrt();
        let ms_per_frame = 1000.0 / self.sample_rate;

        let out = IntegritySlot {
            clips: self.slot_clips,
            clicks: self.slot_clicks,
            dc_db: lin_to_db(worst_dc),
            zero_run_max_ms: (self.slot_max_zero_frames as f64 * ms_per_frame) as f32,
            cur_zero_run_ms: (self.cur_zero_frames as f64 * ms_per_frame) as f32,
            lsb_mask: self.slot_lsb_mask,
            slot_peak_db: lin_to_db(self.slot_peak_lin as f64),
            slot_rms_db: lin_to_db(rms),
        };

        self.slot_clips = 0;
        self.slot_clicks = 0;
        self.slot_frames = 0;
        self.slot_max_zero_frames = 0;
        self.slot_lsb_mask = 0;
        self.slot_peak_lin = 0.0;
        self.slot_sq_sum = 0.0;
        out
    }
}

impl Default for IntegrityAnalyzer {
    fn default() -> Self {
        Self::new()
    }
}
