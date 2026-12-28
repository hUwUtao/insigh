//! Process-global lock-free Master/Slave link bus and zero-latency 6-band tonal-match EQ.
//!
//! Workflow:
//! - Place Insigh #1 earlier in the chain set to **SLAVE** (`EQ MATCH` or `TAP`).
//! - Place Insigh #2 at the end of the chain set to **MAIN**.
//! - **MAIN** publishes its 6-band tonal correction (`-bands_dev_db`, clamped to ±6 dB) lock-free
//!   via atomics to the shared `LinkBus`.
//! - **SLAVE (`EQ MATCH`)** reads those 6 band gains lock-free on its audio thread and applies a
//!   smooth, zero-latency 6-band mastering EQ (60 Hz shelf, 125 Hz, 350 Hz, 1 kHz, 3.5 kHz, 10 kHz
//!   shelf) scaled by `match_strength` (`0%..100%`).
//! - **SLAVE (`TAP`)** passes audio bit-exact while streaming its pre-chain spectrum to **MAIN**
//!   so **MAIN** displays a Pre vs Post ghost curve in `SPEC` (ideal when dialing Pro-Q in between).

use insigh_dsp::{MACRO_BANDS, MAX_CHANNELS};
use std::f64::consts::PI;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

/// Instance link role in a multi-instance mastering chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LinkRole {
    /// Standalone analyzer (bit-exact passthrough).
    #[default]
    Solo,
    /// End-of-chain master analyzer: publishes tonal correction & receives Slave pre-chain tap.
    Main,
    /// Pre-chain slave instance: listens to Main for EQ matching or taps pre-chain spectrum.
    Slave,
}

impl LinkRole {
    /// Short uppercase label.
    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Solo => "SOLO",
            Self::Main => "MAIN",
            Self::Slave => "SLAVE",
        }
    }

    /// Cycle forward.
    #[inline]
    pub const fn next(self) -> Self {
        match self {
            Self::Solo => Self::Main,
            Self::Main => Self::Slave,
            Self::Slave => Self::Solo,
        }
    }

    /// Cycle backward.
    #[inline]
    pub const fn prev(self) -> Self {
        match self {
            Self::Solo => Self::Slave,
            Self::Main => Self::Solo,
            Self::Slave => Self::Main,
        }
    }

    /// Convert to persisted byte.
    #[inline]
    pub const fn to_u8(self) -> u8 {
        match self {
            Self::Solo => 0,
            Self::Main => 1,
            Self::Slave => 2,
        }
    }

    /// Convert from persisted byte.
    #[inline]
    pub const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Main,
            2 => Self::Slave,
            _ => Self::Solo,
        }
    }
}

/// Operating mode when [`LinkRole::Slave`] is active.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SlaveMode {
    /// Apply smooth zero-latency 6-band EQ matching Main's tonal correction.
    #[default]
    EqMatch,
    /// Bit-exact passthrough; stream pre-chain spectrum to Main for Pro-Q / chain comparison.
    Tap,
}

impl SlaveMode {
    /// Short uppercase label.
    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::EqMatch => "EQ MATCH",
            Self::Tap => "PRE TAP",
        }
    }

    /// Toggle between EQ Match and Pre Tap.
    #[inline]
    pub const fn toggle(self) -> Self {
        match self {
            Self::EqMatch => Self::Tap,
            Self::Tap => Self::EqMatch,
        }
    }

    /// Convert to persisted byte.
    #[inline]
    pub const fn to_u8(self) -> u8 {
        match self {
            Self::EqMatch => 0,
            Self::Tap => 1,
        }
    }

    /// Convert from persisted byte.
    #[inline]
    pub const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Tap,
            _ => Self::EqMatch,
        }
    }
}

/// Process-global lock-free link bus shared across all Insigh instances in the DAW.
pub struct LinkBus {
    /// 6-band EQ correction gains published by Main (dB, stored as `f32::to_bits`).
    main_eq_db: [AtomicU32; MACRO_BANDS],
    /// Monotonic heartbeat incremented by Main whenever it publishes.
    main_pulse: AtomicU64,
    /// Monotonic heartbeat incremented by Slave whenever it publishes a pre-chain spectrum.
    slave_pulse: AtomicU64,
    /// Pre-chain normalized spectrum bins published by Slave (worker -> Main UI only, never audio thread).
    slave_bins: Mutex<Vec<f32>>,
}

