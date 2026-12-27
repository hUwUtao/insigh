use assert_no_alloc::{AllocDisabler, assert_no_alloc};
use insigh_dsp::{
    AnalysisSnapshot, Analyzer, AnalyzerConfig, ChannelLayout, FftSize, Outputs, SpectrumFrame,
    VecPoint,
};
use std::f64::consts::TAU;

#[global_allocator]
static A: AllocDisabler = AllocDisabler;

fn sine_stereo(sr: f64, freq: f64, amp: f32, frames: usize) -> Vec<f32> {
    let mut out = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let s = (TAU * freq * (i as f64) / sr).sin() as f32 * amp;
        out.push(s);
        out.push(s);
    }
    out
}

#[test]
fn loudness_1khz_stereo_matches_bs1770() {
    // 997 Hz stereo sine with peak = -20 dBFS -> RMS = -23.01 dBFS per channel.
    // Summing L+R energy (+3.01 dB) gives -20.0 LUFS per ITU-R BS.1770-4 / EBU Tech 3341.
    let sr = 48_000.0;
    let frames = 48_000 * 4;
    let amp = 10.0_f64.powf(-20.0 / 20.0) as f32;
    let sig = sine_stereo(sr, 997.0, amp, frames);

    let mut analyzer = Analyzer::new();
    analyzer.prepare(sr, 2, &AnalyzerConfig::default());
    let mut snap = AnalysisSnapshot::default();
    analyzer.process(
        &sig,
        &mut Outputs {
            snapshot: &mut snap,
            spectrum: None,
            on_spectrogram_row: None,
            vectorscope: None,
            on_slot: None,
            on_wave: None,
        },
    );
    assert!(
        (snap.loudness.integrated_lufs - (-20.0)).abs() < 0.15,
        "got integrated LUFS = {}",
        snap.loudness.integrated_lufs
    );
    assert!(
        (snap.loudness.short_term_lufs - (-20.0)).abs() < 0.15,
        "got short-term LUFS = {}",
        snap.loudness.short_term_lufs
    );
}

#[test]
fn block_split_invariance() {
    let sr = 48_000.0;
    let frames = 48_000 * 2;
    let sig = sine_stereo(sr, 440.0, 0.25, frames);

    let cfg = AnalyzerConfig {
        fft_size: FftSize::N2048,
        ..AnalyzerConfig::default()
    };

    let mut a1 = Analyzer::new();
    a1.prepare(sr, 2, &cfg);
    let mut s1 = AnalysisSnapshot::default();
    a1.process(
        &sig,
        &mut Outputs {
            snapshot: &mut s1,
            spectrum: None,
            on_spectrogram_row: None,
            vectorscope: None,
            on_slot: None,
            on_wave: None,
        },
    );

    let mut a2 = Analyzer::new();
    a2.prepare(sr, 2, &cfg);
    let mut s2 = AnalysisSnapshot::default();
    let chunk_sizes = [1, 17, 64, 128, 255, 512, 1024, 333];
    let mut pos = 0;
    let mut ci = 0;
    while pos < frames {
        let take = chunk_sizes[ci % chunk_sizes.len()].min(frames - pos);
        a2.process(
            &sig[pos * 2..(pos + take) * 2],
            &mut Outputs {
                snapshot: &mut s2,
                spectrum: None,
                on_spectrogram_row: None,
                vectorscope: None,
                on_slot: None,
                on_wave: None,
            },
        );
        pos += take;
        ci += 1;
    }

    assert!(
        (s1.loudness.integrated_lufs - s2.loudness.integrated_lufs).abs() < 1e-4,
        "{} vs {}",
        s1.loudness.integrated_lufs,
        s2.loudness.integrated_lufs
    );
    assert!((s1.levels.true_peak_max_db - s2.levels.true_peak_max_db).abs() < 1e-4);
}

