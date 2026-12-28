//! Insigh — zero-latency, GPU-friendly audio analysis plugin (Pieworks / `work.stdpi.audio.insigh`).
//!
//! Built on `truce` for CLAP + VST3 export from one codebase.
//! - Audio thread: bit-exact passthrough (0 latency, 0 tail) + lock-free SPSC copy.
//! - Analysis thread: `insigh-dsp` (EBU R128, BS.1770-4, true peak, FFT spectrum,
//!   spectrogram rows, correlation/vectorscope). Supports Mono, Stereo, 5.1, 7.1, 8.1,
//!   and Ambisonics (IEM / ACN-SN3D: FOA 4ch, SOA 9ch, TOA 16ch).
//! - UI: `insigh-gfx` raylib-style immediate-mode interface.

pub mod help;
pub mod keymap;
pub mod link;
pub mod shared;
pub mod story_ui;
pub mod ui;
pub mod user_config;
#[cfg(target_os = "windows")]
pub mod win32_editor;
#[cfg(target_os = "linux")]
pub mod x11_editor;

use std::collections::HashMap;
use std::sync::OnceLock;

/// Lightweight registry mapping each plugin instance's `params` pointer to its `SharedHub`
/// so `PluginLogic::editor(params)` attaches directly to the live audio analysis stream.
fn hub_registry() -> &'static std::sync::Mutex<HashMap<usize, Arc<SharedHub>>> {
    static REG: OnceLock<std::sync::Mutex<HashMap<usize, Arc<SharedHub>>>> = OnceLock::new();
    REG.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}

fn register_hub(key: usize, hub: Arc<SharedHub>) {
    if let Ok(mut map) = hub_registry().lock() {
        map.insert(key, hub);
    }
}

fn lookup_hub(key: usize) -> Option<Arc<SharedHub>> {
    hub_registry().lock().ok()?.get(&key).cloned()
}

use crate::link::{LinkRole, MatchEq, SlaveMode, global_link_bus};
use insigh_dsp::{
    AnalysisSnapshot, Analyzer, AnalyzerConfig, ChannelLayout, Outputs, Slot, SpectrumFrame,
    SpectrogramRow, VecPoint, WavePeak,
};
use insigh_lint::{DeliveryProfile, LintEngine, LintProfile, ReferenceProfile, StoryStore, export_to_cache};
use insigh_rt::{Consumer, Producer, TripleConsumer, TripleProducer, ring, triple_buffer};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering};
use std::thread::{self, JoinHandle};
use truce::prelude::*;

/// Sample ring capacity in interleaved f32 scalars (~2.7s stereo at 48 kHz).
const AUDIO_RING_CAP: usize = 1 << 18;
/// Spectrogram row queue capacity.
const ROW_RING_CAP: usize = 64;

/// Commands sent from the UI to the analysis worker.
#[derive(Clone, Copy, Debug)]
pub enum WorkerCmd {
    /// Reset integrated loudness, LRA, true-peak max, and sample-peak holds.
    ResetIntegrated,
    /// Change channel layout interpretation.
    SetLayout(ChannelLayout),
    /// Toggle spectral (FFT + spectrogram) computation.
    SetSpectralEnabled(bool),
    /// Switch frequency axis scale between Log and Linear.
    SetFreqScale(insigh_dsp::FreqScale),
    /// Change spectrum release / peak-hold decay rate.
    SetDecayRate(insigh_dsp::DecayRate),
    /// Reconfigure FFT size and window function on the worker thread.
    SetFftConfig(insigh_dsp::FftSize, insigh_dsp::WindowKind),
    /// Switch spectral analysis downmix mode (Mono / Mid / Side / Peak).
    SetAnalysisMode(insigh_dsp::AnalysisMode),
    /// Switch Fourier / spectral transform algorithm (STFT / CQT / PSD / HARM).
    SetTransformMode(insigh_dsp::TransformMode),
    /// Re-prepare sample rate, channel count, and layout on the worker thread (Phase 0 fix).
    Prepare {
        /// Active host sample rate.
        sample_rate: f64,
        /// Active host channel count.
        channels: usize,
        /// Active channel layout.
        layout: ChannelLayout,
    },
    /// Change mastering linter delivery + tonal reference profile.
    SetLintProfile(LintProfile),
    /// Export the current take's lint report as JSON into the centralized cache dir.
    ExportReport,
}

