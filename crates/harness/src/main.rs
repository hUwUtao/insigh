//! Standalone headless runner for Insigh: feeds a rich multi-tone signal through
//! `insigh-dsp` and renders PNG screenshots via `insigh-gfx` (`SoftwareBackend`).
//!
//! Usage:
//!   cargo run -p insigh-harness -- [--tab spectrum|2d|3d] [--layout stereo|5.1|7.1|8.1|foa|toa] [--mesh low|med|high|ultra] [--cfg] [--png out.png]

use insigh::ui::{AnalyzerView, MeshQuality, ViewTab};
use insigh_dsp::{
    AnalysisSnapshot, Analyzer, AnalyzerConfig, ChannelLayout, Outputs, SpectrumFrame, VecPoint,
};
use insigh_gfx::{App, Draw, Gpu, SoftwareBackend, png};
use std::f64::consts::TAU;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut tab = ViewTab::Spectrum;
    let mut layout = ChannelLayout::Stereo;
    let mut mesh = MeshQuality::High;
    let mut cfg_open = false;
    let mut png_path = "insigh_shot.png".to_owned();

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--tab" if i + 1 < args.len() => {
                tab = match args[i + 1].as_str() {
                    "2d" | "spectrogram" => ViewTab::Spectrogram2D,
                    "both" | "cqt" => ViewTab::Both,
                    "3d" | "mesh" => ViewTab::Spectrogram3D,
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
            "--cfg" => {
                cfg_open = true;
                i += 1;
            }
            "--png" if i + 1 < args.len() => {
                png_path = args[i + 1].clone();
                i += 2;
            }
            _ => i += 1,
        }
    }

    let sr = 48_000.0;
    let ch = layout.channel_count();
    let mut analyzer = Analyzer::new();
    analyzer.prepare(
        sr,
        ch,
        &AnalyzerConfig {
            layout,
            ..AnalyzerConfig::default()
        },
    );

    let w = 920u32;
    let h = 520u32;
    let mut view = AnalyzerView::new();
    view.tab = tab;
    view.set_mesh_quality(mesh);
    view.config_open = cfg_open;
    let mut gpu = Gpu::new();
    view.init(&mut gpu);

    let mut backend = SoftwareBackend::new(w, h, &gpu);
    let mut draw = Draw::new(w as f32, h as f32);

    let mut snap = AnalysisSnapshot::default();
    let mut spec = SpectrumFrame::default();
    let mut vec_pts = Vec::<VecPoint>::with_capacity(2048);

    // Synthesize 4 seconds of musical multi-tone + gentle stereo spread in 512-frame blocks.
    let block_frames = 512;
    let total_blocks = (sr as usize * 4) / block_frames;
    let mut block = vec![0.0f32; block_frames * ch];
    let mut frame_idx = 0u64;

    for b in 0..total_blocks {
        let env = 0.35 + 0.25 * ((b as f64 * 0.08).sin() as f32).abs();
        for f in 0..block_frames {
            let t = frame_idx as f64 / sr;
            let base = (TAU * 110.0 * t).sin() * 0.35
                + (TAU * 220.0 * t).sin() * 0.25
                + (TAU * 440.0 * t).sin() * 0.20
                + (TAU * 1760.0 * t).sin() * 0.12
                + (TAU * 5200.0 * t).sin() * 0.08;
            let mod_sweep =
                (TAU * (400.0 + 1200.0 * (0.5 + 0.5 * (t * 0.7).sin())) * t).sin() * 0.15;
            for c in 0..ch {
                let phase = (c as f64) * 0.45;
                let s = ((base + mod_sweep) * (1.0 - 0.12 * phase.sin())) as f32 * env;
                block[f * ch + c] = s;
            }
            frame_idx += 1;
        }

        vec_pts.clear();
        let mut row_cb = |r: &insigh_dsp::SpectrogramRow| {
            view.pending_rows.push(*r);
        };
        analyzer.process(
            &block,
            &mut Outputs {
                snapshot: &mut snap,
                spectrum: Some(&mut spec),
                on_spectrogram_row: Some(&mut row_cb),
                vectorscope: Some(&mut vec_pts),
            },
        );
        if b % 4 == 0 {
            view.update_snapshot(snap);
            view.spectrum = spec.clone();
            view.vectorscope = vec_pts.clone();
        }
    }

    draw.begin_frame(w as f32, h as f32);
    view.frame(&mut draw);
    backend.render(&draw);

    let png_bytes = png::encode_rgba8(w, h, &backend.pixels).expect("PNG encode failed");
    std::fs::write(&png_path, &png_bytes).expect("failed to write PNG");

    println!(
        "Rendered {png_path} ({} bytes) | layout={} {}ch | mesh={} | cfg_open={} | I={:.2} LUFS | TP={:.2} dBTP",
        png_bytes.len(),
        snap.layout.label(),
        snap.channels,
        mesh.label(),
        cfg_open,
        snap.loudness.integrated_lufs,
        snap.levels.true_peak_max_db,
    );
}
