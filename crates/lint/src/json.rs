//! Zero-dependency JSON exporter (`insigh.report/1`) and centralized cache path helper.

use crate::profile::DeliveryProfile;
use crate::store::LintReport;
use insigh_dsp::Slot;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn escape_json(s: &str, out: &mut String) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn push_f32(v: f32, out: &mut String) {
    if v.is_finite() {
        let _ = write!(out, "{v:.2}");
    } else {
        out.push_str("null");
    }
}

/// Serialize a [`LintReport`] and decimated 1-second time series to `insigh.report/1` JSON.
pub fn to_json(report: &LintReport, slots: &[Slot]) -> String {
    let mut s = String::with_capacity(4096);
    let sum = &report.summary;

    s.push_str("{\n  \"schema\": \"insigh.report/1\",\n");
    let _ = writeln!(s, "  \"sample_rate\": {:.1},", sum.sample_rate);
    let _ = writeln!(s, "  \"channels\": {},", sum.channels);
    let _ = writeln!(s, "  \"duration_s\": {:.1},", sum.duration_s);
    let _ = writeln!(
        s,
        "  \"skipped_silent_slots\": {},",
        sum.skipped_silent_slots
    );

    s.push_str("  \"profile\": {\"delivery\": ");
    escape_json(report.profile.delivery.id(), &mut s);
    s.push_str(", \"reference\": ");
    escape_json(report.profile.reference.id(), &mut s);
    s.push_str("},\n");

    // Summary
    s.push_str("  \"summary\": {");
    s.push_str("\"integrated_lufs\": ");
    push_f32(sum.integrated_lufs, &mut s);
    s.push_str(", \"true_peak_dbtp\": ");
    push_f32(sum.max_true_peak_db, &mut s);
    s.push_str(", \"sample_peak_dbfs\": ");
    push_f32(sum.max_sample_peak_db, &mut s);
    s.push_str(", \"lra_lu\": ");
    push_f32(sum.lra_lu, &mut s);
    s.push_str(", \"plr_db\": ");
    push_f32(sum.plr_db, &mut s);
    s.push_str(", \"dr\": ");
    push_f32(sum.dr_score, &mut s);
    s.push_str(", \"tilt_db_oct\": ");
    push_f32(sum.tilt_db_per_oct, &mut s);
    let _ = write!(s, ", \"effective_bits\": {}", sum.effective_bits);
    let _ = write!(
        s,
        ", \"clips\": {}, \"overs\": {}, \"clicks\": {}",
        sum.total_clips, sum.total_overs, sum.total_clicks
    );
    s.push_str(", \"bands_dev_db\": [");
    for (i, &v) in sum.bands_dev_db.iter().enumerate() {
        if i > 0 {
            s.push_str(", ");
        }
        push_f32(v, &mut s);
    }
    s.push_str("]},\n");

    // Normalization gains across platforms
    s.push_str("  \"normalization\": {");
    for (i, &p) in DeliveryProfile::ALL.iter().enumerate() {
        if i > 0 {
            s.push_str(", ");
        }
        escape_json(&format!("{}_db", p.id()), &mut s);
        s.push_str(": ");
        let gain = if sum.integrated_lufs.is_finite() {
            let g = p.target_lufs() - sum.integrated_lufs;
            if g > 0.0 && !p.turns_up_quiet() { 0.0 } else { g }
        } else {
            f32::NAN
        };
        push_f32(gain, &mut s);
    }
    s.push_str("},\n");

    // Sections
    s.push_str("  \"sections\": [");
    for (i, sec) in report.sections.iter().enumerate() {
        if i > 0 {
            s.push_str(", ");
        }
        s.push_str("{\"t0\": ");
        push_f32(sec.t0, &mut s);
        s.push_str(", \"t1\": ");
        push_f32(sec.t1, &mut s);
        s.push_str(", \"label\": ");
        escape_json(&sec.label, &mut s);
        s.push_str(", \"tier\": ");
        escape_json(sec.tier.label(), &mut s);
        s.push_str(", \"s_lufs\": ");
        push_f32(sec.mean_s_lufs, &mut s);
        s.push_str(", \"psr_db\": ");
        push_f32(sec.mean_psr_db, &mut s);
        s.push_str(", \"corr\": ");
        push_f32(sec.mean_corr, &mut s);
        s.push('}');
    }
    s.push_str("],\n");

    // Findings
    s.push_str("  \"findings\": [");
    for (i, f) in report.findings.iter().enumerate() {
        if i > 0 {
            s.push_str(", ");
        }
        s.push_str("{\"rule\": ");
        escape_json(f.rule.code(), &mut s);
        s.push_str(", \"severity\": ");
        escape_json(f.severity.id(), &mut s);
        s.push_str(", \"t0\": ");
        push_f32(f.t0, &mut s);
        s.push_str(", \"t1\": ");
        push_f32(f.t1, &mut s);
        s.push_str(", \"value\": ");
        push_f32(f.value, &mut s);
        s.push_str(", \"msg\": ");
        escape_json(&f.msg, &mut s);
        s.push('}');
    }
    s.push_str("],\n");

    // Story
    s.push_str("  \"story\": [");
    for (i, line) in report.story.iter().enumerate() {
        if i > 0 {
            s.push_str(", ");
        }
        s.push_str("{\"t\": ");
        push_f32(line.t, &mut s);
        s.push_str(", \"severity\": ");
        escape_json(line.severity.id(), &mut s);
        s.push_str(", \"text\": ");
        escape_json(&line.text, &mut s);
        s.push('}');
    }
    s.push_str("],\n");

    // 1-second decimated time series
    s.push_str("  \"series\": {\"hop_s\": 1.0, \"s_lufs\": [");
    let step = 10usize;
    let mut first = true;
    for chunk in slots.chunks(step) {
        if !first {
            s.push_str(", ");
        }
        first = false;
        push_f32(chunk[chunk.len() - 1].s_lufs, &mut s);
    }
    s.push_str("], \"psr_db\": [");
    first = true;
    for chunk in slots.chunks(step) {
        if !first {
            s.push_str(", ");
        }
        first = false;
        push_f32(chunk[chunk.len() - 1].psr_db, &mut s);
    }
    s.push_str("], \"corr\": [");
    first = true;
    for chunk in slots.chunks(step) {
        if !first {
            s.push_str(", ");
        }
        first = false;
        push_f32(chunk[chunk.len() - 1].corr, &mut s);
    }
    s.push_str("]}\n}\n");

    s
}

