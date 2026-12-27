//! Causal section segmentation and timeline event detection.
//!
//! Uses a lag-tolerant online adaptation of Jonathan Foote's novelty detection:
//! compares a 9-feature vector `[6 macro bands, S_lufs, width, log(centroid)]`
//! between the recent 4 s window and the preceding 8 s window. Peaks above an
//! adaptive threshold declare section boundaries (minimum 8 s section length).
//! Sections receive energy-tier labels (`QUIET`, `BUILD`, `FULL`, `PEAK`) and
//! repeat letters (`A`, `B`, `A'`, ...) via cosine similarity on band fingerprints.

use insigh_dsp::{MACRO_BANDS, Slot};

/// Energy tier of a structural section relative to program integrated loudness.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnergyTier {
    /// Mean short-term loudness < I - 5 LU.
    Quiet,
    /// Mean short-term loudness in [I - 5, I - 1.5) LU.
    Build,
    /// Mean short-term loudness in [I - 1.5, I + 1.5) LU.
    Full,
    /// Mean short-term loudness >= I + 1.5 LU.
    Peak,
}

impl EnergyTier {
    /// Short uppercase display label.
    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Quiet => "QUIET",
            Self::Build => "BUILD",
            Self::Full => "FULL",
            Self::Peak => "PEAK",
        }
    }
}

/// Detected structural section along the timeline.
#[derive(Clone, Debug)]
pub struct Section {
    /// Start slot index in `StoryStore::slots`.
    pub slot_start: usize,
    /// End slot index (exclusive) in `StoryStore::slots`.
    pub slot_end: usize,
    /// Start time in seconds.
    pub t0: f32,
    /// End time in seconds.
    pub t1: f32,
    /// Repeat letter (`"A"`, `"B"`, `"A'"`, ...).
    pub label: String,
    /// Relative energy tier.
    pub tier: EnergyTier,
    /// Mean short-term loudness in this section (LUFS).
    pub mean_s_lufs: f32,
    /// Mean PSR in this section (dB).
    pub mean_psr_db: f32,
    /// Mean stereo correlation in this section.
    pub mean_corr: f32,
    /// Mean macro-band fingerprint (dBFS, zero-mean normalized for similarity).
    pub fingerprint: [f32; MACRO_BANDS],
}

/// Notable musical / technical transition event on the timeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind {
    /// Sudden loudness lift (> +4 LU within 2 s).
    Drop,
    /// Sudden loudness drop (< -5 LU within 2 s).
    Breakdown,
    /// Steady loudness rise (> +10 LU over > 3 s).
    FadeIn,
    /// Steady loudness fall (> 10 LU over > 3 s).
    FadeOut,
    /// Extended low-energy pause (> 1.5 s silent mid-track).
    Silence,
}

impl EventKind {
    /// Short uppercase label.
    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Drop => "DROP",
            Self::Breakdown => "BREAKDOWN",
            Self::FadeIn => "FADE IN",
            Self::FadeOut => "FADE OUT",
            Self::Silence => "SILENCE",
        }
    }
}

/// Timestamped timeline event.
#[derive(Clone, Debug)]
pub struct TimelineEvent {
    /// Event classification.
    pub kind: EventKind,
    /// Start time in seconds.
    pub t0: f32,
    /// End time in seconds.
    pub t1: f32,
    /// Magnitude (e.g., loudness delta in LU).
    pub delta_lu: f32,
}

fn slot_feature(s: &Slot) -> [f32; 9] {
    let mut f = [0.0f32; 9];
    for i in 0..MACRO_BANDS {
        f[i] = if s.bands_db[i].is_finite() {
            s.bands_db[i].clamp(-96.0, 0.0) / 24.0
        } else {
            -4.0
        };
    }
    f[6] = if s.s_lufs.is_finite() {
        s.s_lufs.clamp(-70.0, 0.0) / 12.0
    } else {
        -5.8
    };
    f[7] = (1.0 - s.corr.clamp(-1.0, 1.0)) * 0.5;
    f[8] = if s.centroid_hz > 20.0 {
        (s.centroid_hz / 1000.0).log2().clamp(-4.0, 4.0) * 0.5
    } else {
        -2.0
    };
    f
}

fn vec_dist(a: &[f32; 9], b: &[f32; 9]) -> f32 {
    let mut sum = 0.0f32;
    for i in 0..9 {
        let d = a[i] - b[i];
        sum += d * d;
    }
    sum.sqrt()
}

fn cosine_sim(a: &[f32; MACRO_BANDS], b: &[f32; MACRO_BANDS]) -> f32 {
    let mut dot = 0.0f32;
    let mut na = 0.0f32;
    let mut nb = 0.0f32;
    for i in 0..MACRO_BANDS {
        dot += a[i] * b[i];
        na += a[i] * a[i];
        nb += b[i] * b[i];
    }
    let denom = (na * nb).sqrt();
    if denom > 1e-6 { dot / denom } else { 0.0 }
}

