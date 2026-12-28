use insigh::{Insigh, InsighParams};
use std::f64::consts::TAU;
use std::sync::Arc;
use std::time::Duration;
use truce::prelude::*;

#[test]
fn live_worker_populates_story_store() {
    let params = Arc::new(InsighParams::default());
    let cx = InitContext::new(None);
    let mut state = Insigh::init(&params, &cx);
    let cfg = AudioConfig::new(48_000.0, 512);
    Insigh::reset(&mut state, &params, &cfg); std::thread::sleep(Duration::from_millis(30));

    let sr = 48_000.0;
    let block = 512usize;
    let mut in_l = vec![0.0f32; block];
    let mut in_r = vec![0.0f32; block];
    let mut out_l = vec![0.0f32; block];
    let mut out_r = vec![0.0f32; block];
    let events = EventList::with_capacity(0);
    let transport = TransportInfo::default();
    let mut out_events = EventList::with_capacity(0);

    // Feed 2 seconds of 440 Hz stereo sine in 512-frame chunks
    let mut sample_idx = 0usize;
    for _ in 0..((sr as usize * 2) / block) {
        for i in 0..block {
            let s = (TAU * 440.0 * (sample_idx as f64) / sr).sin() as f32 * 0.35;
            in_l[i] = s;
            in_r[i] = s * 0.9;
            sample_idx += 1;
        }
        let ins: [&[f32]; 2] = [&in_l, &in_r];
        let mut outs: [&mut [f32]; 2] = [&mut out_l, &mut out_r];
        let mut buf = unsafe { AudioBuffer::from_slices(&ins, &mut outs, block) };
        let mut pcx = ProcessContext::new(&transport, sr, block, &mut out_events);
        Insigh::process(&mut state, &params, &mut buf, &events, &mut pcx);
    }

    for _ in 0..40 {
        if state.hub.story.lock().unwrap().slots.len() >= 15 {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let st = state.hub.story.lock().unwrap();
    println!(
        "slots={} waves={} version={} duration_s={:.2} I={:.2} findings={}",
        st.slots.len(),
        st.waves.len(),
        st.version,
        st.report.summary.duration_s,
        st.report.summary.integrated_lufs,
        st.report.findings.len()
    );
    assert!(st.slots.len() >= 15, "expected >= 15 slots, got {}", st.slots.len());
    assert!(st.waves.len() >= 150, "expected >= 150 waves, got {}", st.waves.len());
    drop(st);

    // Transport stop -> play transition must reset integrated loudness & story take
    let mut play_transport = TransportInfo::default();
    play_transport.playing = true;
    let ins: [&[f32]; 2] = [&in_l, &in_r];
    let mut outs: [&mut [f32]; 2] = [&mut out_l, &mut out_r];
    let mut buf = unsafe { AudioBuffer::from_slices(&ins, &mut outs, block) };
    let mut pcx = ProcessContext::new(&play_transport, sr, block, &mut out_events);
    Insigh::process(&mut state, &params, &mut buf, &events, &mut pcx);
    std::thread::sleep(Duration::from_millis(50));
    let st2 = state.hub.story.lock().unwrap();
    assert!(
        st2.slots.len() < 5,
        "expected play edge to reset story take, still had {} slots",
        st2.slots.len()
    );
}
