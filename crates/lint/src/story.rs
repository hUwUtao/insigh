//! Template-based audio narrative ("story") generator.
//!
//! Converts detected sections, timeline events, and key findings into concise
//! timestamped sentences explaining how the audio evolves over time.

use crate::profile::LintProfile;
use crate::rules::{Finding, Severity};
use crate::sections::{Section, TimelineEvent};
use crate::store::TakeSummary;

/// One timestamped sentence in the audio story.
#[derive(Clone, Debug)]
pub struct StoryLine {
    /// Timestamp in seconds.
    pub t: f32,
    /// Concise narrative sentence.
    pub text: String,
    /// Severity tag for color-coding.
    pub severity: Severity,
}

/// Format seconds as `M:SS`.
pub fn fmt_time(t: f32) -> String {
    let total = t.max(0.0).round() as u32;
    let mins = total / 60;
    let secs = total % 60;
    format!("{mins}:{secs:02}")
}

/// Generate a chronological story from summary, sections, events, and findings.
pub fn generate_story(
    summary: &TakeSummary,
    sections: &[Section],
    events: &[TimelineEvent],
    findings: &[Finding],
    profile: LintProfile,
) -> Vec<StoryLine> {
    let mut lines = Vec::new();
    if summary.duration_s < 0.5 {
        return lines;
    }

    // Opening program summary line
    let i_str = if summary.integrated_lufs.is_finite() {
        format!("{:+.1} LUFS", summary.integrated_lufs)
    } else {
        "-INF".to_owned()
    };
    let tp_str = if summary.max_true_peak_db.is_finite() {
        format!("{:+.1} DBTP", summary.max_true_peak_db)
    } else {
        "-INF".to_owned()
    };
    let dr_str = if summary.dr_score > 0.0 {
        format!("DR{:.0}", summary.dr_score)
    } else {
        "DR--".to_owned()
    };
    let (fails, warns, _) = findings.iter().fold((0, 0, 0), |(f, w, i), item| match item.severity {
        Severity::Fail => (f + 1, w, i),
        Severity::Warn => (f, w + 1, i),
        Severity::Info => (f, w, i + 1),
    });
    let opening_sev = if fails > 0 {
        Severity::Fail
    } else if warns > 0 {
        Severity::Warn
    } else {
        Severity::Info
    };
    lines.push(StoryLine {
        t: 0.0,
        text: format!(
            "TAKE {}: I {i_str}, TP {tp_str}, LRA {:.1} LU, {dr_str} ({}) -> {fails}F {warns}W",
            fmt_time(summary.duration_s),
            summary.lra_lu,
            profile.delivery.label()
        ),
        severity: opening_sev,
    });

    // Section-by-section arc
    for (idx, sec) in sections.iter().enumerate() {
        let mut parts = Vec::new();
        parts.push(format!(
            "{} SEC {} ({})",
            fmt_time(sec.t0),
            sec.label,
            sec.tier.label()
        ));
        if idx > 0 {
            let prev = &sections[idx - 1];
            if sec.mean_s_lufs.is_finite() && prev.mean_s_lufs.is_finite() {
                let d = sec.mean_s_lufs - prev.mean_s_lufs;
                if d.abs() >= 1.5 {
                    let word = if d > 0.0 { "LIFT" } else { "DROP" };
                    parts.push(format!("{d:+.1} LU {word}"));
                }
            }
            let dc = sec.mean_corr - prev.mean_corr;
            if dc < -0.12 {
                parts.push(format!("WIDER (CORR {:+.2})", sec.mean_corr));
            } else if dc > 0.12 {
                parts.push(format!("NARROWER (CORR {:+.2})", sec.mean_corr));
            }
        } else if sec.mean_s_lufs.is_finite() {
            parts.push(format!("S {:+.1} LUFS", sec.mean_s_lufs));
        }

        let mut sev = Severity::Info;
        if sec.mean_psr_db.is_finite() {
            if sec.mean_psr_db < 6.0 {
                parts.push(format!("PSR {:.1} DB: SQUASHED", sec.mean_psr_db));
                sev = Severity::Fail;
            } else if sec.mean_psr_db < 8.0 {
                parts.push(format!("PSR {:.1} DB: LIMITED", sec.mean_psr_db));
                sev = Severity::Warn;
            }
        }
        lines.push(StoryLine {
            t: sec.t0,
            text: parts.join(", "),
            severity: sev,
        });
    }

    // Notable events
    for ev in events.iter().take(6) {
        lines.push(StoryLine {
            t: ev.t0,
            text: format!(
                "{} {} ({:+.1} LU)",
                fmt_time(ev.t0),
                ev.kind.label(),
                ev.delta_lu
            ),
            severity: Severity::Info,
        });
    }

    lines.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
    lines
}
