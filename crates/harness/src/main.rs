//! Standalone headless runner for Insigh: feeds synthetic scenarios or WAV files through
//! `insigh-dsp` + `insigh-lint` and renders PNG screenshots and JSON reports.
//!
//! Usage:
//!   cargo run -p insigh-harness -- [--tab spectrum|2d|both|3d|story] [--layout stereo|5.1|7.1|8.1|foa|toa]
//!       [--mesh low|med|high|ultra] [--scenario song|clipped|phasey|dc|clicks|brickwall]
//!       [--seconds N] [--wav in.wav] [--cfg] [--png out.png] [--json out.json]

use insigh::ui::{AnalyzerView, MeshQuality, ViewTab};
use insigh_dsp::{
    AnalysisSnapshot, Analyzer, AnalyzerConfig, ChannelLayout, Outputs, Slot, SpectrumFrame,
    VecPoint, WavePeak,
};
use insigh_gfx::{App, Draw, Gpu, SoftwareBackend, Vec2, png};
use insigh_lint::{LintEngine, StoryStore, to_json};
use std::f64::consts::TAU;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scenario {
    Default,
    Song,
    Clipped,
    Phasey,
    Dc,
    Clicks,
    Brickwall,
}

/// Minimal zero-dependency PCM16 / PCM24 / IEEE-float32 WAV loader for harness testing.
fn load_wav(path: &str) -> Result<(f64, usize, Vec<f32>), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("read {path}: {e}"))?;
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("not a RIFF/WAVE file".into());
    }
    let mut pos = 12usize;
    let mut fmt_tag = 0u16;
    let mut channels = 0usize;
    let mut sample_rate = 0u32;
    let mut bits_per_sample = 0u16;
    let mut data_range: Option<(usize, usize)> = None;

    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes([
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ]) as usize;
        let body = pos + 8;
        let end = (body + size).min(bytes.len());
        if id == b"fmt " && end >= body + 16 {
            fmt_tag = u16::from_le_bytes([bytes[body], bytes[body + 1]]);
            channels = u16::from_le_bytes([bytes[body + 2], bytes[body + 3]]) as usize;
            sample_rate = u32::from_le_bytes([
                bytes[body + 4],
                bytes[body + 5],
                bytes[body + 6],
                bytes[body + 7],
            ]);
            bits_per_sample = u16::from_le_bytes([bytes[body + 14], bytes[body + 15]]);
        } else if id == b"data" {
            data_range = Some((body, end));
        }
        pos = body + size + (size & 1);
    }

    let (d0, d1) = data_range.ok_or("missing WAV data chunk")?;
    if channels == 0 || sample_rate == 0 {
        return Err("invalid WAV fmt chunk".into());
    }
    let raw = &bytes[d0..d1];
    let samples = match (fmt_tag, bits_per_sample) {
        (1, 16) => raw
            .chunks_exact(2)
            .map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0)
            .collect(),
        (1, 24) => raw
            .chunks_exact(3)
            .map(|c| {
                let v = ((c[2] as i8 as i32) << 16) | ((c[1] as i32) << 8) | (c[0] as i32);
                v as f32 / 8_388_608.0
            })
            .collect(),
        (3, 32) => raw
            .chunks_exact(4)
            .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect(),
        _ => return Err(format!("unsupported WAV format tag={fmt_tag} bits={bits_per_sample}")),
    };
    Ok((sample_rate as f64, channels, samples))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut tab = ViewTab::Spectrum;
    let mut layout = ChannelLayout::Stereo;
    let mut mesh = MeshQuality::High;
    let mut palette: Option<insigh_gfx::Palette> = None;
    let mut scenario = Scenario::Default;
    let mut seconds: Option<f64> = None;
    let mut wav_path: Option<String> = None;
    let mut cfg_open = false;
    let mut help_mode = false;
    let mut alt_down = false;
    let mut cheat_sheet = false;
    let mut mouse_pos: Option<Vec2> = None;
    let mut png_path = "insigh_shot.png".to_owned();
    let mut json_path: Option<String> = None;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--tab" if i + 1 < args.len() => {
                tab = match args[i + 1].as_str() {
                    "2d" | "spectrogram" => ViewTab::Spectrogram2D,
                    "both" => ViewTab::Both,
                    "3d" | "mesh" => ViewTab::Spectrogram3D,
                    "story" | "lint" => ViewTab::Story,
                    _ => ViewTab::Spectrum,
                };
                i += 2;
            }
            "--layout" if i + 1 < args.len() => {
                layout = match args[i + 1].as_str() {
                    "mono" => ChannelLayout::Mono,
                    "5.1" => ChannelLayout::Surround51,
                    "7.1" => ChannelLayout::Surround71,
                    "8.1" => ChannelLayout::Surround81,
                    "foa" => ChannelLayout::AmbisonicsFoa,
                    "soa" => ChannelLayout::AmbisonicsSoa,
                    "toa" => ChannelLayout::AmbisonicsToa,
                    _ => ChannelLayout::Stereo,
                };
                i += 2;
            }
            "--mesh" if i + 1 < args.len() => {
                mesh = match args[i + 1].as_str() {
                    "low" => MeshQuality::Low,
                    "med" => MeshQuality::Med,
                    "ultra" => MeshQuality::Ultra,
                    _ => MeshQuality::High,
                };
                i += 2;
            }
            "--palette" if i + 1 < args.len() => {
                palette = Some(match args[i + 1].as_str() {
                    "cyan" => insigh_gfx::Palette::Cyan,
                    "viridis" => insigh_gfx::Palette::Viridis,
                    "plasma" => insigh_gfx::Palette::Plasma,
                    "mono" => insigh_gfx::Palette::Mono,
                    _ => insigh_gfx::Palette::Inferno,
                });
                i += 2;
            }
            "--scenario" if i + 1 < args.len() => {
                scenario = match args[i + 1].as_str() {
                    "song" => Scenario::Song,
                    "clipped" => Scenario::Clipped,
                    "phasey" => Scenario::Phasey,
                    "dc" => Scenario::Dc,
                    "clicks" => Scenario::Clicks,
                    "brickwall" => Scenario::Brickwall,
                    _ => Scenario::Default,
                };
                i += 2;
            }
            "--seconds" if i + 1 < args.len() => {
                seconds = args[i + 1].parse::<f64>().ok();
                i += 2;
            }
            "--wav" if i + 1 < args.len() => {
                wav_path = Some(args[i + 1].clone());
                i += 2;
            }
            "--cfg" => {
                cfg_open = true;
                i += 1;
            }
            "--help" => {
                help_mode = true;
                i += 1;
            }
            "--alt" => {
                alt_down = true;
                i += 1;
            }
            "--cheatsheet" => {
                cheat_sheet = true;
                i += 1;
            }
            "--mouse" if i + 1 < args.len() => {
                if let Some((xs, ys)) = args[i + 1].split_once(',') {
                    if let (Ok(x), Ok(y)) = (xs.parse::<f32>(), ys.parse::<f32>()) {
                        mouse_pos = Some(Vec2::new(x, y));
                    }
                }
                i += 2;
            }
            "--png" if i + 1 < args.len() => {
                png_path = args[i + 1].clone();
                i += 2;
            }
            "--json" if i + 1 < args.len() => {
                json_path = Some(args[i + 1].clone());
                i += 2;
            }
            _ => i += 1,
        }
    }

    let (sr, ch, audio_buf) = if let Some(ref wp) = wav_path {
        let (wsr, wch, samples) = load_wav(wp).expect("failed to load WAV");
        layout = ChannelLayout::from_channel_count(wch);
        (wsr, wch, Some(samples))
    } else {
        (48_000.0, layout.channel_count(), None)
    };

    let mut analyzer = Analyzer::new();
    analyzer.prepare(
        sr,
        ch,
        &AnalyzerConfig {
            layout,
            ..AnalyzerConfig::default()
        },
    );

    let mut store = StoryStore::new();
    store.reset(sr, ch);

    let w = 960u32;
    let h = 560u32;
    let mut view = AnalyzerView::new();
    view.tab = tab;
    view.set_mesh_quality(mesh);
    if let Some(pal) = palette {
        let mut p = view.export_user_prefs();
        p.palette = match pal {
            insigh_gfx::Palette::Inferno => 0,
            insigh_gfx::Palette::Cyan => 1,
            insigh_gfx::Palette::Viridis => 2,
            insigh_gfx::Palette::Plasma => 3,
            insigh_gfx::Palette::Mono => 4,
        };
        view.apply_user_prefs(p);
    }
    view.config_open = cfg_open;
    view.help_mode = help_mode;
    view.cheat_sheet_open = cheat_sheet;
    let mut gpu = Gpu::new();
    view.init(&mut gpu);

    let mut backend = SoftwareBackend::new(w, h, &gpu);
    let mut draw = Draw::new(w as f32, h as f32);

    let mut snap = AnalysisSnapshot::default();
    let mut spec = SpectrumFrame::default();
    let mut vec_pts = Vec::<VecPoint>::with_capacity(2048);

    let block_frames = 512usize;
    let mut slot_batch = Vec::<Slot>::with_capacity(8);
    let mut wave_batch = Vec::<WavePeak>::with_capacity(64);
    let mut process_block = |blk: &[f32], b_idx: usize| {
        vec_pts.clear();
        slot_batch.clear();
        wave_batch.clear();
        let mut row_cb = |r: &insigh_dsp::SpectrogramRow| {
            view.pending_rows.push(*r);
        };
        let mut slot_cb = |s: &Slot| {
            slot_batch.push(*s);
        };
        let mut wave_cb = |wp: &WavePeak| {
            wave_batch.push(*wp);
        };
        analyzer.process(
            blk,
            &mut Outputs {
                snapshot: &mut snap,
                spectrum: Some(&mut spec),
                on_spectrogram_row: Some(&mut row_cb),
                vectorscope: Some(&mut vec_pts),
                on_slot: Some(&mut slot_cb),
                on_wave: Some(&mut wave_cb),
            },
        );
        if !slot_batch.is_empty() {
            let mut w_idx = 0;
            let w_per = (wave_batch.len() / slot_batch.len()).max(1);
            for (si, s) in slot_batch.iter().enumerate() {
                let end = if si + 1 == slot_batch.len() {
                    wave_batch.len()
                } else {
                    (w_idx + w_per).min(wave_batch.len())
                };
                for wp in &wave_batch[w_idx..end] {
                    store.push_wave(*wp);
                }
                w_idx = end;
                store.push_slot(*s);
            }
        } else {
            for wp in &wave_batch {
                store.push_wave(*wp);
            }
        }
        if b_idx % 4 == 0 {
            view.update_snapshot(snap);
            view.spectrum = spec.clone();
            view.vectorscope = vec_pts.clone();
        }
    };

    if let Some(samples) = audio_buf {
        for (b, chunk) in samples.chunks(block_frames * ch).enumerate() {
            process_block(chunk, b);
        }
    } else {
        let dur_s = seconds.unwrap_or(match scenario {
            Scenario::Song => 48.0,
            _ => 8.0,
        });
        let total_blocks = ((sr * dur_s) as usize) / block_frames;
        let mut block = vec![0.0f32; block_frames * ch];
        let mut frame_idx = 0u64;

        for b in 0..total_blocks {
            for f in 0..block_frames {
                let t = frame_idx as f64 / sr;
                let base = (TAU * 55.0 * t).sin() * 0.25
                    + (TAU * 110.0 * t).sin() * 0.30
                    + (TAU * 220.0 * t).sin() * 0.20
                    + (TAU * 440.0 * t).sin() * 0.14
                    + (TAU * 1760.0 * t).sin() * 0.08
                    + (TAU * 5200.0 * t).sin() * 0.04;
                let beat = (t * 2.0).fract();
                let pulse = if beat < 0.08 { 1.35 } else { 0.72 };

                let (env, l_mul, r_mul, dc_off) = match scenario {
                    Scenario::Song => {
                        let frac = t / dur_s;
                        if frac < 0.25 {
                            // Quiet intro
                            (0.14 * pulse, 1.0, 0.96, 0.0)
                        } else if frac < 0.55 {
                            // Loud wide chorus
                            (0.62 * pulse, 1.0, 0.75, 0.0)
                        } else if frac < 0.78 {
                            // Breakdown
                            (0.18 * pulse, 1.0, 0.94, 0.0)
                        } else {
                            // Final chorus + fade-out
                            let fade = (1.0 - (frac - 0.78) / 0.22).clamp(0.02, 1.0);
                            (0.66 * pulse * fade, 1.0, 0.72, 0.0)
                        }
                    }
                    Scenario::Clipped => (1.5, 1.0, 1.0, 0.0),
                    Scenario::Phasey => (0.35, 1.0, -1.0, 0.0),
                    Scenario::Dc => (0.25, 1.0, 1.0, 0.08),
                    Scenario::Clicks => (0.25, 1.0, 1.0, 0.0),
                    Scenario::Brickwall => (0.95, 1.0, 0.92, 0.0),
                    Scenario::Default => {
                        let e = 0.35 + 0.25 * ((b as f64 * 0.08).sin()).abs();
                        (e, 1.0, 0.88, 0.0)
                    }
                };

                for c in 0..ch {
                    let mut s = (base * env * if c % 2 == 0 { l_mul } else { r_mul } + dc_off) as f32;
                    if scenario == Scenario::Clipped {
                        s = s.clamp(-1.0, 1.0);
                    } else if scenario == Scenario::Brickwall {
                        s = (s * 4.0).clamp(-0.98, 0.98);
                    } else if scenario == Scenario::Clicks
                        && frame_idx % (sr as u64 * 2) == (sr as u64)
                    {
                        s += 0.65;
                    }
                    block[f * ch + c] = s;
                }
                frame_idx += 1;
            }
            process_block(&block, b);
        }
    }

    LintEngine::evaluate(&mut store);
    view.story_view.sync_from(&store);

    draw.begin_frame(w as f32, h as f32);
    draw.input.modifiers.alt = alt_down;
    draw.input.window_focused = true;
    if let Some(m) = mouse_pos {
        draw.input.mouse = m;
        draw.input.prev_mouse = m;
    }
    view.frame(&mut draw);
    backend.render(&draw);

    let png_bytes = png::encode_rgba8(w, h, &backend.pixels).expect("PNG encode failed");
    std::fs::write(&png_path, &png_bytes).expect("failed to write PNG");

    if let Some(ref jp) = json_path {
        let slice: Vec<Slot> = store.slots.iter().copied().collect();
        let json = to_json(&store.report, &slice);
        std::fs::write(jp, json).expect("failed to write JSON");
    }

    let (nf, nw, ni) = store.report.severity_counts();
    println!(
        "Rendered {png_path} ({} bytes) | tab={:?} | layout={} {}ch | dur={:.1}s | I={:.2} LUFS | TP={:.2} dBTP | DR{:.0} | sections={} | lint={}F {}W {}I",
        png_bytes.len(),
        tab,
        snap.layout.label(),
        snap.channels,
        store.report.summary.duration_s,
        snap.loudness.integrated_lufs,
        snap.levels.true_peak_max_db,
        store.report.summary.dr_score,
        store.report.sections.len(),
        nf,
        nw,
        ni,
    );
}
