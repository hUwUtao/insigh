//! The 20 mastering checkup lint rules, take-level summary computation, and scorecard.

use crate::profile::{DeliveryProfile, LintProfile};
use crate::sections::Section;
use crate::store::TakeSummary;
use insigh_dsp::{MACRO_BANDS, MACRO_LABELS, Slot, THIRD_OCT_BANDS, THIRD_OCT_CENTERS_HZ};

/// Severity of a linter finding.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// Informational observation (e.g. normalization gain or arrangement note).
    Info,
    /// Worth reviewing before delivery.
    Warn,
    /// Likely QC failure or audible defect.
    Fail,
}

impl Severity {
    /// Short uppercase label.
    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Info => "INFO",
            Self::Warn => "WARN",
            Self::Fail => "FAIL",
        }
    }

    /// Lowercase JSON identifier.
    #[inline]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Fail => "fail",
        }
    }
}

/// Overall pass/info/warn/fail state for one rule on the 20-dot scorecard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckStatus {
    /// Passed with no issues.
    Pass,
    /// Informational note only.
    Info,
    /// Warning triggered.
    Warn,
    /// Failure triggered.
    Fail,
}

/// High-level category for collapsible grouped findings in the UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RuleCategory {
    /// Loudness targets & peak ceilings.
    Loud,
    /// Micro/macro dynamics & limiting.
    Dyn,
    /// Tonal balance, tilt, resonances, sub/bandlimit.
    Tone,
    /// Phase, low-end mono, L/R balance.
    Stereo,
    /// DC, bit depth, clicks, dropouts/edges.
    Integ,
}

impl RuleCategory {
    /// All 5 categories in display order.
    pub const ALL: [Self; 5] = [
        Self::Loud,
        Self::Dyn,
        Self::Tone,
        Self::Stereo,
        Self::Integ,
    ];

    /// Short uppercase header label.
    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Loud => "LOUD / PEAK",
            Self::Dyn => "DYNAMICS",
            Self::Tone => "TONAL",
            Self::Stereo => "STEREO",
            Self::Integ => "INTEGRITY",
        }
    }

    /// Zero-based index `[0..5]`.
    #[inline]
    pub const fn index(self) -> usize {
        match self {
            Self::Loud => 0,
            Self::Dyn => 1,
            Self::Tone => 2,
            Self::Stereo => 3,
            Self::Integ => 4,
        }
    }
}

/// Identifier for each of the 20 built-in mastering checkup rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RuleId {
    /// 1. Integrated loudness vs delivery target + normalization gain.
    LoudTarget,
    /// 2. True peak ceiling & inter-sample overs.
    PeakTrue,
    /// 3. On-sample flat-top clipping.
    PeakClip,
    /// 4. Upward normalization peak-headroom limit.
    LoudUpHeadroom,
    /// 5. Short-term micro-dynamics (PSR) in loud passages.
    DynPsr,
    /// 6. Program PLR and TT-DR score.
    DynPlrDr,
    /// 7. Macro-dynamics (LRA + section spread).
    DynMacro,
    /// 8. Brickwall peak plateau share.
    DynPlateau,
    /// 9. 6-band LTAS tonal balance vs reference profile.
    ToneBalance,
    /// 10. Spectral tilt (100 Hz .. 10 kHz) vs reference slope.
    ToneTilt,
    /// 11. Narrow persistent spectral resonance.
    ToneResonance,
    /// 12. Subsonic rumble (< 30 Hz vs 30–60 Hz).
    ToneSub,
    /// 13. Band-limit cutoff (lossy source) / ultrasonic content.
    ToneBandlimit,
    /// 14. Full-band phase correlation & mono fold loudness loss.
    StereoMono,
    /// 15. Low-end (< 150 Hz) mono compatibility.
    StereoLowEnd,
    /// 16. Long-term L/R loudness balance.
    StereoBalance,
    /// 17. DC offset.
    IntegDc,
    /// 18. Effective bit depth & noise floor.
    IntegBits,
    /// 19. Discontinuity clicks.
    IntegClick,
    /// 20. Mid-program dropouts & abrupt edges.
    IntegEdges,
}

impl RuleId {
    /// All 20 rules in canonical order.
    pub const ALL: [Self; 20] = [
        Self::LoudTarget,
        Self::PeakTrue,
        Self::PeakClip,
        Self::LoudUpHeadroom,
        Self::DynPsr,
        Self::DynPlrDr,
        Self::DynMacro,
        Self::DynPlateau,
        Self::ToneBalance,
        Self::ToneTilt,
        Self::ToneResonance,
        Self::ToneSub,
        Self::ToneBandlimit,
        Self::StereoMono,
        Self::StereoLowEnd,
        Self::StereoBalance,
        Self::IntegDc,
        Self::IntegBits,
        Self::IntegClick,
        Self::IntegEdges,
    ];