impl LinkBus {
    fn new() -> Self {
        Self {
            main_eq_db: [
                AtomicU32::new(0.0f32.to_bits()),
                AtomicU32::new(0.0f32.to_bits()),
                AtomicU32::new(0.0f32.to_bits()),
                AtomicU32::new(0.0f32.to_bits()),
                AtomicU32::new(0.0f32.to_bits()),
                AtomicU32::new(0.0f32.to_bits()),
            ],
            main_pulse: AtomicU64::new(0),
            slave_pulse: AtomicU64::new(0),
            slave_bins: Mutex::new(Vec::new()),
        }
    }

    /// Publish 6-band tonal correction gains (in dB, clamped to ±6 dB) from Main's worker.
    pub fn publish_main_eq(&self, gains_db: [f32; MACRO_BANDS]) {
        for (i, &g) in gains_db.iter().enumerate() {
            let clamped = if g.is_finite() { g.clamp(-6.0, 6.0) } else { 0.0 };
            self.main_eq_db[i].store(clamped.to_bits(), Ordering::Relaxed);
        }
        self.main_pulse.fetch_add(1, Ordering::Release);
    }

    /// Lock-free read of Main's 6-band EQ correction gains (safe on audio thread).
    #[inline]
    pub fn read_main_eq(&self) -> ([f32; MACRO_BANDS], u64) {
        let pulse = self.main_pulse.load(Ordering::Acquire);
        let mut out = [0.0f32; MACRO_BANDS];
        for (i, slot) in self.main_eq_db.iter().enumerate() {
            let v = f32::from_bits(slot.load(Ordering::Relaxed));
            out[i] = if v.is_finite() { v.clamp(-6.0, 6.0) } else { 0.0 };
        }
        (out, pulse)
    }

    /// Publish pre-chain spectrum bins from Slave's worker thread.
    pub fn publish_slave_spectrum(&self, bins: &[f32]) {
        if let Ok(mut dst) = self.slave_bins.try_lock() {
            if dst.len() != bins.len() {
                dst.resize(bins.len(), 0.0);
            }
            dst.copy_from_slice(bins);
            self.slave_pulse.fetch_add(1, Ordering::Release);
        }
    }

    /// Non-blocking copy of Slave's latest pre-chain spectrum for Main's `SPEC` overlay.
    pub fn read_slave_spectrum(&self, dst: &mut Vec<f32>) -> u64 {
        let pulse = self.slave_pulse.load(Ordering::Acquire);
        if pulse == 0 {
            return 0;
        }
        if let Ok(src) = self.slave_bins.try_lock() {
            if dst.len() != src.len() {
                dst.resize(src.len(), 0.0);
            }
            dst.copy_from_slice(&src);
        }
        pulse
    }

    /// Current heartbeat counters `(main_pulse, slave_pulse)`.
    #[inline]
    pub fn pulses(&self) -> (u64, u64) {
        (
            self.main_pulse.load(Ordering::Acquire),
            self.slave_pulse.load(Ordering::Acquire),
        )
    }
}

/// Access the process-global Insigh link bus.
pub fn global_link_bus() -> &'static LinkBus {
    static BUS: OnceLock<LinkBus> = OnceLock::new();
    BUS.get_or_init(LinkBus::new)
}

#[derive(Clone, Copy, Debug)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl Default for Biquad {
    fn default() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            z1: 0.0,
            z2: 0.0,
        }
    }
}

impl Biquad {
    fn set_identity(&mut self) {
        self.b0 = 1.0;
        self.b1 = 0.0;
        self.b2 = 0.0;
        self.a1 = 0.0;
        self.a2 = 0.0;
    }