#[test]
fn true_peak_catches_intersample_peak() {
    // Classic Nyquist/4 sine shifted by pi/4: sample peaks are 0.707 (-3 dBFS),
    // true peak is 1.0 (0 dBTP).
    let sr = 48_000.0;
    let frames = 4096;
    let mut sig = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let s = (std::f64::consts::FRAC_PI_2 * (i as f64) + std::f64::consts::FRAC_PI_4).sin() as f32;
        sig.push(s);
        sig.push(s);
    }
    let mut a = Analyzer::new();
    a.prepare(sr, 2, &AnalyzerConfig::default());
    let mut snap = AnalysisSnapshot::default();
    a.process(
        &sig,
        &mut Outputs {
            snapshot: &mut snap,
            spectrum: None,
            on_spectrogram_row: None,
            vectorscope: None,
            on_slot: None,
            on_wave: None,
        },
    );
    assert!(
        snap.levels.true_peak_max_db > -0.5,
        "expected true peak near 0 dBTP, got {}",
        snap.levels.true_peak_max_db
    );
}

#[test]
fn surround_81_and_ambisonics_iem_supported() {
    let sr = 48_000.0;
    for layout in [
        ChannelLayout::Mono,
        ChannelLayout::Stereo,
        ChannelLayout::Surround51,
        ChannelLayout::Surround71,
        ChannelLayout::Surround81,
        ChannelLayout::AmbisonicsFoa,
        ChannelLayout::AmbisonicsSoa,
        ChannelLayout::AmbisonicsToa,
    ] {
        let ch = layout.channel_count();
        let frames = 24_000;
        let mut sig = vec![0.0f32; frames * ch];
        for f in 0..frames {
            let s = (TAU * 1000.0 * (f as f64) / sr).sin() as f32 * 0.1;
            sig[f * ch] = s; // W or L/C
        }
        let cfg = AnalyzerConfig {
            layout,
            ..AnalyzerConfig::default()
        };
        let mut a = Analyzer::new();
        a.prepare(sr, ch, &cfg);
        let mut snap = AnalysisSnapshot::default();
        let mut rows = 0usize;
        let mut cb = |_r: &insigh_dsp::SpectrogramRow| rows += 1;
        a.process(
            &sig,
            &mut Outputs {
                snapshot: &mut snap,
                spectrum: None,
                on_spectrogram_row: Some(&mut cb),
                vectorscope: None,
                on_slot: None,
                on_wave: None,
            },
        );
        assert_eq!(snap.channels, ch);
        assert_eq!(snap.layout, layout);
        assert!(rows > 0, "expected spectrogram rows for {:?}", layout);
        assert!(snap.loudness.momentary_lufs.is_finite());
    }
}

#[test]
fn zero_alloc_during_process() {
    let sr = 48_000.0;
    let sig = sine_stereo(sr, 440.0, 0.5, 512);
    let mut a = Analyzer::new();
    a.prepare(sr, 2, &AnalyzerConfig::default());
    let mut snap = AnalysisSnapshot::default();
    let mut spec = SpectrumFrame::default();
    let mut vec_pts = Vec::<VecPoint>::with_capacity(2048);

    assert_no_alloc(|| {
        for _ in 0..10 {
            vec_pts.clear();
            let mut row_cb = |_r: &insigh_dsp::SpectrogramRow| {};
            let mut slot_cb = |_s: &insigh_dsp::Slot| {};
            let mut wave_cb = |_w: &insigh_dsp::WavePeak| {};
            a.process(
                &sig,
                &mut Outputs {
                    snapshot: &mut snap,
                    spectrum: Some(&mut spec),
                    on_spectrogram_row: Some(&mut row_cb),
                    vectorscope: Some(&mut vec_pts),
                    on_slot: Some(&mut slot_cb),
                    on_wave: Some(&mut wave_cb),
                },
            );
        }
    });
}