    /// Category for collapsible UI grouping.
    #[inline]
    pub const fn category(self) -> RuleCategory {
        match self {
            Self::LoudTarget | Self::PeakTrue | Self::PeakClip | Self::LoudUpHeadroom => {
                RuleCategory::Loud
            }
            Self::DynPsr | Self::DynPlrDr | Self::DynMacro | Self::DynPlateau => RuleCategory::Dyn,
            Self::ToneBalance
            | Self::ToneTilt
            | Self::ToneResonance
            | Self::ToneSub
            | Self::ToneBandlimit => RuleCategory::Tone,
            Self::StereoMono | Self::StereoLowEnd | Self::StereoBalance => RuleCategory::Stereo,
            Self::IntegDc | Self::IntegBits | Self::IntegClick | Self::IntegEdges => {
                RuleCategory::Integ
            }
        }
    }

    /// Machine-readable rule code.
    #[inline]
    pub const fn code(self) -> &'static str {
        match self {
            Self::LoudTarget => "LOUD.TARGET",
            Self::PeakTrue => "PEAK.TRUE",
            Self::PeakClip => "PEAK.CLIP",
            Self::LoudUpHeadroom => "LOUD.UPHEADROOM",
            Self::DynPsr => "DYN.PSR",
            Self::DynPlrDr => "DYN.PLR_DR",
            Self::DynMacro => "DYN.MACRO",
            Self::DynPlateau => "DYN.PLATEAU",
            Self::ToneBalance => "TONE.BALANCE",
            Self::ToneTilt => "TONE.TILT",
            Self::ToneResonance => "TONE.RESONANCE",
            Self::ToneSub => "TONE.SUB",
            Self::ToneBandlimit => "TONE.BANDLIMIT",
            Self::StereoMono => "STEREO.MONO",
            Self::StereoLowEnd => "STEREO.LOWEND",
            Self::StereoBalance => "STEREO.BALANCE",
            Self::IntegDc => "INTEG.DC",
            Self::IntegBits => "INTEG.BITS",
            Self::IntegClick => "INTEG.CLICK",
            Self::IntegEdges => "INTEG.EDGES",
        }
    }
}

/// One entry in the 20-rule scorecard.
#[derive(Clone, Copy, Debug)]
pub struct RuleScore {
    /// Rule identifier.
    pub rule: RuleId,
    /// Worst status observed for this rule.
    pub status: CheckStatus,
}

/// Timestamped finding emitted by a rule.
#[derive(Clone, Debug)]
pub struct Finding {
    /// Rule that produced this finding.
    pub rule: RuleId,
    /// Severity level.
    pub severity: Severity,
    /// Start time in seconds (in timeline coordinates).
    pub t0: f32,
    /// End time in seconds.
    pub t1: f32,
    /// Primary numeric value associated with the finding.
    pub value: f32,
    /// Concise human-readable message (uppercase-friendly for 5x7 font).
    pub msg: String,
}

fn freq_to_note_short(freq: f32) -> String {
    if !freq.is_finite() || freq < 16.0 {
        return String::new();
    }
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let midi = (69.0 + 12.0 * (freq / 440.0).log2()).round() as i32;
    let idx = midi.rem_euclid(12) as usize;
    let oct = midi.div_euclid(12) - 1;
    format!("{}{}", NAMES[idx], oct)
}

#[inline]
fn db_to_pow(db: f32) -> f64 {
    if !db.is_finite() || db < -140.0 {
        0.0
    } else {
        10.0_f64.powf(db as f64 / 10.0)
    }
}

#[inline]
fn pow_to_db(p: f64) -> f32 {
    if p <= 1e-16 {
        f32::NEG_INFINITY
    } else {
        (10.0 * p.log10()) as f32
    }
}

