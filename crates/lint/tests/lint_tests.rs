use insigh_dsp::{MACRO_BANDS, Slot, THIRD_OCT_BANDS, THIRD_OCT_CENTERS_HZ, WavePeak};
use insigh_lint::{
    CheckStatus, DeliveryProfile, LintEngine, LintProfile, ReferenceProfile, RuleId, Severity,
    StoryStore, to_json,
};

fn healthy_slot(idx: u64) -> Slot {
    // Healthy -14 LUFS commercial-4.5-sloped stereo master with -1.5 dBTP peaks, PSR ~12 dB
    let mut third_oct = [0.0f32; THIRD_OCT_BANDS];
    for (i, &f) in THIRD_OCT_CENTERS_HZ.iter().enumerate() {
        third_oct[i] = -24.0 - 4.5 * (f / 1000.0).log2();
    }
    let ref_macro = ReferenceProfile::Commercial45.macro_target_rel_db();
    let mut bands = [0.0f32; MACRO_BANDS];
    for i in 0..MACRO_BANDS {
        bands[i] = -20.0 + ref_macro[i];
    }
    let peak_db = if idx % 10 == 0 { -2.0 } else { -6.5 };
    Slot {
        idx,
        m_lufs: -14.0,
        s_lufs: -14.0,
        i_lufs: -14.0,
        lra_lu: 7.0,
        peak_db,
        rms_db: -14.0,
        tp_db: peak_db + 0.3,
        psr_db: 12.5,
        bands_db: bands,
        third_oct_db: third_oct,
        sub_30_db: -36.0,
        ultra_20k_db: f32::NEG_INFINITY,
        centroid_hz: 1200.0,
        corr: 0.85,
        corr_low: 0.96,
        side_low_db: -24.0,
        balance_db: 0.1,
        mono_loss_lu: 0.4,
        clips: 0,
        overs: 0,
        clicks: 0,
        dc_db: -85.0,
        zero_run_ms: 0.0,
        cur_zero_run_ms: 0.0,
        lsb_mask: 0x00FF_FFFF, // full 24-bit active
        is_silent: false,
    }
}

fn eval_slots(slots: Vec<Slot>, profile: LintProfile, sr: f64) -> StoryStore {
    let mut store = StoryStore::new();
    store.set_profile(profile);
    store.reset(sr, 2);
    for s in slots {
        store.push_wave(WavePeak::default());
        store.push_slot(s);
    }
    LintEngine::evaluate(&mut store);
    store
}

fn has_rule(store: &StoryStore, rule: RuleId, min_sev: Severity) -> bool {
    store
        .report
        .findings
        .iter()
        .any(|f| f.rule == rule && f.severity >= min_sev)
}

#[test]
fn healthy_master_passes_all_warning_and_fail_rules() {
    let slots: Vec<Slot> = (0..100).map(healthy_slot).collect();
    let store = eval_slots(slots, LintProfile::default(), 48_000.0);
    let (fails, warns, _infos) = store.report.severity_counts();
    assert_eq!(fails, 0, "unexpected fails: {:?}", store.report.findings);
    assert_eq!(warns, 0, "unexpected warns: {:?}", store.report.findings);
    assert_eq!(store.report.scorecard.len(), 20);
    assert_eq!(
        store.report.rule_status(RuleId::PeakTrue).unwrap().status,
        CheckStatus::Pass
    );
    assert!(!store.report.story.is_empty());
}

#[test]
fn silence_pruning_discards_extended_silence_but_keeps_clips() {
    let mut store = StoryStore::new();
    store.reset(48_000.0, 2);
    // Feed 50 silent slots (5.0 s): only first 20 (2.0 s) should be retained, 30 skipped
    for i in 0..50 {
        store.push_slot(Slot {
            idx: i,
            is_silent: true,
            ..Slot::default()
        });
    }
    assert_eq!(store.slots.len(), 20);
    assert_eq!(store.skipped_silent_slots(), 30);

    // Incoming clip even during silence must be retained immediately!
    store.push_slot(Slot {
        idx: 50,
        is_silent: true,
        clips: 2,
        ..Slot::default()
    });
    assert_eq!(store.slots.len(), 21);

    // Reset overwrites cleanly
    store.reset(48_000.0, 2);
    assert!(store.slots.is_empty());
    assert!(store.waves.is_empty());
    assert_eq!(store.skipped_silent_slots(), 0);
}