/// Serializable per-instance UI & analysis state persisted across editor close/open and DAW project save/load.
#[derive(Clone, Copy, Debug)]
pub struct UiState {
    /// Active view tab (`0`=Spec, `1`=2D, `2`=Both, `3`=3D).
    pub tab: u8,
    /// Fourier transform mode (`0`=STFT, `1`=CQT, `2`=PSD, `3`=HARM).
    pub transform_mode: u8,
    /// Channel mix mode (`0`=Mono, `1`=Mid, `2`=Side, `3`=Peak).
    pub analysis_mode: u8,
    /// FFT window (`0`=Hann, `1`=Hamming, `2`=BlackmanHarris, `3`=FlatTop).
    pub window_kind: u8,
    /// FFT size (`0`=2048 .. `4`=32768).
    pub fft_size: u8,
    /// Frequency scale (`0`=Log, `1`=Linear).
    pub freq_scale: u8,
    /// Decay rate (`0`=Fast .. `3`=VerySlow).
    pub decay_rate: u8,
    /// Color palette (`0`=Inferno .. `4`=Mono).
    pub palette: u8,
    /// Loudness target (`0`=EBU-23, `1`=Stream-14, `2`=ATSC-24).
    pub target: u8,
    /// Chart smoothing (`0`=Fast, `1`=Smooth, `2`=Silky).
    pub chart_smooth: u8,
    /// 3D mesh quality (`0`=Low .. `3`=Ultra).
    pub mesh_quality: u8,
    /// Flags: bit0=wireframe, bit1=grid, bit2=paused.
    pub flags: u8,
    /// 3D camera yaw.
    pub yaw: f32,
    /// 3D camera pitch.
    pub pitch: f32,
    /// 3D camera distance.
    pub distance: f32,
    /// 3D height gain scale.
    pub height_scale: f32,
    /// Delivery lint profile index (0=Spotify .. 9=Vinyl).
    pub delivery_profile: u8,
    /// Tonal reference profile index (0=Commercial45 .. 3=Acoustic).
    pub reference_profile: u8,
    /// Multi-instance link role (0=Solo, 1=Main, 2=Slave).
    pub link_role: u8,
    /// Slave operating mode (0=EqMatch, 1=PreTap).
    pub slave_mode: u8,
    /// Slave EQ match strength percentage (0, 25, 50, 75, 100).
    pub match_strength_pct: u8,
    /// User UI scale percentage (`0`=Auto by window size & HiDPI, or `100`/`125`/`150`/`200`).
    pub ui_scale_pct: u8,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            tab: 4,            // STORY is the primary main mode
            transform_mode: 0,
            analysis_mode: 0,
            window_kind: 0,
            fft_size: 1,       // N4096
            freq_scale: 0,     // Log
            decay_rate: 1,     // Medium
            palette: 0,        // Inferno
            target: 0,         // EBU -23
            chart_smooth: 2,   // Silky
            mesh_quality: 2,   // High
            flags: 0b1010,     // grid ON, wireframe OFF, tone overlay ON
            yaw: -0.55,
            pitch: 0.48,
            distance: 1.72,
            height_scale: 0.58,
            delivery_profile: 0,
            reference_profile: 0,
            link_role: 0,
            slave_mode: 0,
            match_strength_pct: 50,
            ui_scale_pct: 0,
        }
    }
}

impl UiState {
    const MAGIC: &'static [u8; 4] = b"INSG";
    const VERSION: u8 = 1;

    /// Encode to a compact versioned byte blob for `PluginLogic::save_state`.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(4 + 1 + 12 + 16 + 5);
        out.extend_from_slice(Self::MAGIC);
        out.push(Self::VERSION);
        out.push(self.tab);
        out.push(self.transform_mode);
        out.push(self.analysis_mode);
        out.push(self.window_kind);
        out.push(self.fft_size);
        out.push(self.freq_scale);
        out.push(self.decay_rate);
        out.push(self.palette);
        out.push(self.target);
        out.push(self.chart_smooth);
        out.push(self.mesh_quality);
        out.push(self.flags);
        out.extend_from_slice(&self.yaw.to_le_bytes());
        out.extend_from_slice(&self.pitch.to_le_bytes());
        out.extend_from_slice(&self.distance.to_le_bytes());
        out.extend_from_slice(&self.height_scale.to_le_bytes());
        out.push(self.delivery_profile);
        out.push(self.reference_profile);
        out.push(self.link_role);
        out.push(self.slave_mode);
        out.push(self.match_strength_pct);
        out.push(self.ui_scale_pct);
        out
    }

    /// Decode from a byte blob produced by [`Self::to_bytes`].
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 4 + 1 + 12 + 16 || &bytes[0..4] != Self::MAGIC || bytes[4] != Self::VERSION
        {
            return None;
        }
        let read_f32 = |off: usize| -> f32 {
            f32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
        };
        let (delivery_profile, reference_profile) = if bytes.len() >= 35 {
            (bytes[33], bytes[34])
        } else {
            (0, 0)
        };
        let (link_role, slave_mode, match_strength_pct) = if bytes.len() >= 38 {
            (bytes[35], bytes[36], bytes[37])
        } else {
            (0, 0, 50)
        };
        let ui_scale_pct = if bytes.len() >= 39 {
            let v = bytes[38];
            if v == 0 { 0 } else { v.clamp(75, 250) }
        } else {
            0
        };
        Some(Self {
            tab: bytes[5],
            transform_mode: bytes[6],
            analysis_mode: bytes[7],
            window_kind: bytes[8],
            fft_size: bytes[9],
            freq_scale: bytes[10],
            decay_rate: bytes[11],
            palette: bytes[12],
            target: bytes[13],
            chart_smooth: bytes[14],
            mesh_quality: bytes[15],
            flags: bytes[16],
            yaw: read_f32(17),
            pitch: read_f32(21),
            distance: read_f32(25),
            height_scale: read_f32(29),
            delivery_profile,
            reference_profile,
            link_role,
            slave_mode,
            match_strength_pct,
            ui_scale_pct,
        })
    }
}