/// Compute aggregate take-level statistics (TT-DR, loudness-gated LTAS, tilt, etc.).
pub fn compute_summary(
    slots: &[Slot],
    profile: LintProfile,
    sample_rate: f64,
    channels: usize,
    skipped_silent_slots: u64,
) -> TakeSummary {
    let mut sum = TakeSummary {
        sample_rate,
        channels,
        duration_s: slots.len() as f32 * 0.1,
        skipped_silent_slots,
        ..TakeSummary::default()
    };
    if slots.is_empty() {
        return sum;
    }

    // Latest integrated / LRA from the last slot with finite values
    for s in slots.iter().rev() {
        if !sum.integrated_lufs.is_finite() && s.i_lufs.is_finite() {
            sum.integrated_lufs = s.i_lufs;
            sum.lra_lu = s.lra_lu;
            break;
        }
    }

    let mut max_tp = f32::NEG_INFINITY;
    let mut max_sp = f32::NEG_INFINITY;
    let mut worst_dc = f32::NEG_INFINITY;
    let mut noise_floor = f32::INFINITY;
    let mut lsb_or = 0u32;
    let mut bal_sum = 0.0f64;
    let mut corr_sum = 0.0f64;
    let mut corr_low_sum = 0.0f64;
    let mut active_cnt = 0u32;

    // Loudness-gated LTAS (include slots above -60 LUFS or I - 15 LU)
    let gate_lufs = if sum.integrated_lufs.is_finite() {
        (sum.integrated_lufs - 15.0).max(-60.0)
    } else {
        -60.0
    };
    let mut macro_pow = [0.0f64; MACRO_BANDS];
    let mut third_pow = [0.0f64; THIRD_OCT_BANDS];
    let mut ltas_cnt = 0u32;

    for s in slots {
        if s.tp_db > max_tp {
            max_tp = s.tp_db;
        }
        if s.peak_db > max_sp {
            max_sp = s.peak_db;
        }
        sum.total_clips = sum.total_clips.saturating_add(s.clips as u32);
        sum.total_overs = sum.total_overs.saturating_add(s.overs as u32);
        sum.total_clicks = sum.total_clicks.saturating_add(s.clicks as u32);
        lsb_or |= s.lsb_mask;

        if !s.is_silent {
            if s.dc_db.is_finite() && s.dc_db > worst_dc {
                worst_dc = s.dc_db;
            }
            if s.rms_db.is_finite() && s.rms_db > -135.0 && s.rms_db < noise_floor {
                noise_floor = s.rms_db;
            }
            bal_sum += s.balance_db as f64;
            corr_sum += s.corr as f64;
            corr_low_sum += s.corr_low as f64;
            active_cnt += 1;
        }

        let slot_loud = if s.m_lufs.is_finite() {
            s.m_lufs
        } else {
            s.rms_db
        };
        if !s.is_silent && slot_loud.is_finite() && slot_loud >= gate_lufs {
            for b in 0..MACRO_BANDS {
                macro_pow[b] += db_to_pow(s.bands_db[b]);
            }
            for b in 0..THIRD_OCT_BANDS {
                third_pow[b] += db_to_pow(s.third_oct_db[b]);
            }
            ltas_cnt += 1;
        }
    }

    sum.max_true_peak_db = max_tp;
    sum.max_sample_peak_db = max_sp;
    if sum.integrated_lufs.is_finite() && max_tp.is_finite() {
        sum.plr_db = max_tp - sum.integrated_lufs;
    }
    sum.worst_dc_db = worst_dc;
    sum.noise_floor_db = if noise_floor.is_finite() {
        noise_floor
    } else {
        f32::NEG_INFINITY
    };
    if active_cnt > 0 {
        let inv = 1.0 / active_cnt as f64;
        sum.mean_balance_db = (bal_sum * inv) as f32;
        sum.mean_corr = (corr_sum * inv) as f32;
        sum.mean_corr_low = (corr_low_sum * inv) as f32;
    }

    // Effective bit depth from lowest active bit in 24-bit fixed point
    if lsb_or != 0 {
        let tz = lsb_or.trailing_zeros().min(23);
        sum.effective_bits = (24 - tz) as u8;
    }

    // TT-DR score: 3-second blocks (30 slots), top-20% quadratic-mean RMS, 2nd-highest block peak
    let mut block_rms_pow = Vec::new();
    let mut block_peaks = Vec::new();
    for chunk in slots.chunks(30) {
        if chunk.len() < 10 {
            continue;
        }
        let mut p_sum = 0.0f64;
        let mut pk = f32::NEG_INFINITY;
        for s in chunk {
            p_sum += db_to_pow(s.rms_db);
            if s.peak_db > pk {
                pk = s.peak_db;
            }
        }
        let mean_p = p_sum / chunk.len() as f64;
        if mean_p > 1e-12 && pk.is_finite() {
            block_rms_pow.push(mean_p);
            block_peaks.push(pk);
        }
    }
    if !block_rms_pow.is_empty() {
        block_rms_pow.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
        block_peaks.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
        let top_n = ((block_rms_pow.len() as f64 * 0.20).ceil() as usize).max(1);
        let top_rms_pow: f64 = block_rms_pow[..top_n].iter().sum::<f64>() / top_n as f64;
        let top_rms_db = pow_to_db(top_rms_pow);
        let ref_peak = if block_peaks.len() >= 2 {
            block_peaks[1]
        } else {
            block_peaks[0]
        };
        if top_rms_db.is_finite() && ref_peak.is_finite() {
            sum.dr_score = (ref_peak - top_rms_db).max(0.0);
        }
    }

    // Loudness-gated LTAS + macro-band deviation + spectral tilt
    if ltas_cnt > 0 {
        let inv = 1.0 / ltas_cnt as f64;
        let mut finite_sum = 0.0f32;
        let mut finite_cnt = 0usize;
        for b in 0..MACRO_BANDS {
            sum.ltas_macro_db[b] = pow_to_db(macro_pow[b] * inv);
            if sum.ltas_macro_db[b].is_finite() {
                finite_sum += sum.ltas_macro_db[b];
                finite_cnt += 1;
            }
        }
        if finite_cnt > 0 {
            let mean_db = finite_sum / finite_cnt as f32;
            let target = profile.reference.macro_target_rel_db();
            for b in 0..MACRO_BANDS {
                if sum.ltas_macro_db[b].is_finite() {
                    let rel = sum.ltas_macro_db[b] - mean_db;
                    sum.bands_dev_db[b] = rel - target[b];
                }
            }
        }
        for b in 0..THIRD_OCT_BANDS {
            sum.ltas_third_db[b] = pow_to_db(third_pow[b] * inv);
        }

        // Least-squares spectral tilt over 100 Hz .. 10 kHz (1/3-octave indices 7..=27)
        let mut sx = 0.0f64;
        let mut sy = 0.0f64;
        let mut sxx = 0.0f64;
        let mut sxy = 0.0f64;
        let mut k = 0u32;
        for idx in 7..=27 {
            let y = sum.ltas_third_db[idx];
            if y.is_finite() && y > -110.0 {
                let x = (THIRD_OCT_CENTERS_HZ[idx] / 1000.0).log2() as f64;
                sx += x;
                sy += y as f64;
                sxx += x * x;
                sxy += x * (y as f64);
                k += 1;
            }
        }
        if k >= 4 {
            let denom = (k as f64) * sxx - sx * sx;
            if denom.abs() > 1e-6 {
                sum.tilt_db_per_oct = (((k as f64) * sxy - sx * sy) / denom) as f32;
            }
        }
    }

    sum
}