#[test]
fn all_twenty_rules_trigger_on_defects() {
    // 1. LOUD.TARGET (EBU R128 broadcast fail)
    let mut s1: Vec<Slot> = (0..40).map(healthy_slot).collect();
    for s in &mut s1 {
        s.i_lufs = -14.0;
    }
    let st1 = eval_slots(
        s1,
        LintProfile {
            delivery: DeliveryProfile::EbuR128,
            reference: ReferenceProfile::Commercial45,
        },
        48_000.0,
    );
    assert!(has_rule(&st1, RuleId::LoudTarget, Severity::Fail));

    // 2. PEAK.TRUE (Spotify adaptive -2 dBTP when I > -14)
    let mut s2: Vec<Slot> = (0..40).map(healthy_slot).collect();
    for s in &mut s2 {
        s.i_lufs = -9.0;
        s.tp_db = -1.2; // exceeds -2.0 dBTP for loud Spotify master
    }
    let st2 = eval_slots(s2, LintProfile::default(), 48_000.0);
    assert!(has_rule(&st2, RuleId::PeakTrue, Severity::Fail));

    // 3. PEAK.CLIP
    let mut s3: Vec<Slot> = (0..40).map(healthy_slot).collect();
    s3[10].clips = 3;
    let st3 = eval_slots(s3, LintProfile::default(), 48_000.0);
    assert!(has_rule(&st3, RuleId::PeakClip, Severity::Fail));

    // 4. LOUD.UPHEADROOM (quiet track -20 LUFS with -1.5 dBTP peak -> Spotify can only boost +0.5 dB)
    let mut s4: Vec<Slot> = (0..40).map(healthy_slot).collect();
    for s in &mut s4 {
        s.i_lufs = -20.0;
        s.tp_db = -1.5;
    }
    let st4 = eval_slots(s4, LintProfile::default(), 48_000.0);
    assert!(has_rule(&st4, RuleId::LoudUpHeadroom, Severity::Warn));

    // 5 & 6 & 8. DYN.PSR + DYN.PLR_DR + DYN.PLATEAU (brickwall)
    let mut s5: Vec<Slot> = (0..60).map(healthy_slot).collect();
    for s in &mut s5 {
        s.i_lufs = -6.0;
        s.s_lufs = -6.0;
        s.rms_db = -6.0;
        s.peak_db = -0.2;
        s.tp_db = -0.2;
        s.psr_db = 5.2;
    }
    let st5 = eval_slots(s5, LintProfile::default(), 48_000.0);
    assert!(has_rule(&st5, RuleId::DynPsr, Severity::Fail));
    assert!(has_rule(&st5, RuleId::DynPlrDr, Severity::Warn));
    assert!(has_rule(&st5, RuleId::DynPlateau, Severity::Fail));

    // 7. DYN.MACRO (flat LRA < 3)
    let mut s7: Vec<Slot> = (0..70).map(healthy_slot).collect();
    for s in &mut s7 {
        s.lra_lu = 1.8;
    }
    let st7 = eval_slots(s7, LintProfile::default(), 48_000.0);
    assert!(has_rule(&st7, RuleId::DynMacro, Severity::Info));

    // 9 & 10. TONE.BALANCE + TONE.TILT (bright/excess Air)
    let mut s9: Vec<Slot> = (0..40).map(healthy_slot).collect();
    for s in &mut s9 {
        s.bands_db[5] += 10.0;
        for (i, &f) in THIRD_OCT_CENTERS_HZ.iter().enumerate() {
            s.third_oct_db[i] = -24.0 - 1.5 * (f / 1000.0).log2(); // way brighter than -4.5
        }
    }
    let st9 = eval_slots(s9, LintProfile::default(), 48_000.0);
    assert!(has_rule(&st9, RuleId::ToneBalance, Severity::Fail));
    assert!(has_rule(&st9, RuleId::ToneTilt, Severity::Warn));

    // 11. TONE.RESONANCE (persistent +12 dB spike at 1 kHz, index 17)
    let mut s11: Vec<Slot> = (0..40).map(healthy_slot).collect();
    for s in &mut s11 {
        s.third_oct_db[17] += 12.0;
    }
    let st11 = eval_slots(s11, LintProfile::default(), 48_000.0);
    assert!(has_rule(&st11, RuleId::ToneResonance, Severity::Warn));

    // 12. TONE.SUB (rumble < 30 Hz hotter than 30-60 Hz)
    let mut s12: Vec<Slot> = (0..40).map(healthy_slot).collect();
    for s in &mut s12 {
        s.sub_30_db = s.bands_db[0] + 4.0;
    }
    let st12 = eval_slots(s12, LintProfile::default(), 48_000.0);
    assert!(has_rule(&st12, RuleId::ToneSub, Severity::Warn));

    // 13. TONE.BANDLIMIT (16 kHz brickwall cutoff + ultrasonic at 96 kHz)
    let mut s13: Vec<Slot> = (0..40).map(healthy_slot).collect();
    for s in &mut s13 {
        s.third_oct_db[29] = -95.0; // 16 kHz drops >30 dB below 12.5 kHz
        s.ultra_20k_db = -35.0;
    }
    let st13 = eval_slots(s13, LintProfile::default(), 96_000.0);
    assert!(has_rule(&st13, RuleId::ToneBandlimit, Severity::Warn));

    // 14, 15, 16. STEREO.MONO + STEREO.LOWEND + STEREO.BALANCE
    let mut s14: Vec<Slot> = (0..40).map(healthy_slot).collect();
    for s in &mut s14 {
        s.corr = -0.4;
        s.corr_low = -0.3;
        s.balance_db = 2.6;
    }
    let st14 = eval_slots(s14, LintProfile::default(), 48_000.0);
    assert!(has_rule(&st14, RuleId::StereoMono, Severity::Fail));
    assert!(has_rule(&st14, RuleId::StereoLowEnd, Severity::Fail));
    assert!(has_rule(&st14, RuleId::StereoBalance, Severity::Fail));

    // 17, 18, 19, 20. INTEG.DC + INTEG.BITS + INTEG.CLICK + INTEG.EDGES
    let mut s17: Vec<Slot> = (0..40).map(healthy_slot).collect();
    for s in &mut s17 {
        s.dc_db = -35.0;
        s.lsb_mask = 0x00FF_FF00; // 16-bit padded into 24-bit
    }
    s17[15].clicks = 2;
    s17[20].zero_run_ms = 45.0; // mid-program dropout
    let st17 = eval_slots(s17, LintProfile::default(), 48_000.0);
    assert!(has_rule(&st17, RuleId::IntegDc, Severity::Fail));
    assert!(has_rule(&st17, RuleId::IntegBits, Severity::Info));
    assert!(has_rule(&st17, RuleId::IntegClick, Severity::Warn));
    assert!(has_rule(&st17, RuleId::IntegEdges, Severity::Fail));
}