/// Shared handles bridging the audio thread, analysis worker, and UI.
pub struct SharedHub {
    /// Latest scalar/meter snapshot consumer (UI reads).
    pub snapshot_rx: std::sync::Mutex<TripleConsumer<AnalysisSnapshot>>,
    /// Latest spectrum frame consumer (UI reads).
    pub spectrum_rx: std::sync::Mutex<TripleConsumer<SpectrumFrame>>,
    /// Incoming spectrogram rows (UI drains).
    pub row_rx: std::sync::Mutex<Consumer<SpectrogramRow>>,
    /// Latest vectorscope point batch (UI reads).
    pub vec_rx: std::sync::Mutex<TripleConsumer<Vec<VecPoint>>>,
    /// Command sender from UI to worker.
    pub cmd_tx: std::sync::Mutex<Producer<WorkerCmd>>,
    /// Persisted UI/analysis preferences (survives editor close/reopen and DAW save/load).
    pub ui_state: std::sync::Mutex<UiState>,
    /// Shared rolling timeline & mastering lint report store (survives editor close/reopen).
    pub story: Arc<std::sync::Mutex<StoryStore>>,
    /// Lock-free signal from audio thread when host channel count changes (0 = unchanged).
    pub requested_channels: Arc<AtomicUsize>,
    /// Lock-free signal from audio thread on transport stop -> play transition to reset playback stream.
    pub reset_requested: Arc<AtomicBool>,
    /// Monotonic epoch incremented on every playback-start reset so UI clears sparkline/buffers immediately.
    pub take_epoch: Arc<AtomicU64>,
    /// Multi-instance link role (0=Solo, 1=Main, 2=Slave), lock-free for audio & worker threads.
    pub link_role: Arc<AtomicU8>,
    /// Slave operating mode (0=EqMatch, 1=Tap), lock-free for audio thread.
    pub slave_mode: Arc<AtomicU8>,
    /// Slave EQ match strength percentage (0..=100), lock-free for audio thread.
    pub match_strength_pct: Arc<AtomicU8>,
    /// Audio-thread ring drop counter.
    pub dropped_samples: AtomicU64,
}

/// Plugin parameters exposed to the host (minimal surface; analysis settings live in UI/state).
#[derive(Params)]
pub struct InsighParams {
    /// Freeze display updates (automatable).
    #[param(name = "Freeze", default = false)]
    pub freeze: BoolParam,
}

/// Plugin state implementing `truce::prelude::PluginLogic`.
pub struct Insigh {
    sample_rate: f64,
    channels: usize,
    layout: ChannelLayout,
    was_playing: bool,
    match_eq: MatchEq,
    audio_tx: Producer<f32>,
    interleave_buf: Vec<f32>,
    offline_analyzer: Analyzer,
    offline_snap_tx: TripleProducer<AnalysisSnapshot>,
    offline_spec_buf: SpectrumFrame,
    offline_row_tx: Producer<SpectrogramRow>,
    offline_vec_buf: Vec<VecPoint>,
    stop_flag: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    /// Shared hub accessible by the editor UI.
    pub hub: Arc<SharedHub>,
}