/// Merge adjacent per-slot predicate hits into contiguous `(t0, t1, peak_val)` spans.
fn collect_spans<F>(slots: &[Slot], max_gap_slots: usize, mut pred: F) -> Vec<(f32, f32, f32)>
where
    F: FnMut(&Slot) -> Option<f32>,
{
    let mut out = Vec::new();
    let mut cur: Option<(usize, usize, f32)> = None;
    for (i, s) in slots.iter().enumerate() {
        if let Some(val) = pred(s) {
            match &mut cur {
                Some((_, end, best)) if i <= *end + max_gap_slots => {
                    *end = i;
                    if val.abs() > best.abs() {
                        *best = val;
                    }
                }
                Some((start, end, best)) => {
                    out.push((*start as f32 * 0.1, (*end + 1) as f32 * 0.1, *best));
                    cur = Some((i, i, val));
                }
                None => cur = Some((i, i, val)),
            }
        }
    }
    if let Some((start, end, best)) = cur {
        out.push((start as f32 * 0.1, (end + 1) as f32 * 0.1, best));
    }
    out
}

/// Run all 20 mastering checkup rules and return `(scorecard, findings)`.
pub fn run_all_rules(
    summary: &TakeSummary,
    slots: &[Slot],
    sections: &[Section],
    profile: LintProfile,
) -> (Vec<RuleScore>, Vec<Finding>) {
    let mut findings = Vec::new();
    let dur = summary.duration_s;

    if slots.is_empty() {
        let scorecard = RuleId::ALL
            .iter()
            .map(|&rule| RuleScore {
                rule,
                status: CheckStatus::Pass,
            })
            .collect();
        return (scorecard, findings);
    }

    let deliv = profile.delivery;
    let target_i = deliv.target_lufs();
    let i_lufs = summary.integrated_lufs;
    let tp_ceil = deliv.true_peak_ceiling(i_lufs);

    // 1. LOUD.TARGET
    if i_lufs.is_finite() {
        let norm_gain = target_i - i_lufs;
        if deliv.is_broadcast() {
            let tol = deliv.broadcast_tol_lu();
            if norm_gain.abs() > tol {
                findings.push(Finding {
                    rule: RuleId::LoudTarget,
                    severity: Severity::Fail,
                    t0: 0.0,
                    t1: dur,
                    value: i_lufs,
                    msg: format!(
                        "{}: I {i_lufs:+.1} -> TRIM {:+.1} DB (TGT {target_i:+.0})",
                        deliv.label(),
                        norm_gain
                    ),
                });
            } else {
                findings.push(Finding {
                    rule: RuleId::LoudTarget,
                    severity: Severity::Info,
                    t0: 0.0,
                    t1: dur,
                    value: i_lufs,
                    msg: format!("{}: I {i_lufs:+.1} OK", deliv.label()),
                });
            }
        } else {
            let action = if norm_gain < -0.2 {
                format!("NORM {norm_gain:+.1} DB")
            } else if norm_gain > 0.2 {
                if deliv.turns_up_quiet() {
                    format!("NORM {norm_gain:+.1} DB")
                } else {
                    format!("{norm_gain:+.1} LU UNDER (NO BOOST)")
                }
            } else {
                "ON TARGET".to_owned()
            };
            findings.push(Finding {
                rule: RuleId::LoudTarget,
                severity: Severity::Info,
                t0: 0.0,
                t1: dur,
                value: norm_gain,
                msg: format!("{}: I {i_lufs:+.1} -> {action}", deliv.label()),
            });
        }
    }

    // 2. PEAK.TRUE
    if summary.max_true_peak_db.is_finite() && summary.max_true_peak_db > tp_ceil {
        let spans = collect_spans(slots, 3, |s| {
            if s.tp_db.is_finite() && s.tp_db > tp_ceil {
                Some(s.tp_db)
            } else {
                None
            }
        });
        let (t0, t1) = spans
            .first()
            .map(|x| (x.0, x.1))
            .unwrap_or((0.0, dur));
        findings.push(Finding {
            rule: RuleId::PeakTrue,
            severity: Severity::Fail,
            t0,
            t1,
            value: summary.max_true_peak_db,
            msg: format!(
                "TP {:+.1} > {:+.1} -> LOWER LIMITER CEIL",
                summary.max_true_peak_db, tp_ceil
            ),
        });
    }

    // 3. PEAK.CLIP
    if summary.total_clips > 0 {
        let spans = collect_spans(slots, 2, |s| {
            if s.clips > 0 {
                Some(s.clips as f32)
            } else {
                None
            }
        });
        for (t0, t1, _) in spans.iter().take(4) {
            findings.push(Finding {
                rule: RuleId::PeakClip,
                severity: Severity::Fail,
                t0: *t0,
                t1: *t1,
                value: summary.total_clips as f32,
                msg: format!(
                    "FLAT CLIP ({}X) -> REDUCE GAIN / LIMIT",
                    summary.total_clips
                ),
            });
        }
    }

    // 4. LOUD.UPHEADROOM
    if deliv.turns_up_quiet() && i_lufs.is_finite() && summary.max_true_peak_db.is_finite() {
        let needed_boost = target_i - i_lufs;
        let available_headroom = (-1.0 - summary.max_true_peak_db).max(0.0);
        if needed_boost > 1.0 && available_headroom + 0.5 < needed_boost {
            let shortfall = needed_boost - available_headroom;
            findings.push(Finding {
                rule: RuleId::LoudUpHeadroom,
                severity: Severity::Warn,
                t0: 0.0,
                t1: dur,
                value: shortfall,
                msg: format!(
                    "PEAK CAPS BOOST (-{shortfall:.1} DB) -> TAME PEAKS"
                ),
            });
        }
    }

    // 5. DYN.PSR (loud passages S > I - 6)
    if i_lufs.is_finite() {
        let loud_gate = i_lufs - 6.0;
        let mut loud_cnt = 0u32;
        let mut lt8_cnt = 0u32;
        let mut lt6_cnt = 0u32;
        let mut min_psr = f32::INFINITY;
        for s in slots {
            if s.s_lufs.is_finite() && s.s_lufs > loud_gate && s.psr_db.is_finite() {
                loud_cnt += 1;
                if s.psr_db < 8.0 {
                    lt8_cnt += 1;
                }
                if s.psr_db < 6.0 {
                    lt6_cnt += 1;
                }
                if s.psr_db < min_psr {
                    min_psr = s.psr_db;
                }
            }
        }
        if loud_cnt >= 10 {
            let frac8 = lt8_cnt as f32 / loud_cnt as f32;
            let frac6 = lt6_cnt as f32 / loud_cnt as f32;
            if frac6 > 0.20 {
                let spans = collect_spans(slots, 5, |s| {
                    if s.s_lufs.is_finite() && s.s_lufs > loud_gate && s.psr_db < 6.0 {
                        Some(s.psr_db)
                    } else {
                        None
                    }
                });
                let (t0, t1) = spans.first().map(|x| (x.0, x.1)).unwrap_or((0.0, dur));
                findings.push(Finding {
                    rule: RuleId::DynPsr,
                    severity: Severity::Fail,
                    t0,
                    t1,
                    value: min_psr,
                    msg: format!(
                        "PSR {min_psr:.1} DB (<6) -> EASE LIMITER DRIVE"
                    ),
                });
            } else if frac8 > 0.20 {
                let spans = collect_spans(slots, 5, |s| {
                    if s.s_lufs.is_finite() && s.s_lufs > loud_gate && s.psr_db < 8.0 {
                        Some(s.psr_db)
                    } else {
                        None
                    }
                });
                let (t0, t1) = spans.first().map(|x| (x.0, x.1)).unwrap_or((0.0, dur));
                findings.push(Finding {
                    rule: RuleId::DynPsr,
                    severity: Severity::Warn,
                    t0,
                    t1,
                    value: min_psr,
                    msg: format!(
                        "PSR {min_psr:.1} DB (<8) -> CHECK PUNCH / LIMIT"
                    ),
                });
            }
        }
    }

    // 6. DYN.PLR_DR
    if summary.duration_s >= 3.0 && summary.plr_db > 0.0 {
        let low_plr = summary.plr_db < 8.0;
        let low_dr = summary.dr_score > 0.0 && summary.dr_score < 7.0;
        if low_plr || low_dr {
            findings.push(Finding {
                rule: RuleId::DynPlrDr,
                severity: Severity::Warn,
                t0: 0.0,
                t1: dur,
                value: summary.dr_score,
                msg: format!(
                    "DR{:.0} / PLR {:.1} -> REDUCE BUS COMP",
                    summary.dr_score, summary.plr_db
                ),
            });
        }
    }

    // 7. DYN.MACRO
    if summary.duration_s >= 6.0 {
        let sec_spread = if sections.len() >= 2 {
            let mut lo = f32::INFINITY;
            let mut hi = f32::NEG_INFINITY;
            for sec in sections {
                if sec.mean_s_lufs.is_finite() {
                    lo = lo.min(sec.mean_s_lufs);
                    hi = hi.max(sec.mean_s_lufs);
                }
            }
            if hi.is_finite() && lo.is_finite() {
                hi - lo
            } else {
                0.0
            }
        } else {
            0.0
        };
        if summary.lra_lu > 15.0 && !deliv.is_broadcast() {
            findings.push(Finding {
                rule: RuleId::DynMacro,
                severity: Severity::Warn,
                t0: 0.0,
                t1: dur,
                value: summary.lra_lu,
                msg: format!(
                    "LRA {:.1} LU (SPREAD {:.1}) -> CHECK QUIET PARTS",
                    summary.lra_lu, sec_spread
                ),
            });
        } else if summary.lra_lu > 0.0 && summary.lra_lu < 3.0 {
            findings.push(Finding {
                rule: RuleId::DynMacro,
                severity: Severity::Info,
                t0: 0.0,
                t1: dur,
                value: summary.lra_lu,
                msg: format!("LRA {:.1} LU -> EVEN / FLAT ARC", summary.lra_lu),
            });
        }
    }

    // 8. DYN.PLATEAU (brickwall signature: active slots within 0.5 dB of max peak)
    if summary.max_sample_peak_db.is_finite() && summary.max_sample_peak_db > -6.0 {
        let active: usize = slots.iter().filter(|s| !s.is_silent).count();
        let near_ceil = slots
            .iter()
            .filter(|s| !s.is_silent && s.peak_db >= summary.max_sample_peak_db - 0.5)
            .count();
        if active >= 20 {
            let frac = near_ceil as f32 / active as f32;
            if frac > 0.50 {
                findings.push(Finding {
                    rule: RuleId::DynPlateau,
                    severity: Severity::Fail,
                    t0: 0.0,
                    t1: dur,
                    value: frac * 100.0,
                    msg: format!(
                        "CEIL HIT {:.0}% -> BACK OFF BRICKWALL",
                        frac * 100.0
                    ),
                });
            } else if frac > 0.30 {
                findings.push(Finding {
                    rule: RuleId::DynPlateau,
                    severity: Severity::Warn,
                    t0: 0.0,
                    t1: dur,
                    value: frac * 100.0,
                    msg: format!(
                        "CEIL HIT {:.0}% -> CHECK LIMITER GR",
                        frac * 100.0
                    ),
                });
            }
        }
    }

    // 9. TONE.BALANCE (6 macro bands vs reference profile — advisory only, artistic choice respected)
    let warn_tol = profile.reference.warn_tol_db();
    let fail_tol = profile.reference.fail_tol_db();
    let mut worst_band = None;
    for b in 0..MACRO_BANDS {
        let dev = summary.bands_dev_db[b];
        if summary.ltas_macro_db[b].is_finite() && dev.abs() > warn_tol {
            match worst_band {
                None => worst_band = Some((b, dev)),
                Some((_, prev)) if dev.abs() > prev.abs() => worst_band = Some((b, dev)),
                _ => {}
            }
        }
    }
    if let Some((b, dev)) = worst_band {
        let sev = if dev.abs() > fail_tol {
            Severity::Fail
        } else {
            Severity::Warn
        };
        let hint = if dev > 0.0 { "TRIM" } else { "CHECK" };
        findings.push(Finding {
            rule: RuleId::ToneBalance,
            severity: sev,
            t0: 0.0,
            t1: dur,
            value: dev,
            msg: format!("{} {:+.1} DB -> {hint} EQ BAND", MACRO_LABELS[b], dev),
        });
    }

    // 10. TONE.TILT
    let target_tilt = profile.reference.target_tilt_db_per_oct();
    if summary.tilt_db_per_oct != 0.0 {
        let diff = summary.tilt_db_per_oct - target_tilt;
        if diff.abs() > 1.0 {
            let desc = if diff > 0.0 { "BRIGHT" } else { "DARK" };
            findings.push(Finding {
                rule: RuleId::ToneTilt,
                severity: Severity::Warn,
                t0: 0.0,
                t1: dur,
                value: summary.tilt_db_per_oct,
                msg: format!(
                    "TILT {:.1} DB/OCT ({desc}) -> CHECK TILT EQ",
                    summary.tilt_db_per_oct
                ),
            });
        }
    }

    // 11. TONE.RESONANCE
    let active_slots = slots.iter().filter(|s| !s.is_silent).count();
    if active_slots >= 10 {
        let mut best_res: Option<(usize, f32)> = None;
        for b in 3..(THIRD_OCT_BANDS - 3) {
            let v = summary.ltas_third_db[b];
            if !v.is_finite() || v < -70.0 {
                continue;
            }
            let mut neigh = [
                summary.ltas_third_db[b - 3],
                summary.ltas_third_db[b - 2],
                summary.ltas_third_db[b - 1],
                summary.ltas_third_db[b + 1],
                summary.ltas_third_db[b + 2],
                summary.ltas_third_db[b + 3],
            ];
            if neigh.iter().any(|x| !x.is_finite()) {
                continue;
            }
            neigh.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let med = 0.5 * (neigh[2] + neigh[3]);
            let excess = v - med;
            if excess > 5.0 {
                let persist = slots
                    .iter()
                    .filter(|s| {
                        !s.is_silent
                            && s.third_oct_db[b].is_finite()
                            && s.third_oct_db[b - 1].is_finite()
                            && s.third_oct_db[b + 1].is_finite()
                            && s.third_oct_db[b]
                                > 0.5 * (s.third_oct_db[b - 1] + s.third_oct_db[b + 1]) + 4.0
                    })
                    .count();
                if persist * 2 >= active_slots {
                    match best_res {
                        None => best_res = Some((b, excess)),
                        Some((_, prev)) if excess > prev => best_res = Some((b, excess)),
                        _ => {}
                    }
                }
            }
        }
        if let Some((b, excess)) = best_res {
            let f = THIRD_OCT_CENTERS_HZ[b];
            findings.push(Finding {
                rule: RuleId::ToneResonance,
                severity: Severity::Warn,
                t0: 0.0,
                t1: dur,
                value: f,
                msg: format!(
                    "PEAK {:.0} HZ ({}) +{excess:.1} DB -> CHECK NOTCH",
                    f,
                    freq_to_note_short(f)
                ),
            });
        }
    }

    // 12. TONE.SUB (< 30 Hz vs 30..60 Hz)
    {
        let mut sub30_p = 0.0f64;
        let mut sub60_p = 0.0f64;
        let mut cnt = 0u32;
        for s in slots {
            if !s.is_silent && s.sub_30_db.is_finite() && s.bands_db[0].is_finite() {
                sub30_p += db_to_pow(s.sub_30_db);
                sub60_p += db_to_pow(s.bands_db[0]);
                cnt += 1;
            }
        }
        if cnt >= 5 && sub60_p > 1e-12 {
            let ratio_db = pow_to_db(sub30_p / sub60_p);
            if ratio_db > 0.0 {
                findings.push(Finding {
                    rule: RuleId::ToneSub,
                    severity: Severity::Warn,
                    t0: 0.0,
                    t1: dur,
                    value: ratio_db,
                    msg: format!("SUB <30 HZ +{ratio_db:.1} DB -> HPF 25-30 HZ"),
                });
            }
        }
    }

    // 13. TONE.BANDLIMIT
    {
        let b12 = summary.ltas_third_db[28];
        let b16 = summary.ltas_third_db[29];
        let b20 = summary.ltas_third_db[30];
        if b12.is_finite() && b12 > -65.0 && (!b16.is_finite() || b12 - b16 > 30.0) {
            findings.push(Finding {
                rule: RuleId::ToneBandlimit,
                severity: Severity::Warn,
                t0: 0.0,
                t1: dur,
                value: 16_000.0,
                msg: "CUTOFF ~16 KHZ -> CHECK LOSSY SOURCE".to_owned(),
            });
        } else if b16.is_finite() && b16 > -65.0 && (!b20.is_finite() || b16 - b20 > 30.0) {
            findings.push(Finding {
                rule: RuleId::ToneBandlimit,
                severity: Severity::Warn,
                t0: 0.0,
                t1: dur,
                value: 19_000.0,
                msg: "CUTOFF ~19 KHZ -> CHECK LOSSY SOURCE".to_owned(),
            });
        }

        if summary.sample_rate >= 88_200.0 {
            let mut u_max = f32::NEG_INFINITY;
            for s in slots {
                if s.ultra_20k_db > u_max {
                    u_max = s.ultra_20k_db;
                }
            }
            if u_max.is_finite() && u_max > -50.0 {
                findings.push(Finding {
                    rule: RuleId::ToneBandlimit,
                    severity: Severity::Info,
                    t0: 0.0,
                    t1: dur,
                    value: u_max,
                    msg: format!("ULTRA >20K {u_max:+.1} DB -> CHECK ALIASING"),
                });
            }
        }
    }

    // 14. STEREO.MONO
    if summary.channels >= 2 && active_slots >= 5 {
        let neg_cnt = slots
            .iter()
            .filter(|s| !s.is_silent && s.corr < 0.0)
            .count();
        let neg_frac = neg_cnt as f32 / active_slots as f32;
        if neg_frac > 0.01 {
            let spans = collect_spans(slots, 3, |s| {
                if !s.is_silent && s.corr < 0.0 {
                    Some(s.corr)
                } else {
                    None
                }
            });
            let (t0, t1) = spans.first().map(|x| (x.0, x.1)).unwrap_or((0.0, dur));
            findings.push(Finding {
                rule: RuleId::StereoMono,
                severity: Severity::Fail,
                t0,
                t1,
                value: neg_frac * 100.0,
                msg: format!(
                    "PHASE <0 ({:.1}%) -> CHECK POLARITY / WIDENER",
                    neg_frac * 100.0
                ),
            });
        } else {
            let max_loss = slots
                .iter()
                .filter(|s| !s.is_silent)
                .map(|s| s.mono_loss_lu)
                .fold(0.0f32, f32::max);
            if max_loss > 3.0 {
                findings.push(Finding {
                    rule: RuleId::StereoMono,
                    severity: Severity::Warn,
                    t0: 0.0,
                    t1: dur,
                    value: max_loss,
                    msg: format!("MONO DROP -{max_loss:.1} LU -> CHECK SIDE LEVEL"),
                });
            }
        }
    }

    // 15. STEREO.LOWEND
    if summary.channels >= 2 && active_slots >= 5 {
        let corr_thresh = if deliv == DeliveryProfile::Vinyl {
            0.7
        } else {
            0.5
        };
        let bad_low = slots
            .iter()
            .filter(|s| {
                !s.is_silent
                    && (s.corr_low < corr_thresh
                        || (s.side_low_db.is_finite() && s.side_low_db > -12.0))
            })
            .count();
        if bad_low * 10 >= active_slots {
            let spans = collect_spans(slots, 5, |s| {
                if !s.is_silent && s.corr_low < corr_thresh {
                    Some(s.corr_low)
                } else {
                    None
                }
            });
            let (t0, t1) = spans.first().map(|x| (x.0, x.1)).unwrap_or((0.0, dur));
            let sev = if deliv == DeliveryProfile::Vinyl || summary.mean_corr_low < 0.0 {
                Severity::Fail
            } else {
                Severity::Warn
            };
            findings.push(Finding {
                rule: RuleId::StereoLowEnd,
                severity: sev,
                t0,
                t1,
                value: summary.mean_corr_low,
                msg: format!(
                    "LOW CORR {:+.2} -> MONO BASS <150 HZ",
                    summary.mean_corr_low
                ),
            });
        }
    }

    // 16. STEREO.BALANCE
    if summary.channels >= 2 && summary.mean_balance_db.abs() > 1.0 {
        let side = if summary.mean_balance_db > 0.0 { "R" } else { "L" };
        let sev = if summary.mean_balance_db.abs() > 2.0 {
            Severity::Fail
        } else {
            Severity::Warn
        };
        findings.push(Finding {
            rule: RuleId::StereoBalance,
            severity: sev,
            t0: 0.0,
            t1: dur,
            value: summary.mean_balance_db,
            msg: format!(
                "BAL {:+.1} DB {side} -> CHECK PAN / BUS",
                summary.mean_balance_db
            ),
        });
    }

    // 17. INTEG.DC
    if summary.worst_dc_db.is_finite() && summary.worst_dc_db > -60.0 {
        let sev = if summary.worst_dc_db > -40.0 {
            Severity::Fail
        } else {
            Severity::Warn
        };
        findings.push(Finding {
            rule: RuleId::IntegDc,
            severity: sev,
            t0: 0.0,
            t1: dur,
            value: summary.worst_dc_db,
            msg: format!("DC {:+.1} DB -> ENGAGE HPF 20 HZ", summary.worst_dc_db),
        });
    }

    // 18. INTEG.BITS
    if summary.effective_bits > 0 && summary.effective_bits <= 16 && active_slots >= 5 {
        findings.push(Finding {
            rule: RuleId::IntegBits,
            severity: Severity::Info,
            t0: 0.0,
            t1: dur,
            value: summary.effective_bits as f32,
            msg: format!(
                "{}-BIT ACTIVE -> CHECK DITHER / EXPORT",
                summary.effective_bits
            ),
        });
    }

    // 19. INTEG.CLICK
    if summary.total_clicks > 0 {
        let spans = collect_spans(slots, 2, |s| {
            if s.clicks > 0 {
                Some(s.clicks as f32)
            } else {
                None
            }
        });
        for (t0, t1, _) in spans.iter().take(4) {
            findings.push(Finding {
                rule: RuleId::IntegClick,
                severity: Severity::Warn,
                t0: *t0,
                t1: *t1,
                value: summary.total_clicks as f32,
                msg: format!(
                    "CLICK ({}X) -> CHECK EDIT / FADE",
                    summary.total_clicks
                ),
            });
        }
    }

    // 20. INTEG.EDGES
    if let (Some(first_a), Some(last_a)) = (
        slots.iter().position(|s| !s.is_silent),
        slots.iter().rposition(|s| !s.is_silent),
    ) {
        if last_a > first_a + 2 {
            let mut dropouts = Vec::new();
            for (i, s) in slots[first_a + 1..last_a].iter().enumerate() {
                if s.zero_run_ms >= 20.0 {
                    dropouts.push((first_a + 1 + i) as f32 * 0.1);
                }
            }
            if !dropouts.is_empty() {
                let t0 = dropouts[0];
                let t1 = (*dropouts.last().unwrap() + 0.1).max(t0 + 0.1);
                findings.push(Finding {
                    rule: RuleId::IntegEdges,
                    severity: Severity::Fail,
                    t0,
                    t1,
                    value: dropouts.len() as f32,
                    msg: format!(
                        "DROPOUT >20 MS ({}X) -> CHECK BUFFER / EDIT",
                        dropouts.len()
                    ),
                });
            }
        }
        if last_a + 2 < slots.len() && slots[last_a].rms_db > -24.0 {
            findings.push(Finding {
                rule: RuleId::IntegEdges,
                severity: Severity::Info,
                t0: last_a as f32 * 0.1,
                t1: (last_a + 1) as f32 * 0.1,
                value: slots[last_a].rms_db,
                msg: format!(
                    "HARD CUT ({:+.1} DB) -> ADD FADE OUT",
                    slots[last_a].rms_db
                ),
            });
        }
    }

    // Build 20-rule scorecard from findings
    let mut scorecard = Vec::with_capacity(RuleId::ALL.len());
    for &rule in &RuleId::ALL {
        let mut status = CheckStatus::Pass;
        for f in &findings {
            if f.rule == rule {
                let s = match f.severity {
                    Severity::Info => CheckStatus::Info,
                    Severity::Warn => CheckStatus::Warn,
                    Severity::Fail => CheckStatus::Fail,
                };
                if (s as u8) > (status as u8) {
                    status = s;
                }
            }
        }
        scorecard.push(RuleScore { rule, status });
    }

    // Sort findings: Fail first, then Warn, then Info; within severity by time
    findings.sort_by(|a, b| {
        b.severity
            .cmp(&a.severity)
            .then_with(|| a.t0.partial_cmp(&b.t0).unwrap_or(std::cmp::Ordering::Equal))
    });

    (scorecard, findings)
}