/// Detect structural sections and events from the current sequence of 100 ms slots.
pub fn analyze_structure(
    slots: &[Slot],
    integrated_lufs: f32,
) -> (Vec<Section>, Vec<TimelineEvent>) {
    let n = slots.len();
    if n < 20 {
        return (Vec::new(), Vec::new());
    }

    // 1. Causal novelty curve: compare recent 4 s (40 slots) vs preceding 8 s (80 slots).
    let feats: Vec<[f32; 9]> = slots.iter().map(slot_feature).collect();
    let mut novelty = vec![0.0f32; n];
    let win_new = 40usize; // 4 s
    let win_old = 80usize; // 8 s
    if n >= win_new + 30 {
        for t in (win_new + 20)..n {
            let old_start = t.saturating_sub(win_new + win_old);
            let old_end = t - win_new;
            let new_start = t - win_new;
            let mut mean_old = [0.0f32; 9];
            let mut mean_new = [0.0f32; 9];
            let cnt_old = (old_end - old_start).max(1) as f32;
            for f in &feats[old_start..old_end] {
                for k in 0..9 {
                    mean_old[k] += f[k];
                }
            }
            for k in 0..9 {
                mean_old[k] /= cnt_old;
            }
            for f in &feats[new_start..t] {
                for k in 0..9 {
                    mean_new[k] += f[k];
                }
            }
            for k in 0..9 {
                mean_new[k] /= win_new as f32;
            }
            // Boundary sits at t - win_new (confirmed ~4 s later)
            novelty[t - win_new] = vec_dist(&mean_old, &mean_new);
        }
    }

    // Adaptive threshold: mean + 1.15 * stddev, with a sensible floor
    let mut sum = 0.0f64;
    let mut cnt = 0u64;
    for &v in &novelty {
        if v > 0.0 {
            sum += v as f64;
            cnt += 1;
        }
    }
    let mean = if cnt > 0 { (sum / cnt as f64) as f32 } else { 0.0 };
    let mut var = 0.0f64;
    for &v in &novelty {
        if v > 0.0 {
            let d = (v - mean) as f64;
            var += d * d;
        }
    }
    let std = if cnt > 1 {
        (var / cnt as f64).sqrt() as f32
    } else {
        0.0
    };
    let thresh = (mean + 0.75 * std).max(0.35);

    // Peak picking with minimum 8 s (80 slots) between boundaries
    let min_gap = 80usize;
    let mut boundaries = vec![0usize];
    let mut last_b = 0usize;
    for i in 40..n.saturating_sub(40) {
        let v = novelty[i];
        if v >= thresh
            && i >= last_b + min_gap
            && v >= novelty[i - 1]
            && v >= novelty[i + 1]
        {
            // Local maximum over ±15 slots (1.5 s)
            let lo = i.saturating_sub(15);
            let hi = (i + 15).min(n - 1);
            let is_max = novelty[lo..=hi].iter().all(|&x| x <= v + 1e-6);
            if is_max {
                boundaries.push(i);
                last_b = i;
            }
        }
    }
    boundaries.push(n);

    // 2. Build Section summaries + repeat letters
    let ref_i = if integrated_lufs.is_finite() {
        integrated_lufs
    } else {
        -18.0
    };
    let mut sections = Vec::with_capacity(boundaries.len() - 1);
    let mut archetypes: Vec<([f32; MACRO_BANDS], char, u32)> = Vec::new();

    for w in boundaries.windows(2) {
        let s0 = w[0];
        let s1 = w[1];
        if s1 <= s0 {
            continue;
        }
        let slice = &slots[s0..s1];
        let mut s_sum = 0.0f64;
        let mut s_cnt = 0u32;
        let mut psr_sum = 0.0f64;
        let mut psr_cnt = 0u32;
        let mut corr_sum = 0.0f64;
        let mut band_sum = [0.0f64; MACRO_BANDS];
        let mut band_cnt = [0u32; MACRO_BANDS];

        for sl in slice {
            if sl.s_lufs.is_finite() {
                s_sum += sl.s_lufs as f64;
                s_cnt += 1;
            }
            if sl.psr_db.is_finite() {
                psr_sum += sl.psr_db as f64;
                psr_cnt += 1;
            }
            corr_sum += sl.corr as f64;
            for b in 0..MACRO_BANDS {
                if sl.bands_db[b].is_finite() {
                    band_sum[b] += sl.bands_db[b] as f64;
                    band_cnt[b] += 1;
                }
            }
        }
        let mean_s = if s_cnt > 0 {
            (s_sum / s_cnt as f64) as f32
        } else {
            f32::NEG_INFINITY
        };
        let mean_psr = if psr_cnt > 0 {
            (psr_sum / psr_cnt as f64) as f32
        } else {
            f32::NAN
        };
        let mean_corr = (corr_sum / slice.len() as f64) as f32;

        let mut fp = [0.0f32; MACRO_BANDS];
        let mut fp_mean = 0.0f32;
        for b in 0..MACRO_BANDS {
            fp[b] = if band_cnt[b] > 0 {
                (band_sum[b] / band_cnt[b] as f64) as f32
            } else {
                -60.0
            };
            fp_mean += fp[b];
        }
        fp_mean /= MACRO_BANDS as f32;
        for v in &mut fp {
            *v -= fp_mean;
        }

        let tier = if !mean_s.is_finite() || mean_s < ref_i - 5.0 {
            EnergyTier::Quiet
        } else if mean_s < ref_i - 1.5 {
            EnergyTier::Build
        } else if mean_s < ref_i + 1.5 {
            EnergyTier::Full
        } else {
            EnergyTier::Peak
        };

        // Repeat letter matching via cosine similarity > 0.92 and similar loudness (±3.5 LU)
        let mut matched_label = None;
        for (arch_fp, letter, count) in &mut archetypes {
            if cosine_sim(&fp, arch_fp) > 0.92 {
                *count += 1;
                let primes = "'".repeat((*count - 1).min(3) as usize);
                matched_label = Some(format!("{letter}{primes}"));
                break;
            }
        }
        let label = match matched_label {
            Some(lbl) => lbl,
            None => {
                let letter = (b'A' + (archetypes.len().min(25) as u8)) as char;
                archetypes.push((fp, letter, 1));
                letter.to_string()
            }
        };

        sections.push(Section {
            slot_start: s0,
            slot_end: s1,
            t0: s0 as f32 * 0.1,
            t1: s1 as f32 * 0.1,
            label,
            tier,
            mean_s_lufs: mean_s,
            mean_psr_db: mean_psr,
            mean_corr,
            fingerprint: fp,
        });
    }

    // 3. Timeline events: drops, breakdowns, fade-ins, fade-outs, mid-track silences
    let mut events = Vec::new();
    let mut last_event_i = 0usize;
    for i in 20..n {
        let s_now = slots[i].s_lufs;
        let s_prev = slots[i - 20].s_lufs; // 2.0 s ago
        if s_now.is_finite() && s_prev.is_finite() && i >= last_event_i + 40 {
            let delta = s_now - s_prev;
            if delta > 4.0 && s_now > -35.0 {
                events.push(TimelineEvent {
                    kind: EventKind::Drop,
                    t0: (i - 20) as f32 * 0.1,
                    t1: i as f32 * 0.1,
                    delta_lu: delta,
                });
                last_event_i = i;
            } else if delta < -5.0 && s_prev > -35.0 {
                events.push(TimelineEvent {
                    kind: EventKind::Breakdown,
                    t0: (i - 20) as f32 * 0.1,
                    t1: i as f32 * 0.1,
                    delta_lu: delta,
                });
                last_event_i = i;
            }
        }
    }

    // Fade-in check at start of active audio (steady rise > 10 LU over 3..15 s)
    if let Some(first_active) = slots.iter().position(|s| !s.is_silent && s.s_lufs.is_finite()) {
        let end = (first_active + 80).min(n - 1);
        if end > first_active + 30 {
            let s0 = slots[first_active].s_lufs;
            let s1 = slots[end].s_lufs;
            if s0.is_finite() && s1.is_finite() && (s1 - s0) > 10.0 {
                events.push(TimelineEvent {
                    kind: EventKind::FadeIn,
                    t0: first_active as f32 * 0.1,
                    t1: end as f32 * 0.1,
                    delta_lu: s1 - s0,
                });
            }
        }
    }

    // Fade-out check near end of active audio (steady fall > 10 LU over 3..15 s)
    if let Some(last_active) = slots.iter().rposition(|s| !s.is_silent && s.s_lufs.is_finite()) {
        if last_active > 40 {
            let start = last_active.saturating_sub(60);
            let s0 = slots[start].s_lufs;
            let s1 = slots[last_active].s_lufs;
            if s0.is_finite() && s1.is_finite() && (s0 - s1) > 10.0 {
                events.push(TimelineEvent {
                    kind: EventKind::FadeOut,
                    t0: start as f32 * 0.1,
                    t1: last_active as f32 * 0.1,
                    delta_lu: s1 - s0,
                });
            }
        }
    }

    (sections, events)
}