impl Insigh {
    #[allow(clippy::too_many_arguments)]
    fn spawn_worker(
        sample_rate: f64,
        channels: usize,
        layout: ChannelLayout,
        mut audio_rx: Consumer<f32>,
        mut snap_tx: TripleProducer<AnalysisSnapshot>,
        mut spec_tx: TripleProducer<SpectrumFrame>,
        mut row_tx: Producer<SpectrogramRow>,
        mut vec_tx: TripleProducer<Vec<VecPoint>>,
        mut cmd_rx: Consumer<WorkerCmd>,
        story: Arc<std::sync::Mutex<StoryStore>>,
        requested_channels: Arc<AtomicUsize>,
        reset_requested: Arc<AtomicBool>,
        link_role: Arc<AtomicU8>,
        stop: Arc<AtomicBool>,
    ) -> JoinHandle<()> {
        thread::Builder::new()
            .name("insigh-worker".into())
            .spawn(move || {
                let mut cur_sr = sample_rate;
                let mut cur_ch = channels.max(1);
                let mut cur_layout = layout;
                let mut analyzer = Analyzer::new();
                analyzer.prepare(
                    cur_sr,
                    cur_ch,
                    &AnalyzerConfig {
                        layout: cur_layout,
                        ..AnalyzerConfig::default()
                    },
                );
                let mut chunk = vec![0.0f32; 4096 * cur_ch];
                let mut snap = AnalysisSnapshot::default();
                let mut spec = SpectrumFrame::default();
                let mut vec_pts = Vec::<VecPoint>::with_capacity(2048);
                let mut slot_batch = Vec::<Slot>::with_capacity(32);
                let mut wave_batch = Vec::<WavePeak>::with_capacity(320);

                while !stop.load(Ordering::Acquire) {
                    // Check lock-free transport stop -> play reset signal: flush stale ring & reset playback stream
                    if reset_requested.swap(false, Ordering::AcqRel) {
                        while audio_rx.pop_slice(&mut chunk) > 0 {}
                        analyzer.reset_integrated();
                        if let Ok(mut st) = story.lock() {
                            st.reset(cur_sr, cur_ch);
                        }
                    }

                    // Check lock-free audio-thread channel-count change signal
                    let req_ch = requested_channels.swap(0, Ordering::AcqRel);
                    if req_ch > 0 && req_ch != cur_ch {
                        cur_ch = req_ch.clamp(1, insigh_dsp::MAX_CHANNELS);
                        cur_layout = cur_layout.reconcile(cur_ch);
                        // Discard stale interleaved samples from previous channel count
                        while audio_rx.pop_slice(&mut chunk) > 0 {}
                        chunk.resize(4096 * cur_ch, 0.0);
                        analyzer.reprepare(cur_sr, cur_ch, cur_layout);
                        if let Ok(mut st) = story.lock() {
                            st.reset(cur_sr, cur_ch);
                        }
                    }

                    while let Some(cmd) = cmd_rx.pop() {
                        match cmd {
                            WorkerCmd::ResetIntegrated => {
                                analyzer.reset_integrated();
                                if let Ok(mut st) = story.lock() {
                                    st.reset(cur_sr, cur_ch);
                                }
                            }
                            WorkerCmd::Prepare {
                                sample_rate: sr,
                                channels: ch,
                                layout: lay,
                            } => {
                                let new_sr = sr.max(8_000.0);
                                let new_ch = ch.clamp(1, insigh_dsp::MAX_CHANNELS);
                                let new_layout = lay.reconcile(new_ch);
                                if (new_sr - cur_sr).abs() > 1.0 || new_ch != cur_ch || new_layout != cur_layout {
                                    cur_sr = new_sr;
                                    cur_ch = new_ch;
                                    cur_layout = new_layout;
                                    while audio_rx.pop_slice(&mut chunk) > 0 {}
                                    chunk.resize(4096 * cur_ch, 0.0);
                                    analyzer.reprepare(cur_sr, cur_ch, cur_layout);
                                    if let Ok(mut st) = story.lock() {
                                        st.reset(cur_sr, cur_ch);
                                    }
                                }
                            }
                            WorkerCmd::SetLayout(l) => {
                                cur_layout = l.reconcile(cur_ch);
                                analyzer.set_layout(cur_layout);
                            }
                            WorkerCmd::SetSpectralEnabled(e) => analyzer.set_spectral_enabled(e),
                            WorkerCmd::SetFreqScale(s) => analyzer.set_freq_scale(s),
                            WorkerCmd::SetDecayRate(r) => analyzer.set_decay_rate(r),
                            WorkerCmd::SetFftConfig(sz, win) => analyzer.set_fft_config(sz, win),
                            WorkerCmd::SetAnalysisMode(m) => analyzer.set_analysis_mode(m),
                            WorkerCmd::SetTransformMode(t) => analyzer.set_transform_mode(t),
                            WorkerCmd::SetLintProfile(p) => {
                                analyzer.set_true_peak_ceiling_db(
                                    p.delivery.true_peak_ceiling(f32::NEG_INFINITY),
                                );
                                if let Ok(mut st) = story.lock() {
                                    st.set_profile(p);
                                    LintEngine::evaluate(&mut st);
                                }
                            }
                            WorkerCmd::ExportReport => {
                                if let Ok(mut st) = story.lock() {
                                    LintEngine::evaluate(&mut st);
                                    let slice: Vec<Slot> = st.slots.iter().copied().collect();
                                    if let Ok(path) = export_to_cache(&st.report, &slice) {
                                        st.last_export_path =
                                            Some(path.to_string_lossy().into_owned());
                                        st.version = st.version.wrapping_add(1);
                                    }
                                }
                            }
                        }
                    }

                    let mut read_any = false;
                    loop {
                        if reset_requested.swap(false, Ordering::AcqRel) {
                            while audio_rx.pop_slice(&mut chunk) > 0 {}
                            analyzer.reset_integrated();
                            if let Ok(mut st) = story.lock() {
                                st.reset(cur_sr, cur_ch);
                            }
                            break;
                        }
                        let avail = audio_rx.pop_slice(&mut chunk);
                        if avail == 0 {
                            break;
                        }
                        read_any = true;
                        vec_pts.clear();
                        slot_batch.clear();
                        wave_batch.clear();
                        let prev_seq = spec.seq;
                        let mut push_row = |r: &SpectrogramRow| {
                            let _ = row_tx.push(*r);
                        };
                        let mut push_slot = |s: &Slot| {
                            slot_batch.push(*s);
                        };
                        let mut push_wave = |w: &WavePeak| {
                            wave_batch.push(*w);
                        };
                        analyzer.process(
                            &chunk[..avail],
                            &mut Outputs {
                                snapshot: &mut snap,
                                spectrum: Some(&mut spec),
                                on_spectrogram_row: Some(&mut push_row),
                                vectorscope: Some(&mut vec_pts),
                                on_slot: Some(&mut push_slot),
                                on_wave: Some(&mut push_wave),
                            },
                        );
                        snap_tx.write(snap);
                        if !slot_batch.is_empty() || !wave_batch.is_empty() {
                            if let Ok(mut st) = story.lock() {
                                let mut need_lint = false;
                                let mut w_idx = 0usize;
                                let w_per_slot = if !slot_batch.is_empty() {
                                    (wave_batch.len() / slot_batch.len()).max(1)
                                } else {
                                    wave_batch.len()
                                };
                                for (si, s) in slot_batch.iter().enumerate() {
                                    let end = if si + 1 == slot_batch.len() {
                                        wave_batch.len()
                                    } else {
                                        (w_idx + w_per_slot).min(wave_batch.len())
                                    };
                                    for w in &wave_batch[w_idx..end] {
                                        st.push_wave(*w);
                                    }
                                    w_idx = end;
                                    if st.push_slot(*s) {
                                        need_lint = true;
                                    }
                                }
                                if slot_batch.is_empty() {
                                    for w in &wave_batch {
                                        st.push_wave(*w);
                                    }
                                }
                                if need_lint {
                                    LintEngine::evaluate(&mut st);
                                    if LinkRole::from_u8(link_role.load(Ordering::Acquire))
                                        == LinkRole::Main
                                    {
                                        let mut corr = [0.0f32; insigh_dsp::MACRO_BANDS];
                                        for (b, c) in corr.iter_mut().enumerate() {
                                            *c = (-st.report.summary.bands_dev_db[b]).clamp(-6.0, 6.0);
                                        }
                                        global_link_bus().publish_main_eq(corr);
                                    }
                                }
                            }
                        }
                        if spec.seq != prev_seq {
                            if LinkRole::from_u8(link_role.load(Ordering::Acquire)) == LinkRole::Slave {
                                global_link_bus().publish_slave_spectrum(&spec.bins);
                            }
                            let slot = spec_tx.input_mut();
                            if slot.bins.len() != spec.bins.len() {
                                slot.bins.resize(spec.bins.len(), 0.0);
                                slot.hold.resize(spec.hold.len(), 0.0);
                            }
                            slot.bins.copy_from_slice(&spec.bins);
                            slot.hold.copy_from_slice(&spec.hold);
                            slot.sample_rate = spec.sample_rate;
                            slot.min_freq = spec.min_freq;
                            slot.max_freq = spec.max_freq;
                            slot.seq = spec.seq;
                            spec_tx.publish();
                        }
                        if !vec_pts.is_empty() {
                            let slot = vec_tx.input_mut();
                            slot.clear();
                            slot.extend_from_slice(&vec_pts);
                            vec_tx.publish();
                        }
                    }

                    if !read_any {
                        thread::sleep(std::time::Duration::from_millis(4));
                    }
                }
            })
            .expect("failed to spawn insigh analysis worker")
    }
}