    fn set_peaking(&mut self, fs: f64, fc: f64, q: f64, gain_db: f64) {
        if gain_db.abs() < 0.02 {
            self.set_identity();
            return;
        }
        let a = 10.0_f64.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * (fc / fs.max(8_000.0)).clamp(1e-4, 0.45);
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q);
        let a0 = 1.0 + alpha / a;
        self.b0 = (1.0 + alpha * a) / a0;
        self.b1 = (-2.0 * cos_w0) / a0;
        self.b2 = (1.0 - alpha * a) / a0;
        self.a1 = (-2.0 * cos_w0) / a0;
        self.a2 = (1.0 - alpha / a) / a0;
    }

    fn set_low_shelf(&mut self, fs: f64, fc: f64, gain_db: f64) {
        if gain_db.abs() < 0.02 {
            self.set_identity();
            return;
        }
        let a = 10.0_f64.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * (fc / fs.max(8_000.0)).clamp(1e-4, 0.45);
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * (sin_w0 * 0.707_106_78); // S = 1.0
        let a0 = (a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha;
        self.b0 = (a * ((a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha)) / a0;
        self.b1 = (2.0 * a * ((a - 1.0) - (a + 1.0) * cos_w0)) / a0;
        self.b2 = (a * ((a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha)) / a0;
        self.a1 = (-2.0 * ((a - 1.0) + (a + 1.0) * cos_w0)) / a0;
        self.a2 = ((a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha) / a0;
    }

    fn set_high_shelf(&mut self, fs: f64, fc: f64, gain_db: f64) {
        if gain_db.abs() < 0.02 {
            self.set_identity();
            return;
        }
        let a = 10.0_f64.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * (fc / fs.max(8_000.0)).clamp(1e-4, 0.45);
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * (sin_w0 * 0.707_106_78);
        let a0 = (a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha;
        self.b0 = (a * ((a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha)) / a0;
        self.b1 = (-2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w0)) / a0;
        self.b2 = (a * ((a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha)) / a0;
        self.a1 = (2.0 * ((a - 1.0) - (a + 1.0) * cos_w0)) / a0;
        self.a2 = ((a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha) / a0;
    }

    #[inline]
    fn process(&mut self, x: f64) -> f64 {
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

/// Zero-latency, zero-allocation 6-band tonal-match EQ for [`LinkRole::Slave`] (`EqMatch` mode).
pub struct MatchEq {
    sample_rate: f64,
    cur_gains_db: [f32; MACRO_BANDS],
    filters: [[Biquad; MACRO_BANDS]; MAX_CHANNELS],
}

impl MatchEq {
    /// Center frequencies matching the 6 macro bands: Sub, Bass, Low-Mid, Mid, Presence, Air.
    const FREQS: [f64; MACRO_BANDS] = [55.0, 125.0, 350.0, 1_000.0, 3_500.0, 10_000.0];
    const QS: [f64; MACRO_BANDS] = [0.7, 0.85, 1.0, 0.85, 0.85, 0.7];

    /// Create a new flat 6-band EQ.
    pub fn new() -> Self {
        Self {
            sample_rate: 48_000.0,
            cur_gains_db: [0.0; MACRO_BANDS],
            filters: [[Biquad::default(); MACRO_BANDS]; MAX_CHANNELS],
        }
    }

    /// Update sample rate and clear filter delay lines.
    pub fn prepare(&mut self, sample_rate: f64) {
        self.sample_rate = sample_rate.max(8_000.0);
        self.reset();
    }

    /// Clear filter delay lines and reset gains to 0 dB.
    pub fn reset(&mut self) {
        self.cur_gains_db = [0.0; MACRO_BANDS];
        for ch in &mut self.filters {
            for b in ch {
                b.set_identity();
                b.reset();
            }
        }
    }

    /// Smoothly approach `target_db * strength` and process a channel slice in-place.
    pub fn update_targets(&mut self, target_db: [f32; MACRO_BANDS], strength: f32, num_frames: usize) {
        // ~250 ms exponential smoothing so EQ moves musically without zipper noise
        let dt = num_frames as f64 / self.sample_rate.max(8_000.0);
        let alpha = (1.0 - (-dt / 0.25).exp()) as f32;
        let s = strength.clamp(0.0, 1.0);
        for b in 0..MACRO_BANDS {
            let desired = (target_db[b] * s).clamp(-6.0, 6.0);
            let next = self.cur_gains_db[b] + (desired - self.cur_gains_db[b]) * alpha;
            if (next - self.cur_gains_db[b]).abs() > 0.005 || next.abs() < 0.01 {
                self.cur_gains_db[b] = next;
                let g = next as f64;
                let fs = self.sample_rate;
                let fc = Self::FREQS[b];
                let q = Self::QS[b];
                for ch in 0..MAX_CHANNELS {
                    match b {
                        0 => self.filters[ch][b].set_low_shelf(fs, fc, g),
                        5 => self.filters[ch][b].set_high_shelf(fs, fc, g),
                        _ => self.filters[ch][b].set_peaking(fs, fc, q, g),
                    }
                }
            }
        }
    }

    /// Process a single channel buffer in-place (zero allocations).
    #[inline]
    pub fn process_channel(&mut self, ch_idx: usize, buf: &mut [f32]) {
        if ch_idx >= MAX_CHANNELS {
            return;
        }
        let bank = &mut self.filters[ch_idx];
        for s in buf.iter_mut() {
            let mut x = *s as f64;
            for bq in bank.iter_mut() {
                x = bq.process(x);
            }
            *s = x as f32;
        }
    }
}

impl Default for MatchEq {
    fn default() -> Self {
        Self::new()
    }
}