#[test]
fn slot_cadence_and_integrity_detectors() {
    for sr in [44_100.0, 48_000.0, 96_000.0] {
        let frames = (sr * 1.0) as usize; // 1.0 s -> 10 slots, 100 wave peaks
        let mut sig = sine_stereo(sr, 440.0, 0.25, frames);
        // Inject 1 flat-top clip run (5 samples at 1.0) on L at 0.25 s
        let clip_at = (sr * 0.25) as usize;
        for k in 0..5 {
            sig[(clip_at + k) * 2] = 1.0;
        }
        // Inject 1 isolated click impulse on R at 0.65 s
        let click_at = (sr * 0.65) as usize;
        sig[click_at * 2 + 1] += 0.5;

        let mut a = Analyzer::new();
        a.prepare(sr, 2, &AnalyzerConfig::default());
        let mut snap = AnalysisSnapshot::default();
        let mut slots = Vec::new();
        let mut waves = Vec::new();
        let mut on_slot = |s: &insigh_dsp::Slot| slots.push(*s);
        let mut on_wave = |w: &insigh_dsp::WavePeak| waves.push(*w);
        a.process(
            &sig,
            &mut Outputs {
                snapshot: &mut snap,
                spectrum: None,
                on_spectrogram_row: None,
                vectorscope: None,
                on_slot: Some(&mut on_slot),
                on_wave: Some(&mut on_wave),
            },
        );
        assert_eq!(slots.len(), 10, "expected 10 slots/s at {sr} Hz");
        assert_eq!(waves.len(), 100, "expected 100 wave peaks/s at {sr} Hz");
        let total_clips: u32 = slots.iter().map(|s| s.clips as u32).sum();
        let total_clicks: u32 = slots.iter().map(|s| s.clicks as u32).sum();
        assert!(total_clips >= 1, "expected clip detected at {sr} Hz");
        assert!(total_clicks >= 1, "expected click detected at {sr} Hz");
    }
}

#[test]
fn dc_offset_and_lowend_phase_and_bands() {
    let sr = 48_000.0;
    let frames = 48_000; // 1 s

    // 1. Pure DC offset at -20 dBFS (0.1)
    let dc_sig = vec![0.1f32; frames * 2];
    let mut a = Analyzer::new();
    a.prepare(sr, 2, &AnalyzerConfig::default());
    let mut snap = AnalysisSnapshot::default();
    let mut slots = Vec::new();
    let mut on_slot = |s: &insigh_dsp::Slot| slots.push(*s);
    a.process(
        &dc_sig,
        &mut Outputs {
            snapshot: &mut snap,
            spectrum: None,
            on_spectrogram_row: None,
            vectorscope: None,
            on_slot: Some(&mut on_slot),
            on_wave: None,
        },
    );
    let last_dc = slots.last().unwrap().dc_db;
    assert!((last_dc - (-20.0)).abs() < 0.5, "got DC = {last_dc} dBFS");

    // 2. Inverted-polarity 80 Hz sine -> corr_low < -0.9
    let mut inv_low = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let s = (TAU * 80.0 * (i as f64) / sr).sin() as f32 * 0.3;
        inv_low.push(s);
        inv_low.push(-s);
    }
    a.prepare(sr, 2, &AnalyzerConfig::default());
    slots.clear();
    let mut on_slot2 = |s: &insigh_dsp::Slot| slots.push(*s);
    a.process(
        &inv_low,
        &mut Outputs {
            snapshot: &mut snap,
            spectrum: None,
            on_spectrogram_row: None,
            vectorscope: None,
            on_slot: Some(&mut on_slot2),
            on_wave: None,
        },
    );
    let corr_low = slots.last().unwrap().corr_low;
    assert!(corr_low < -0.9, "expected corr_low < -0.9, got {corr_low}");

    // 3. 3500 Hz sine -> lands predominantly in Presence band (index 4: 2k..6k)
    let pres_sig = sine_stereo(sr, 3500.0, 0.25, frames);
    a.prepare(sr, 2, &AnalyzerConfig::default());
    slots.clear();
    let mut on_slot3 = |s: &insigh_dsp::Slot| slots.push(*s);
    a.process(
        &pres_sig,
        &mut Outputs {
            snapshot: &mut snap,
            spectrum: None,
            on_spectrogram_row: None,
            vectorscope: None,
            on_slot: Some(&mut on_slot3),
            on_wave: None,
        },
    );
    let bands = slots.last().unwrap().bands_db;
    assert!(
        bands[4] > bands[0] + 30.0 && bands[4] > bands[3] + 20.0,
        "expected Presence band dominant, got {:?}",
        bands
    );
}