impl Default for Insigh {
    fn default() -> Self {
        let (audio_tx, _) = ring::<f32>(16);
        let (_, snap_rx) = triple_buffer(AnalysisSnapshot::default());
        let (_, spec_rx) = triple_buffer(SpectrumFrame::default());
        let (_, row_rx) = ring::<SpectrogramRow>(2);
        let (_, vec_rx) = triple_buffer(Vec::<VecPoint>::new());
        let (cmd_tx, _) = ring::<WorkerCmd>(4);
        let (off_snap_tx, _) = triple_buffer(AnalysisSnapshot::default());
        let (off_row_tx, _) = ring::<SpectrogramRow>(2);

        Self {
            sample_rate: 48_000.0,
            channels: 2,
            layout: ChannelLayout::Stereo,
            was_playing: false,
            match_eq: MatchEq::new(),
            audio_tx,
            interleave_buf: Vec::new(),
            offline_analyzer: Analyzer::new(),
            offline_snap_tx: off_snap_tx,
            offline_spec_buf: SpectrumFrame::default(),
            offline_row_tx: off_row_tx,
            offline_vec_buf: Vec::new(),
            stop_flag: Arc::new(AtomicBool::new(false)),
            worker: None,
            hub: Arc::new(SharedHub {
                snapshot_rx: std::sync::Mutex::new(snap_rx),
                spectrum_rx: std::sync::Mutex::new(spec_rx),
                row_rx: std::sync::Mutex::new(row_rx),
                vec_rx: std::sync::Mutex::new(vec_rx),
                cmd_tx: std::sync::Mutex::new(cmd_tx),
                ui_state: std::sync::Mutex::new(UiState::default()),
                story: Arc::new(std::sync::Mutex::new(StoryStore::new())),
                requested_channels: Arc::new(AtomicUsize::new(0)),
                reset_requested: Arc::new(AtomicBool::new(false)),
                take_epoch: Arc::new(AtomicU64::new(0)),
                link_role: Arc::new(AtomicU8::new(0)),
                slave_mode: Arc::new(AtomicU8::new(0)),
                match_strength_pct: Arc::new(AtomicU8::new(50)),
                dropped_samples: AtomicU64::new(0),
            }),
        }
    }
}