/// Centralized cache directory for exported JSON reports:
/// - Linux/macOS: `$XDG_CACHE_HOME/insigh/reports` (fallback `~/.cache/insigh/reports`)
/// - Windows: `%LOCALAPPDATA%\insigh\cache\reports`
pub fn cache_reports_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Ok(base) = std::env::var("LOCALAPPDATA") {
            return PathBuf::from(base)
                .join("insigh")
                .join("cache")
                .join("reports");
        }
        std::env::temp_dir().join("insigh").join("reports")
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Ok(xdg) = std::env::var("XDG_CACHE_HOME") {
            if !xdg.is_empty() {
                return PathBuf::from(xdg).join("insigh").join("reports");
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            if !home.is_empty() {
                return PathBuf::from(home)
                    .join(".cache")
                    .join("insigh")
                    .join("reports");
            }
        }
        std::env::temp_dir().join("insigh").join("reports")
    }
}

/// Export a report JSON file into the centralized cache directory and return its path.
pub fn export_to_cache(report: &LintReport, slots: &[Slot]) -> std::io::Result<PathBuf> {
    let dir = cache_reports_dir();
    std::fs::create_dir_all(&dir)?;
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let path = dir.join(format!("insigh-{ts}.json"));
    let json = to_json(report, slots);
    std::fs::write(&path, json)?;
    Ok(path)
}