#[test]
fn section_segmentation_and_json_export() {
    // 60 s synthetic song: 0..15 quiet, 15..30 loud chorus, 30..45 breakdown, 45..60 loud chorus
    let mut slots = Vec::with_capacity(600);
    for i in 0..600 {
        let mut s = healthy_slot(i as u64);
        if i < 150 {
            s.s_lufs = -22.0;
            s.m_lufs = -22.0;
            s.bands_db = [-34.0, -28.0, -24.0, -22.0, -26.0, -32.0];
            s.centroid_hz = 700.0;
            s.corr = 0.92;
        } else if i < 300 || i >= 450 {
            s.s_lufs = -10.0;
            s.m_lufs = -10.0;
            s.bands_db = [-12.0, -10.0, -14.0, -13.0, -14.0, -16.0];
            s.centroid_hz = 2600.0;
            s.corr = 0.58;
            s.psr_db = 7.2;
        } else {
            s.s_lufs = -20.0;
            s.m_lufs = -20.0;
            s.bands_db = [-32.0, -26.0, -22.0, -20.0, -25.0, -30.0];
            s.centroid_hz = 800.0;
            s.corr = 0.90;
        }
        s.i_lufs = -14.0;
        slots.push(s);
    }
    let store = eval_slots(slots.clone(), LintProfile::default(), 48_000.0);
    assert!(
        store.report.sections.len() >= 3,
        "expected >= 3 sections, got {:?}",
        store.report.sections
    );
    assert!(!store.report.events.is_empty(), "expected drop/breakdown events");

    let json = to_json(&store.report, &slots);
    assert!(json.contains("\"schema\": \"insigh.report/1\""));
    assert!(json.contains("\"normalization\":"));
    assert!(json.contains("\"sections\":"));
    assert!(json.contains("\"findings\":"));
    assert!(json.contains("\"story\":"));
    assert!(json.contains("\"series\":"));
    // Basic structural balance check
    assert_eq!(json.matches('{').count(), json.matches('}').count());
    assert_eq!(json.matches('[').count(), json.matches(']').count());
}