impl Drop for Insigh {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
}

impl PluginLogic for Insigh {
    type Params = InsighParams;
    type DspState = Self;

    fn supports_in_place() -> bool {
        true
    }

    fn bus_layouts() -> Vec<BusLayout> {
        vec![
            BusLayout::stereo(),
            BusLayout::mono(),
            BusLayout::new()
                .with_input("Main", ChannelConfig::Custom(4))
                .with_output("Main", ChannelConfig::Custom(4)), // FOA (IEM)
            BusLayout::new()
                .with_input("Main", ChannelConfig::Custom(6))
                .with_output("Main", ChannelConfig::Custom(6)), // 5.1
            BusLayout::new()
                .with_input("Main", ChannelConfig::Custom(8))
                .with_output("Main", ChannelConfig::Custom(8)), // 7.1
            BusLayout::new()
                .with_input("Main", ChannelConfig::Custom(9))
                .with_output("Main", ChannelConfig::Custom(9)), // 8.1 / SOA (IEM)
            BusLayout::new()
                .with_input("Main", ChannelConfig::Custom(16))
                .with_output("Main", ChannelConfig::Custom(16)), // TOA (IEM)
        ]
    }

    fn init(params: &Self::Params, _cx: &InitContext) -> Self::DspState {
        let (audio_tx, audio_rx) = ring::<f32>(AUDIO_RING_CAP);
        let (snap_tx, snap_rx) = triple_buffer(AnalysisSnapshot::default());
        let (spec_tx, spec_rx) = triple_buffer(SpectrumFrame::default());
        let (row_tx, row_rx) = ring::<SpectrogramRow>(ROW_RING_CAP);
        let (vec_tx, vec_rx) = triple_buffer(Vec::<VecPoint>::with_capacity(2048));
        let (cmd_tx, cmd_rx) = ring::<WorkerCmd>(32);

        let (off_snap_tx, _) = triple_buffer(AnalysisSnapshot::default());
        let (off_row_tx, _) = ring::<SpectrogramRow>(8);

        let story = Arc::new(std::sync::Mutex::new(StoryStore::new()));
        let requested_channels = Arc::new(AtomicUsize::new(0));
        let reset_requested = Arc::new(AtomicBool::new(false));
        let take_epoch = Arc::new(AtomicU64::new(0));
        let link_role = Arc::new(AtomicU8::new(0));
        let slave_mode = Arc::new(AtomicU8::new(0));
        let match_strength_pct = Arc::new(AtomicU8::new(50));
        let stop = Arc::new(AtomicBool::new(false));
        let worker = Self::spawn_worker(
            48_000.0,
            2,
            ChannelLayout::Stereo,
            audio_rx,
            snap_tx,
            spec_tx,
            row_tx,
            vec_tx,
            cmd_rx,
            Arc::clone(&story),
            Arc::clone(&requested_channels),
            Arc::clone(&reset_requested),
            Arc::clone(&link_role),
            Arc::clone(&stop),
        );

        let hub = Arc::new(SharedHub {
            snapshot_rx: std::sync::Mutex::new(snap_rx),
            spectrum_rx: std::sync::Mutex::new(spec_rx),
            row_rx: std::sync::Mutex::new(row_rx),
            vec_rx: std::sync::Mutex::new(vec_rx),
            cmd_tx: std::sync::Mutex::new(cmd_tx),
            ui_state: std::sync::Mutex::new(UiState::default()),
            story,
            requested_channels,
            reset_requested,
            take_epoch,
            link_role,
            slave_mode,
            match_strength_pct,
            dropped_samples: AtomicU64::new(0),
        });
        register_hub(params as *const InsighParams as usize, Arc::clone(&hub));

        let mut offline_analyzer = Analyzer::new();
        offline_analyzer.prepare(48_000.0, 2, &AnalyzerConfig::default());

        Self {
            sample_rate: 48_000.0,
            channels: 2,
            layout: ChannelLayout::Stereo,
            was_playing: false,
            match_eq: MatchEq::new(),
            audio_tx,
            interleave_buf: vec![0.0; 4096 * 16],
            offline_analyzer,
            offline_snap_tx: off_snap_tx,
            offline_spec_buf: SpectrumFrame::default(),
            offline_row_tx: off_row_tx,
            offline_vec_buf: Vec::with_capacity(2048),
            stop_flag: stop,
            worker: Some(worker),
            hub,
        }
    }

    fn reset(state: &mut Self::DspState, _params: &Self::Params, config: &AudioConfig) {
        state.sample_rate = config.sample_rate;
        state.match_eq.prepare(config.sample_rate);
        state.offline_analyzer.reprepare(
            config.sample_rate,
            state.channels,
            state.layout,
        );
        if let Ok(mut cmd) = state.hub.cmd_tx.try_lock() {
            let _ = cmd.push(WorkerCmd::Prepare {
                sample_rate: config.sample_rate,
                channels: state.channels,
                layout: state.layout,
            });
        }
    }

    fn save_state(state: &Self::DspState) -> Vec<u8> {
        state
            .hub
            .ui_state
            .lock()
            .map(|s| s.to_bytes())
            .unwrap_or_default()
    }

    fn load_state(state: &mut Self::DspState, data: &[u8]) -> Result<(), StateLoadError> {
        if let Some(ui) = UiState::from_bytes(data) {
            if let Ok(mut slot) = state.hub.ui_state.lock() {
                *slot = ui;
            }
            if let Ok(mut tx) = state.hub.cmd_tx.try_lock() {
                let _ = tx.push(WorkerCmd::SetTransformMode(match ui.transform_mode {
                    1 => insigh_dsp::TransformMode::Cqt,
                    2 => insigh_dsp::TransformMode::Psd,
                    3 => insigh_dsp::TransformMode::Harmonic,
                    _ => insigh_dsp::TransformMode::Fft,
                }));
                let _ = tx.push(WorkerCmd::SetAnalysisMode(match ui.analysis_mode {
                    1 => insigh_dsp::AnalysisMode::Mid,
                    2 => insigh_dsp::AnalysisMode::Side,
                    3 => insigh_dsp::AnalysisMode::Peak,
                    _ => insigh_dsp::AnalysisMode::Mono,
                }));
                let fft_sz = match ui.fft_size {
                    0 => insigh_dsp::FftSize::N2048,
                    2 => insigh_dsp::FftSize::N8192,
                    3 => insigh_dsp::FftSize::N16384,
                    4 => insigh_dsp::FftSize::N32768,
                    _ => insigh_dsp::FftSize::N4096,
                };
                let win = match ui.window_kind {
                    1 => insigh_dsp::WindowKind::Hamming,
                    2 => insigh_dsp::WindowKind::BlackmanHarris,
                    3 => insigh_dsp::WindowKind::FlatTop,
                    _ => insigh_dsp::WindowKind::Hann,
                };
                let _ = tx.push(WorkerCmd::SetFftConfig(fft_sz, win));
                let _ = tx.push(WorkerCmd::SetFreqScale(if ui.freq_scale == 1 {
                    insigh_dsp::FreqScale::Linear
                } else {
                    insigh_dsp::FreqScale::Log
                }));
                let _ = tx.push(WorkerCmd::SetDecayRate(match ui.decay_rate {
                    0 => insigh_dsp::DecayRate::Fast,
                    2 => insigh_dsp::DecayRate::Slow,
                    3 => insigh_dsp::DecayRate::VerySlow,
                    _ => insigh_dsp::DecayRate::Medium,
                }));
                let _ = tx.push(WorkerCmd::SetLintProfile(LintProfile {
                    delivery: DeliveryProfile::from_u8(ui.delivery_profile),
                    reference: ReferenceProfile::from_u8(ui.reference_profile),
                }));
            }
            state.hub.link_role.store(ui.link_role, Ordering::Release);
            state.hub.slave_mode.store(ui.slave_mode, Ordering::Release);
            state
                .hub
                .match_strength_pct
                .store(ui.match_strength_pct, Ordering::Release);
        }
        Ok(())
    }

    fn latency(_state: &Self::DspState) -> u32 {
        0
    }

    fn tail(_state: &Self::DspState) -> u32 {
        0
    }

    fn process(
        state: &mut Self::DspState,
        _params: &Self::Params,
        buffer: &mut AudioBuffer<f32>,
        _events: &EventList,
        context: &mut ProcessContext,
    ) -> ProcessStatus {
        let num_frames = buffer.num_samples();
        let num_ch = buffer.num_input_channels().min(insigh_dsp::MAX_CHANNELS);
        if num_frames == 0 || num_ch == 0 {
            return ProcessStatus::Normal;
        }
        if num_ch != state.channels {
            state.channels = num_ch;
            state.layout = state.layout.reconcile(num_ch);
            state.hub.requested_channels.store(num_ch, Ordering::Release);
            state
                .offline_analyzer
                .reprepare(state.sample_rate, num_ch, state.layout);
        }

        // Reset entire playback stream buffer & LUFS-I on transport stop -> play transition (lock-free).
        let is_playing = context.transport.playing;
        if is_playing && !state.was_playing {
            state.hub.reset_requested.store(true, Ordering::Release);
            state.hub.take_epoch.fetch_add(1, Ordering::Release);
            state.offline_analyzer.reset_integrated();
        }
        state.was_playing = is_playing;

        // 1. Bit-exact passthrough (no-op when buffer is in-place).
        let out_ch = buffer.num_output_channels();
        let copy_ch = num_ch.min(out_ch);
        for c in 0..copy_ch {
            if !buffer.is_in_place(c) {
                let (inp, out) = buffer.io(c);
                out[..num_frames].copy_from_slice(&inp[..num_frames]);
            }
        }

        // 1b. Slave EQ Match mode: apply smooth zero-latency 6-band EQ tracking Main's tonal delta.
        let role = LinkRole::from_u8(state.hub.link_role.load(Ordering::Acquire));
        let smode = SlaveMode::from_u8(state.hub.slave_mode.load(Ordering::Acquire));
        if role == LinkRole::Slave && smode == SlaveMode::EqMatch {
            let (target_db, pulse) = global_link_bus().read_main_eq();
            let strength = if pulse > 0 {
                (state.hub.match_strength_pct.load(Ordering::Acquire) as f32 / 100.0).clamp(0.0, 1.0)
            } else {
                0.0
            };
            state.match_eq.update_targets(target_db, strength, num_frames);
            for c in 0..copy_ch {
                let (_, out) = buffer.io(c);
                state.match_eq.process_channel(c, &mut out[..num_frames]);
            }
        }

        // 2. Interleave into pre-allocated scratch buffer (no allocs).
        let needed = num_frames * num_ch;
        let max_frames = state.interleave_buf.len() / num_ch;
        let frames_to_tap = num_frames.min(max_frames);
        let tap_len = frames_to_tap * num_ch;
        for c in 0..num_ch {
            let inp = buffer.input(c);
            for f in 0..frames_to_tap {
                state.interleave_buf[f * num_ch + c] = inp[f];
            }
        }

        // 3. Offline render runs inline; realtime pushes into wait-free SPSC ring.
        if context.process_mode.is_offline() {
            let mut snap = AnalysisSnapshot::default();
            state.offline_vec_buf.clear();
            let mut row_cb = |r: &SpectrogramRow| {
                let _ = state.offline_row_tx.push(*r);
            };
            state.offline_analyzer.process(
                &state.interleave_buf[..tap_len],
                &mut Outputs {
                    snapshot: &mut snap,
                    spectrum: Some(&mut state.offline_spec_buf),
                    on_spectrogram_row: Some(&mut row_cb),
                    vectorscope: Some(&mut state.offline_vec_buf),
                    on_slot: None,
                    on_wave: None,
                },
            );
            state.offline_snap_tx.write(snap);
            let _ = needed;
        } else {
            let written = state.audio_tx.push_slice(&state.interleave_buf[..tap_len]);
            if written < tap_len {
                state
                    .hub
                    .dropped_samples
                    .fetch_add((tap_len - written) as u64, Ordering::Relaxed);
            }
        }

        ProcessStatus::Normal
    }

    fn editor(params: Arc<Self::Params>) -> Box<dyn Editor> {
        let key = Arc::as_ptr(&params) as usize;
        let hub = lookup_hub(key);
        #[cfg(target_os = "linux")]
        {
            Box::new(x11_editor::X11Editor::new(hub))
        }
        #[cfg(target_os = "windows")]
        {
            Box::new(win32_editor::Win32Editor::new(hub))
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            let _ = hub;
            Box::new(ui::NullEditor)
        }
    }
}

truce::plugin! {
    logic: Insigh,
    params: InsighParams,
}
