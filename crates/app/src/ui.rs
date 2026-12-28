//! Compact, flat, studio-grade Insight-style UI built on `insigh-gfx`.
//!
//! Features:
//! - Minimal hairline layout (no heavy card-in-card borders)
//! - Dominant primary view: Spline-smoothed Spectrum / 2D Spectrogram / Shaded 3D Mesh
//! - Scalable 3D mesh quality (Low / Med / High / Ultra) with full orbit/pan/zoom navigation
//! - Collapsed configuration popover (`[CFG]`) keeping the surface clutter-free

use crate::help::{HelpTopic, HelpTracker};
use crate::keymap::{Action, HudToast, draw_cheat_sheet, draw_keycap, resolve_key};
use crate::link::{LinkRole, SlaveMode};
use crate::story_ui::StoryViewState;
use crate::user_config::{self, UserPrefs};
use insigh_dsp::{
    AnalysisMode, AnalysisSnapshot, ChannelLayout, DecayRate, FftSize, FreqScale, LoudnessTarget,
    SpectrumFrame, SpectrogramRow, TransformMode, VecPoint, WindowKind,
};
use insigh_gfx::{
    App, Camera3D, Color, Draw, Gpu, HeightfieldId, MouseButton, Palette, Rect, RingTexFormat,
    RingTexId, Vec2,
};
use insigh_lint::{DeliveryProfile, LintProfile, ReferenceProfile};
use std::collections::VecDeque;
use truce::prelude::{Editor, PluginContext};

/// Active settings tab inside the collapsible CFG popover.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CfgTab {
    /// Delivery, Reference, Link/Slave EQ, Export.
    #[default]
    Lint,
    /// Transform mode, Mix, FFT, Window, Scale, Decay, Tone overlay.
    Spec,
    /// Color palette, smoothing, 3D mesh/wire/grid/gain, pause/reset.
    View,
}

/// Active spectral view tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewTab {
    /// Spline-smoothed log-frequency magnitude curve with peak hold.
    Spectrum,
    /// Scrolling bilinear-filtered 2D ring-texture spectrogram.
    Spectrogram2D,
    /// Combined spectrum + spectral stream (showcqt-style) sharing one aligned frequency axis.
    Both,
    /// Solid, directional-shaded, z-buffered 3D heightfield mesh.
    Spectrogram3D,
    /// Linear rolling timeline + 20-rule mastering sound linter + story narrative.
    Story,
}

/// Scalable 3D mesh quality presets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MeshQuality {
    /// 48 x 28 grid (lightest).
    Low,
    /// 96 x 56 grid.
    Med,
    /// 144 x 80 grid (default).
    #[default]
    High,
    /// 192 x 108 grid (finest detail).
    Ultra,
}

impl MeshQuality {
    /// Grid resolution `(x, z)`.
    #[inline]
    pub const fn resolution(self) -> (usize, usize) {
        match self {
            Self::Low => (48, 28),
            Self::Med => (96, 56),
            Self::High => (144, 80),
            Self::Ultra => (192, 108),
        }
    }

    /// Short display label.
    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Low => "LOW",
            Self::Med => "MED",
            Self::High => "HIGH",
            Self::Ultra => "ULTRA",
        }
    }

    /// Cycle to the next mesh quality level.
    #[inline]
    pub const fn next(self) -> Self {
        match self {
            Self::Low => Self::Med,
            Self::Med => Self::High,
            Self::High => Self::Ultra,
            Self::Ultra => Self::Low,
        }
    }

    /// Cycle to the previous mesh quality level.
    #[inline]
    pub const fn prev(self) -> Self {
        match self {
            Self::Low => Self::Ultra,
            Self::Med => Self::Low,
            Self::High => Self::Med,
            Self::Ultra => Self::High,
        }
    }
}

/// Chart visual smoothing level.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ChartSmooth {
    /// Direct linear bins.
    Fast,
    /// Light Catmull-Rom spline interpolation.
    Smooth,
    /// Extra-smooth multi-pass curve + spline interpolation (default).
    #[default]
    Silky,
}

impl ChartSmooth {
    /// Short display label.
    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Fast => "FAST",
            Self::Smooth => "SMOOTH",
            Self::Silky => "SILKY",
        }
    }

    /// Cycle to the next smoothing preset.
    #[inline]
    pub const fn next(self) -> Self {
        match self {
            Self::Fast => Self::Smooth,
            Self::Smooth => Self::Silky,
            Self::Silky => Self::Fast,
        }
    }

    /// Cycle to the previous smoothing preset.
    #[inline]
    pub const fn prev(self) -> Self {
        match self {
            Self::Fast => Self::Silky,
            Self::Smooth => Self::Fast,
            Self::Silky => Self::Smooth,
        }
    }
}

/// Complete analyzer UI view implementing [`insigh_gfx::App`].
pub struct AnalyzerView {
    /// Latest scalar/meter snapshot.
    pub snapshot: AnalysisSnapshot,
    /// Latest spectrum curve.
    pub spectrum: SpectrumFrame,
    /// Latest vectorscope point cloud.
    pub vectorscope: Vec<VecPoint>,
    /// Short-term loudness history for the scrolling sparkline.
    pub loudness_history: VecDeque<f32>,
    /// Pending spectrogram rows to push into the ring texture on the next frame.
    pub pending_rows: Vec<SpectrogramRow>,
    /// Active loudness target preset.
    pub target: LoudnessTarget,
    /// Active spectral tab.
    pub tab: ViewTab,
    /// 3D orbit/pan/zoom camera.
    pub camera: Camera3D,
    /// 3D mesh quality preset.
    pub mesh_quality: MeshQuality,
    /// Chart curve smoothing mode.
    pub chart_smooth: ChartSmooth,
    /// Frequency axis scale (Log or Linear).
    pub freq_scale: FreqScale,
    /// Pending frequency scale change to forward to the audio worker.
    pub pending_freq_scale: Option<FreqScale>,
    /// Spectrum falloff / peak-hold decay rate.
    pub decay_rate: DecayRate,
    /// Pending decay rate change to forward to the audio worker.
    pub pending_decay_rate: Option<DecayRate>,
    /// FFT window function.
    pub window_kind: WindowKind,
    /// FFT bin size.
    pub fft_size: FftSize,
    /// Pending FFT config `(size, window)` change to forward to the audio worker.
    pub pending_fft_config: Option<(FftSize, WindowKind)>,
    /// Spectral analysis downmix mode (Mono / Mid / Side / Peak).
    pub analysis_mode: AnalysisMode,
    /// Pending analysis mode change to forward to the audio worker.
    pub pending_analysis_mode: Option<AnalysisMode>,
    /// Fourier / spectral transform algorithm (`STFT` / `CQT` / `PSD` / `HARM`).
    pub transform_mode: TransformMode,
    /// Pending transform mode change to forward to the audio worker.
    pub pending_transform_mode: Option<TransformMode>,
    /// Active visualization color palette.
    pub palette: Palette,
    /// Drag-capture flags so 3D orbit/pan stay smooth even outside the plot bounds.
    orbiting_3d: bool,
    panning_3d: bool,
    /// Whether the collapsible configuration menu is open (defaults to `false`).
    pub config_open: bool,
    /// Session-only toggle for zero-delay Help Mode (`?` button in top bar).
    pub help_mode: bool,
    /// Session-only toggle for visible keycap badges on stage (`KEY` button in top bar).
    pub keycaps_open: bool,
    /// Session-only toggle for the built-in keyboard shortcut cheat sheet (`K`).
    pub cheat_sheet_open: bool,
    /// Transient HUD toast confirming a keyboard shortcut action.
    pub hud_toast: Option<HudToast>,
    /// Last persisted global user `VIEW` preferences (to detect changes without per-frame disk I/O).
    last_saved_prefs: UserPrefs,
    /// Last synced process-global `UserPrefs` revision counter.
    last_prefs_epoch: u64,
    /// Active tab inside the configuration popover (`LINT` / `SPEC` / `VIEW`).
    pub cfg_tab: CfgTab,
    /// Overlay tonal-balance reference curve & ±3 dB band directly inside `SPEC` / `BOTH`.
    pub show_tone_overlay: bool,
    /// Multi-instance link role (`SOLO` / `MAIN` / `SLAVE`).
    pub link_role: LinkRole,
    /// Slave operating mode (`EQ MATCH` / `PRE TAP`).
    pub slave_mode: SlaveMode,
    /// Slave EQ match strength percentage (`0, 25, 50, 75, 100`).
    pub match_strength_pct: u8,
    /// Pre-chain ghost spectrum received from a linked Slave instance (when in `MAIN` mode).
    pub slave_spectrum: Vec<f32>,
    /// Whether display updates are paused.
    pub paused: bool,
    /// User-selected UI scale percentage (`0` = Auto by window size & HiDPI, or `100`/`125`/`150`/`200`).
    pub ui_scale_pct: u8,
    /// Total dropped samples reported by the audio ring.
    pub dropped_samples: u64,
    /// STORY tab cached timeline, lint report, and view controls.
    pub story_view: StoryViewState,
    /// Pending lint profile change to forward to the worker.
    pub pending_lint_profile: Option<LintProfile>,
    /// Pending JSON report export request for the worker.
    pub pending_export: bool,
    /// Pending take reset request for the worker.
    pub pending_reset: bool,
    /// Ring texture handle for 2D/3D spectrogram.
    spec_tex: Option<RingTexId>,
    /// Heightfield mesh handle backed by `spec_tex`.
    spec_hf: Option<HeightfieldId>,
    /// Reusable smoothed bin buffer.
    smooth_bins: Vec<f32>,
    /// Reusable smoothed hold buffer.
    smooth_hold: Vec<f32>,
    /// Temporally smoothed UI display bins (chases `spectrum.bins` at 60 FPS with zero twitch).
    disp_bins: Vec<f32>,
    /// Temporally smoothed UI peak-hold bins.
    disp_hold: Vec<f32>,
    /// Temporally smoothed Slave pre-chain ghost bins.
    disp_slave: Vec<f32>,
    /// Slowly smoothed broadband midrange anchor (dB) for the tonal balance reference overlay.
    tone_anchor_db: f32,
    /// Scratch buffer for curve points.
    curve_pts: Vec<Vec2>,
    /// Scratch buffer for spline-upsampled points.
    spline_pts: Vec<Vec2>,
    /// Scratch buffer for spline-upsampled amplitudes matching `spline_pts`.
    spline_amps: Vec<f32>,
    /// Scratch buffer for hold polyline points.
    hold_pts: Vec<Vec2>,
    /// Scratch buffer for vectorscope `Vec2` points.
    vec_pts: Vec<Vec2>,
}

impl AnalyzerView {
    /// Create a new analyzer view with compact defaults and collapsed config menu.
    pub fn new() -> Self {
        let mut camera = Camera3D::default();
        camera.mesh_res = Some(MeshQuality::High.resolution());
        let mut view = Self {
            snapshot: AnalysisSnapshot::default(),
            spectrum: SpectrumFrame::default(),
            vectorscope: Vec::with_capacity(2048),
            loudness_history: VecDeque::with_capacity(200),
            pending_rows: Vec::new(),
            target: LoudnessTarget::Ebu23,
            tab: ViewTab::Story,
            camera,
            mesh_quality: MeshQuality::High,
            chart_smooth: ChartSmooth::Silky,
            freq_scale: FreqScale::Log,
            pending_freq_scale: None,
            decay_rate: DecayRate::Medium,
            pending_decay_rate: None,
            window_kind: WindowKind::Hann,
            fft_size: FftSize::N4096,
            pending_fft_config: None,
            analysis_mode: AnalysisMode::Mono,
            pending_analysis_mode: None,
            transform_mode: TransformMode::Fft,
            pending_transform_mode: None,
            palette: Palette::Inferno,
            orbiting_3d: false,
            panning_3d: false,
            config_open: false,
            help_mode: false,
            keycaps_open: false,
            cheat_sheet_open: false,
            hud_toast: None,
            last_saved_prefs: UserPrefs::default(),
            last_prefs_epoch: 0,
            cfg_tab: CfgTab::Lint,
            show_tone_overlay: true,
            link_role: LinkRole::Solo,
            slave_mode: SlaveMode::EqMatch,
            match_strength_pct: 50,
            slave_spectrum: Vec::new(),
            paused: false,
            ui_scale_pct: 0,
            dropped_samples: 0,
            story_view: StoryViewState::new(),
            pending_lint_profile: None,
            pending_export: false,
            pending_reset: false,
            spec_tex: None,
            spec_hf: None,
            smooth_bins: Vec::with_capacity(512),
            smooth_hold: Vec::with_capacity(512),
            disp_bins: Vec::with_capacity(512),
            disp_hold: Vec::with_capacity(512),
            disp_slave: Vec::with_capacity(512),
            tone_anchor_db: -36.0,
            curve_pts: Vec::with_capacity(512),
            spline_pts: Vec::with_capacity(1024),
            spline_amps: Vec::with_capacity(1024),
            hold_pts: Vec::with_capacity(512),
            vec_pts: Vec::with_capacity(2048),
        };
        let prefs = user_config::current_prefs();
        view.apply_user_prefs(prefs);
        view.last_prefs_epoch = user_config::prefs_epoch();
        view
    }

    /// Extract global `VIEW`-tab user preferences from this view.
    pub fn export_user_prefs(&self) -> UserPrefs {
        UserPrefs {
            ui_scale_pct: self.ui_scale_pct,
            palette: match self.palette {
                Palette::Inferno => 0,
                Palette::Cyan => 1,
                Palette::Viridis => 2,
                Palette::Plasma => 3,
                Palette::Mono => 4,
            },
            chart_smooth: match self.chart_smooth {
                ChartSmooth::Fast => 0,
                ChartSmooth::Smooth => 1,
                ChartSmooth::Silky => 2,
            },
            mesh_quality: match self.mesh_quality {
                MeshQuality::Low => 0,
                MeshQuality::Med => 1,
                MeshQuality::High => 2,
                MeshQuality::Ultra => 3,
            },
            show_wireframe: self.camera.show_wireframe,
            show_grid: self.camera.show_grid,
            height_scale: self.camera.height_scale,
        }
    }

    /// Apply global `VIEW`-tab user preferences onto this view.
    pub fn apply_user_prefs(&mut self, prefs: UserPrefs) {
        self.ui_scale_pct = if prefs.ui_scale_pct == 0 {
            0
        } else {
            prefs.ui_scale_pct.clamp(75, 250)
        };
        self.palette = match prefs.palette {
            1 => Palette::Cyan,
            2 => Palette::Viridis,
            3 => Palette::Plasma,
            4 => Palette::Mono,
            _ => Palette::Inferno,
        };
        self.camera.palette = self.palette;
        self.chart_smooth = match prefs.chart_smooth {
            0 => ChartSmooth::Fast,
            1 => ChartSmooth::Smooth,
            _ => ChartSmooth::Silky,
        };
        self.set_mesh_quality(match prefs.mesh_quality {
            0 => MeshQuality::Low,
            1 => MeshQuality::Med,
            3 => MeshQuality::Ultra,
            _ => MeshQuality::High,
        });
        self.camera.show_wireframe = prefs.show_wireframe;
        self.camera.show_grid = prefs.show_grid;
        if prefs.height_scale.is_finite() {
            self.camera.height_scale = prefs.height_scale.clamp(0.20, 1.20);
        }
        self.last_saved_prefs = self.export_user_prefs();
    }

    /// Persist `VIEW`-tab user preferences and broadcast to all in-process instances when changed.
    pub fn save_user_prefs_if_dirty(&mut self) {
        let cur = self.export_user_prefs();
        if cur != self.last_saved_prefs {
            self.last_saved_prefs = cur;
            user_config::publish_prefs(cur);
            self.last_prefs_epoch = user_config::prefs_epoch();
        }
    }

    /// Pull live `VIEW`-tab user preferences updated by another instance in this process.
    pub fn sync_global_prefs(&mut self) {
        let epoch = user_config::prefs_epoch();
        if epoch != self.last_prefs_epoch {
            self.last_prefs_epoch = epoch;
            let prefs = user_config::current_prefs();
            self.apply_user_prefs(prefs);
        }
    }

    /// Push a new snapshot and record short-term loudness into the history sparkline.
    pub fn update_snapshot(&mut self, snap: AnalysisSnapshot) {
        if self.paused {
            return;
        }
        self.snapshot = snap;
        let v = if snap.loudness.short_term_lufs.is_finite() {
            snap.loudness.short_term_lufs
        } else {
            -60.0
        };
        if self.loudness_history.len() >= 200 {
            self.loudness_history.pop_front();
        }
        self.loudness_history.push_back(v);
    }

    /// Reset integrated loudness history in the UI.
    pub fn clear_history(&mut self) {
        self.loudness_history.clear();
        self.disp_bins.clear();
        self.disp_hold.clear();
        self.disp_slave.clear();
        self.tone_anchor_db = -36.0;
    }

    /// Update UI-side temporal EMA + frequency-adaptive Gaussian smoothing for the spectrum curve.
    fn update_smooth_spectrum(&mut self) {
        let n = self.spectrum.bins.len();
        if n < 2 {
            return;
        }
        if self.disp_bins.len() != n {
            self.disp_bins.clear();
            self.disp_bins.extend_from_slice(&self.spectrum.bins);
        }
        if self.disp_hold.len() != self.spectrum.hold.len() {
            self.disp_hold.clear();
            self.disp_hold.extend_from_slice(&self.spectrum.hold);
        }

        if !self.paused {
            let (atk, rel, hold_a) = match self.chart_smooth {
                ChartSmooth::Fast => (0.72f32, 0.42f32, 0.55f32),
                ChartSmooth::Smooth => (0.38, 0.18, 0.30),
                ChartSmooth::Silky => (0.24, 0.11, 0.22),
            };
            for (d, &t) in self.disp_bins.iter_mut().zip(self.spectrum.bins.iter()) {
                let a = if t > *d { atk } else { rel };
                *d += (t - *d) * a;
            }
            for (d, &t) in self.disp_hold.iter_mut().zip(self.spectrum.hold.iter()) {
                let a = if t > *d { 0.55 } else { hold_a };
                *d += (t - *d) * a;
            }
            if !self.slave_spectrum.is_empty() {
                if self.disp_slave.len() != self.slave_spectrum.len() {
                    self.disp_slave.clear();
                    self.disp_slave.extend_from_slice(&self.slave_spectrum);
                } else {
                    for (d, &t) in self.disp_slave.iter_mut().zip(self.slave_spectrum.iter()) {
                        *d += (t - *d) * 0.18;
                    }
                }
            }
        }

        smooth_spectrum_adaptive(&self.disp_bins, &mut self.smooth_bins, self.chart_smooth);
        smooth_curve(
            &self.disp_hold,
            &mut self.smooth_hold,
            match self.chart_smooth {
                ChartSmooth::Fast => 0,
                ChartSmooth::Smooth => 2,
                ChartSmooth::Silky => 4,
            },
        );
    }

    /// Set the 3D mesh quality and sync camera resolution override.
    pub fn set_mesh_quality(&mut self, q: MeshQuality) {
        self.mesh_quality = q;
        self.camera.mesh_res = Some(q.resolution());
    }

    /// Reference logical window dimensions used by automatic dynamic UI scaling.
    pub const REF_LOGICAL_W: f32 = 920.0;
    /// Reference logical window height used by automatic dynamic UI scaling.
    pub const REF_LOGICAL_H: f32 = 520.0;

    /// Compute the effective UI scale factor from physical window dimensions and host HiDPI scale.
    ///
    /// - When `ui_scale_pct == 0` (`AUTO`), scales dynamically with both host HiDPI and window size
    ///   (`max(host_scale, min(phys_w / 920, phys_h / 520))`, clamped to `1.0..=4.0`) without
    ///   double-counting host DPI.
    /// - Otherwise applies `host_scale * (ui_scale_pct / 100.0)`.
    #[inline]
    pub fn effective_ui_scale(&self, phys_w: u32, phys_h: u32, host_scale: f32) -> f32 {
        let host = host_scale.clamp(0.5, 4.0);
        if self.ui_scale_pct == 0 {
            let win_scale = (phys_w as f32 / Self::REF_LOGICAL_W)
                .min(phys_h as f32 / Self::REF_LOGICAL_H);
            host.max(win_scale).clamp(1.0, 4.0)
        } else {
            (host * (self.ui_scale_pct.clamp(75, 250) as f32 / 100.0)).clamp(0.5, 4.0)
        }
    }

    /// Cycle `ui_scale_pct` forward (`+1`) or backward (`-1`) through `AUTO` and fixed presets.
    fn cycle_ui_scale(&mut self, dir: i8) {
        const PRESETS: [u8; 5] = [0, 100, 125, 150, 200];
        let idx = PRESETS
            .iter()
            .position(|&p| p == self.ui_scale_pct)
            .unwrap_or(0);
        let next = if dir >= 0 {
            (idx + 1) % PRESETS.len()
        } else {
            (idx + PRESETS.len() - 1) % PRESETS.len()
        };
        self.ui_scale_pct = PRESETS[next];
    }

    fn show_toast(&mut self, text: impl Into<String>, hint: &'static str) {
        self.hud_toast = Some(HudToast::new(text, hint));
    }

    /// Execute a resolved keyboard [`Action`], mirroring button clicks and emitting a HUD toast.
    pub fn handle_key_action(&mut self, action: Action) {
        match action {
            Action::TabStory => self.tab = ViewTab::Story,
            Action::TabSpec => self.tab = ViewTab::Spectrum,
            Action::Tab2D => self.tab = ViewTab::Spectrogram2D,
            Action::TabBoth => self.tab = ViewTab::Both,
            Action::Tab3D => self.tab = ViewTab::Spectrogram3D,
            Action::CycleTab { rev } => {
                self.tab = match (self.tab, rev) {
                    (ViewTab::Story, false) => ViewTab::Spectrum,
                    (ViewTab::Spectrum, false) => ViewTab::Spectrogram2D,
                    (ViewTab::Spectrogram2D, false) => ViewTab::Both,
                    (ViewTab::Both, false) => ViewTab::Spectrogram3D,
                    (ViewTab::Spectrogram3D, false) => ViewTab::Story,
                    (ViewTab::Story, true) => ViewTab::Spectrogram3D,
                    (ViewTab::Spectrum, true) => ViewTab::Story,
                    (ViewTab::Spectrogram2D, true) => ViewTab::Spectrum,
                    (ViewTab::Both, true) => ViewTab::Spectrogram2D,
                    (ViewTab::Spectrogram3D, true) => ViewTab::Both,
                };
            }
            Action::CycleCfgTab { rev } => {
                self.cfg_tab = match (self.cfg_tab, rev) {
                    (CfgTab::Lint, false) => CfgTab::Spec,
                    (CfgTab::Spec, false) => CfgTab::View,
                    (CfgTab::View, false) => CfgTab::Lint,
                    (CfgTab::Lint, true) => CfgTab::View,
                    (CfgTab::Spec, true) => CfgTab::Lint,
                    (CfgTab::View, true) => CfgTab::Spec,
                };
            }
            Action::CycleLinkRole { rev } => {
                self.link_role = if rev { self.link_role.prev() } else { self.link_role.next() };
                self.show_toast(format!("LINK: {}", self.link_role.label()), "L / S+L");
            }
            Action::ToggleHelp => {
                self.help_mode = !self.help_mode;
                self.show_toast(
                    if self.help_mode { "HELP MODE: ON" } else { "HELP MODE: OFF" },
                    "F1 / ?",
                );
            }
            Action::ToggleCfg => self.config_open = !self.config_open,
            Action::ToggleCheatSheet => self.cheat_sheet_open = !self.cheat_sheet_open,
            Action::DismissOverlay => {
                if self.cheat_sheet_open {
                    self.cheat_sheet_open = false;
                } else if self.config_open {
                    self.config_open = false;
                } else if self.help_mode {
                    self.help_mode = false;
                } else if self.keycaps_open {
                    self.keycaps_open = false;
                }
            }

            // STORY toolbar & drawer
            Action::StoryWin15s => {
                self.story_view.window = crate::story_ui::TimeWindow::Sec15;
                self.story_view.custom_window_s = None;
                self.story_view.pan_offset_s = 0.0;
                self.show_toast("WINDOW: 15S", "6");
            }
            Action::StoryWin30s => {
                self.story_view.window = crate::story_ui::TimeWindow::Sec30;
                self.story_view.custom_window_s = None;
                self.story_view.pan_offset_s = 0.0;
                self.show_toast("WINDOW: 30S", "7");
            }
            Action::StoryWin2m => {
                self.story_view.window = crate::story_ui::TimeWindow::Min2;
                self.story_view.custom_window_s = None;
                self.story_view.pan_offset_s = 0.0;
                self.show_toast("WINDOW: 2M", "8");
            }
            Action::StoryWinAll => {
                self.story_view.window = crate::story_ui::TimeWindow::All;
                self.story_view.custom_window_s = None;
                self.story_view.pan_offset_s = 0.0;
                self.show_toast("WINDOW: ALL", "9");
            }
            Action::ToggleStoryDrawer => {
                self.story_view.toggle_drawer_tab();
                self.show_toast(
                    if self.story_view.show_story { "DRAWER: STORY" } else { "DRAWER: FINDINGS" },
                    "N",
                );
            }
            Action::ToggleStoryCategory(idx) => {
                self.story_view.toggle_category(idx);
            }
            Action::StepFinding { rev } => {
                if let Some(msg) = self.story_view.step_finding(rev) {
                    self.show_toast(msg, "J / S+J");
                } else {
                    self.show_toast("NO FAIL/WARN FINDINGS", "J / S+J");
                }
            }
            Action::StoryPan { delta_s } => self.story_view.pan_by(delta_s),
            Action::StoryZoom { factor } => self.story_view.zoom_by(factor),
            Action::StoryJumpStart => self.story_view.jump_start(),
            Action::StoryJumpLive => self.story_view.jump_live(),
            Action::StoryScrollList { delta } => self.story_view.scroll_list(delta),

            // 3D Navigation
            Action::CamIso => {
                self.camera.preset_iso();
                self.show_toast("CAM: ISO", "6");
            }
            Action::CamTop => {
                self.camera.preset_top();
                self.show_toast("CAM: TOP", "7");
            }
            Action::CamFront => {
                self.camera.preset_front();
                self.show_toast("CAM: FRNT", "8");
            }
            Action::CamSide => {
                self.camera.preset_side();
                self.show_toast("CAM: SIDE", "9");
            }
            Action::Orbit3D { dyaw, dpitch } => {
                self.camera.yaw += dyaw;
                self.camera.pitch = (self.camera.pitch + dpitch).clamp(-1.52, 1.56);
            }
            Action::Pan3D { dx, dy } => {
                self.camera.pan_x = (self.camera.pan_x + dx).clamp(-6.0, 6.0);
                self.camera.pan_y = (self.camera.pan_y + dy).clamp(-6.0, 6.0);
            }
            Action::Zoom3D { factor } => {
                self.camera.distance = (self.camera.distance * factor).clamp(0.25, 12.0);
            }

            // Direct CFG & stage controls
            Action::CycleDelivery { rev } => {
                self.story_view.profile.delivery = if rev {
                    self.story_view.profile.delivery.prev()
                } else {
                    self.story_view.profile.delivery.next()
                };
                self.pending_lint_profile = Some(self.story_view.profile);
                self.show_toast(
                    format!("DLV: {}", self.story_view.profile.delivery.label()),
                    "D / S+D",
                );
            }
            Action::CycleReference { rev } => {
                self.story_view.profile.reference = if rev {
                    self.story_view.profile.reference.prev()
                } else {
                    self.story_view.profile.reference.next()
                };
                self.pending_lint_profile = Some(self.story_view.profile);
                self.show_toast(
                    format!("REF: {}", self.story_view.profile.reference.label()),
                    "T / S+T",
                );
            }
            Action::ExportJson => {
                self.pending_export = true;
                self.show_toast("EXPORTING JSON REPORT...", "E");
            }
            Action::ResetTake => {
                self.clear_history();
                self.pending_reset = true;
                self.show_toast("TAKE RESET", "R");
            }
            Action::ResetViewAndTake => {
                self.clear_history();
                self.pending_reset = true;
                self.camera.preset_iso();
                self.show_toast("RESET VIEW & TAKE", "S+R");
            }
            Action::ToggleSlaveMode => {
                self.slave_mode = self.slave_mode.toggle();
                self.show_toast(format!("SLAVE: {}", self.slave_mode.label()), "U");
            }
            Action::CycleMatchStrength { rev } => {
                self.match_strength_pct = if rev {
                    if self.match_strength_pct == 0 {
                        100
                    } else {
                        self.match_strength_pct.saturating_sub(25)
                    }
                } else {
                    (self.match_strength_pct + 25) % 125
                };
                self.show_toast(format!("MATCH: {}%", self.match_strength_pct), "I / S+I");
            }
            Action::CycleMeterTarget { rev } => {
                self.target = if rev { self.target.prev() } else { self.target.next() };
                self.show_toast(format!("METER TGT: {}", self.target.label()), "Y / S+Y");
            }
            Action::CycleTransformMode { rev } => {
                self.transform_mode = if rev {
                    self.transform_mode.prev()
                } else {
                    self.transform_mode.next()
                };
                self.pending_transform_mode = Some(self.transform_mode);
                self.show_toast(format!("MODE: {}", self.transform_mode.label()), "M / S+M");
            }
            Action::CycleAnalysisMode { rev } => {
                self.analysis_mode = if rev {
                    self.analysis_mode.prev()
                } else {
                    self.analysis_mode.next()
                };
                self.pending_analysis_mode = Some(self.analysis_mode);
                self.show_toast(format!("MIX: {}", self.analysis_mode.label()), "X / S+X");
            }
            Action::CycleFftSize { rev } => {
                self.fft_size = if rev { self.fft_size.prev() } else { self.fft_size.next() };
                self.pending_fft_config = Some((self.fft_size, self.window_kind));
                self.show_toast(format!("FFT: {}", self.fft_size.label()), "F / S+F");
            }
            Action::CycleWindowKind { rev } => {
                self.window_kind = if rev {
                    self.window_kind.prev()
                } else {
                    self.window_kind.next()
                };
                self.pending_fft_config = Some((self.fft_size, self.window_kind));
                self.show_toast(format!("WIN: {}", self.window_kind.label()), "W / S+W");
            }
            Action::ToggleFreqScale => {
                self.freq_scale = self.freq_scale.toggle();
                self.pending_freq_scale = Some(self.freq_scale);
                self.show_toast(format!("SCALE: {}", self.freq_scale.label()), "S");
            }
            Action::CycleDecayRate { rev } => {
                self.decay_rate = if rev {
                    self.decay_rate.prev()
                } else {
                    self.decay_rate.next()
                };
                self.pending_decay_rate = Some(self.decay_rate);
                self.show_toast(format!("DECAY: {}", self.decay_rate.label()), "A / S+A");
            }
            Action::ToggleToneOverlay => {
                self.show_tone_overlay = !self.show_tone_overlay;
                self.show_toast(
                    if self.show_tone_overlay { "TONE OVERLAY: ON" } else { "TONE OVERLAY: OFF" },
                    "O",
                );
            }
            Action::CycleUiScale { rev } => {
                self.cycle_ui_scale(if rev { -1 } else { 1 });
                let lbl = if self.ui_scale_pct == 0 {
                    "UI SCALE: AUTO".to_owned()
                } else {
                    format!("UI SCALE: {}%", self.ui_scale_pct)
                };
                self.show_toast(lbl, "Z / S+Z");
            }
            Action::CyclePalette { rev } => {
                self.palette = if rev { self.palette.prev() } else { self.palette.next() };
                self.camera.palette = self.palette;
                self.show_toast(format!("COLOR: {}", self.palette.label()), "G / S+G");
            }
            Action::CycleChartSmooth { rev } => {
                self.chart_smooth = if rev {
                    self.chart_smooth.prev()
                } else {
                    self.chart_smooth.next()
                };
                self.show_toast(format!("SMOOTH: {}", self.chart_smooth.label()), "H / S+H");
            }
            Action::CycleMeshQuality { rev } => {
                let q = if rev {
                    self.mesh_quality.prev()
                } else {
                    self.mesh_quality.next()
                };
                self.set_mesh_quality(q);
                self.show_toast(format!("3D MESH: {}", q.label()), "Q / S+Q");
            }
            Action::ToggleWireframe => {
                self.camera.show_wireframe = !self.camera.show_wireframe;
                self.show_toast(
                    if self.camera.show_wireframe { "WIRE: ON" } else { "WIRE: OFF" },
                    "V",
                );
            }
            Action::ToggleGrid => {
                self.camera.show_grid = !self.camera.show_grid;
                self.show_toast(
                    if self.camera.show_grid { "GRID: ON" } else { "GRID: OFF" },
                    "B",
                );
            }
            Action::Adjust3DGain { delta } => {
                self.camera.height_scale = (self.camera.height_scale + delta).clamp(0.20, 1.20);
                self.show_toast(
                    format!("3D GAIN: {:.2}x", self.camera.height_scale),
                    "[ / ]",
                );
            }
            Action::TogglePause => {
                self.paused = !self.paused;
                self.show_toast(
                    if self.paused { "PAUSED" } else { "RESUMED" },
                    "P",
                );
            }
        }
    }

    /// Snapshot current GUI & analysis preferences into a serializable [`crate::UiState`].
    pub fn export_state(&self) -> crate::UiState {
        let mut flags = 0u8;
        if self.camera.show_wireframe {
            flags |= 1 << 0;
        }
        if self.camera.show_grid {
            flags |= 1 << 1;
        }
        if self.paused {
            flags |= 1 << 2;
        }
        if self.show_tone_overlay {
            flags |= 1 << 3;
        }
        crate::UiState {
            tab: match self.tab {
                ViewTab::Spectrum => 0,
                ViewTab::Spectrogram2D => 1,
                ViewTab::Both => 2,
                ViewTab::Spectrogram3D => 3,
                ViewTab::Story => 4,
            },
            transform_mode: match self.transform_mode {
                TransformMode::Fft => 0,
                TransformMode::Cqt => 1,
                TransformMode::Psd => 2,
                TransformMode::Harmonic => 3,
            },
            analysis_mode: match self.analysis_mode {
                AnalysisMode::Mono => 0,
                AnalysisMode::Mid => 1,
                AnalysisMode::Side => 2,
                AnalysisMode::Peak => 3,
            },
            window_kind: match self.window_kind {
                WindowKind::Hann => 0,
                WindowKind::Hamming => 1,
                WindowKind::BlackmanHarris => 2,
                WindowKind::FlatTop => 3,
            },
            fft_size: match self.fft_size {
                FftSize::N2048 => 0,
                FftSize::N4096 => 1,
                FftSize::N8192 => 2,
                FftSize::N16384 => 3,
                FftSize::N32768 => 4,
            },
            freq_scale: match self.freq_scale {
                FreqScale::Log => 0,
                FreqScale::Linear => 1,
            },
            decay_rate: match self.decay_rate {
                DecayRate::Fast => 0,
                DecayRate::Medium => 1,
                DecayRate::Slow => 2,
                DecayRate::VerySlow => 3,
            },
            palette: match self.palette {
                Palette::Inferno => 0,
                Palette::Cyan => 1,
                Palette::Viridis => 2,
                Palette::Plasma => 3,
                Palette::Mono => 4,
            },
            target: match self.target {
                LoudnessTarget::Ebu23 => 0,
                LoudnessTarget::Streaming14 => 1,
                LoudnessTarget::Atsc24 => 2,
            },
            chart_smooth: match self.chart_smooth {
                ChartSmooth::Fast => 0,
                ChartSmooth::Smooth => 1,
                ChartSmooth::Silky => 2,
            },
            mesh_quality: match self.mesh_quality {
                MeshQuality::Low => 0,
                MeshQuality::Med => 1,
                MeshQuality::High => 2,
                MeshQuality::Ultra => 3,
            },
            flags,
            yaw: self.camera.yaw,
            pitch: self.camera.pitch,
            distance: self.camera.distance,
            height_scale: self.camera.height_scale,
            delivery_profile: self.story_view.profile.delivery.to_u8(),
            reference_profile: self.story_view.profile.reference.to_u8(),
            link_role: self.link_role.to_u8(),
            slave_mode: self.slave_mode.to_u8(),
            match_strength_pct: self.match_strength_pct,
            ui_scale_pct: self.ui_scale_pct,
        }
    }

    /// Restore GUI & analysis preferences from a saved [`crate::UiState`].
    pub fn apply_state(&mut self, st: crate::UiState) {
        self.tab = match st.tab {
            0 => ViewTab::Spectrum,
            1 => ViewTab::Spectrogram2D,
            2 => ViewTab::Both,
            3 => ViewTab::Spectrogram3D,
            4 => ViewTab::Story,
            _ => ViewTab::Story,
        };
        self.story_view.profile = LintProfile {
            delivery: DeliveryProfile::from_u8(st.delivery_profile),
            reference: ReferenceProfile::from_u8(st.reference_profile),
        };
        self.link_role = LinkRole::from_u8(st.link_role);
        self.slave_mode = SlaveMode::from_u8(st.slave_mode);
        self.match_strength_pct = st.match_strength_pct.min(100);
        self.show_tone_overlay = (st.flags & (1 << 3)) != 0 || st.flags == 0b010 || st.flags == 0b011;
        self.transform_mode = match st.transform_mode {
            1 => TransformMode::Cqt,
            2 => TransformMode::Psd,
            3 => TransformMode::Harmonic,
            _ => TransformMode::Fft,
        };
        self.analysis_mode = match st.analysis_mode {
            1 => AnalysisMode::Mid,
            2 => AnalysisMode::Side,
            3 => AnalysisMode::Peak,
            _ => AnalysisMode::Mono,
        };
        self.window_kind = match st.window_kind {
            1 => WindowKind::Hamming,
            2 => WindowKind::BlackmanHarris,
            3 => WindowKind::FlatTop,
            _ => WindowKind::Hann,
        };
        self.fft_size = match st.fft_size {
            0 => FftSize::N2048,
            2 => FftSize::N8192,
            3 => FftSize::N16384,
            4 => FftSize::N32768,
            _ => FftSize::N4096,
        };
        self.freq_scale = if st.freq_scale == 1 {
            FreqScale::Linear
        } else {
            FreqScale::Log
        };
        self.decay_rate = match st.decay_rate {
            0 => DecayRate::Fast,
            2 => DecayRate::Slow,
            3 => DecayRate::VerySlow,
            _ => DecayRate::Medium,
        };
        self.palette = match st.palette {
            1 => Palette::Cyan,
            2 => Palette::Viridis,
            3 => Palette::Plasma,
            4 => Palette::Mono,
            _ => Palette::Inferno,
        };
        self.target = match st.target {
            1 => LoudnessTarget::Streaming14,
            2 => LoudnessTarget::Atsc24,
            _ => LoudnessTarget::Ebu23,
        };
        self.chart_smooth = match st.chart_smooth {
            0 => ChartSmooth::Fast,
            1 => ChartSmooth::Smooth,
            _ => ChartSmooth::Silky,
        };
        self.set_mesh_quality(match st.mesh_quality {
            0 => MeshQuality::Low,
            1 => MeshQuality::Med,
            3 => MeshQuality::Ultra,
            _ => MeshQuality::High,
        });
        self.camera.palette = self.palette;
        self.camera.show_wireframe = (st.flags & (1 << 0)) != 0;
        self.camera.show_grid = (st.flags & (1 << 1)) != 0;
        self.paused = (st.flags & (1 << 2)) != 0;
        if st.yaw.is_finite() {
            self.camera.yaw = st.yaw;
        }
        if st.pitch.is_finite() {
            self.camera.pitch = st.pitch.clamp(-1.52, 1.56);
        }
        if st.distance.is_finite() {
            self.camera.distance = st.distance.clamp(0.25, 12.0);
        }
        if st.height_scale.is_finite() {
            self.camera.height_scale = st.height_scale.clamp(0.20, 1.20);
        }
        self.ui_scale_pct = if st.ui_scale_pct == 0 {
            0
        } else {
            st.ui_scale_pct.clamp(75, 250)
        };
    }
}

impl Default for AnalyzerView {
    fn default() -> Self {
        Self::new()
    }
}

fn fmt_db(v: f32) -> String {
    if !v.is_finite() || v <= -120.0 {
        "-inf".to_owned()
    } else {
        format!("{v:+5.1}")
    }
}

fn db_to_norm(db: f32, floor: f32, ceil: f32) -> f32 {
    if !db.is_finite() {
        return 0.0;
    }
    ((db - floor) / (ceil - floor)).clamp(0.0, 1.0)
}

fn freq_to_norm(freq: f32, min_f: f32, max_f: f32, scale: FreqScale) -> f32 {
    match scale {
        FreqScale::Log => {
            let lmin = min_f.ln();
            let lmax = max_f.ln();
            ((freq.max(min_f).ln() - lmin) / (lmax - lmin).max(1e-4)).clamp(0.0, 1.0)
        }
        FreqScale::Linear => ((freq - min_f) / (max_f - min_f).max(1.0)).clamp(0.0, 1.0),
    }
}

fn norm_to_freq(u: f32, min_f: f32, max_f: f32, scale: FreqScale) -> f32 {
    let t = u.clamp(0.0, 1.0);
    match scale {
        FreqScale::Log => (min_f.ln() + t * (max_f.ln() - min_f.ln())).exp(),
        FreqScale::Linear => min_f + t * (max_f - min_f),
    }
}

fn freq_to_note(freq: f32) -> String {
    if !freq.is_finite() || freq < 16.0 {
        return String::new();
    }
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let midi = 69.0 + 12.0 * (freq / 440.0).log2();
    let nearest = midi.round() as i32;
    let cents = ((midi - nearest as f32) * 100.0).round() as i32;
    let note_idx = nearest.rem_euclid(12) as usize;
    let octave = nearest.div_euclid(12) - 1;
    format!("{}{} {:+03}c", NAMES[note_idx], octave, cents)
}

fn freq_ticks(scale: FreqScale, min_f: f32, max_f: f32) -> Vec<(f32, &'static str)> {
    let raw: &[(f32, &str)] = match scale {
        FreqScale::Log => &[
            (20.0, "20"),
            (50.0, "50"),
            (100.0, "100"),
            (200.0, "200"),
            (500.0, "500"),
            (1000.0, "1K"),
            (2000.0, "2K"),
            (5000.0, "5K"),
            (10_000.0, "10K"),
            (20_000.0, "20K"),
        ],
        FreqScale::Linear => &[
            (20.0, "0"),
            (4000.0, "4K"),
            (8000.0, "8K"),
            (12_000.0, "12K"),
            (16_000.0, "16K"),
            (20_000.0, "20K"),
        ],
    };
    raw.iter()
        .filter(|(f, _)| *f <= max_f * 1.01)
        .map(|(f, lbl)| (freq_to_norm(*f, min_f, max_f, scale), *lbl))
        .collect()
}

/// Apply Gaussian-like 3-tap visual smoothing passes to a curve.
fn smooth_curve(src: &[f32], dst: &mut Vec<f32>, passes: usize) {
    dst.clear();
    dst.extend_from_slice(src);
    if src.len() < 4 || passes == 0 {
        return;
    }
    let mut tmp = vec![0.0f32; dst.len()];
    for _ in 0..passes {
        tmp[0] = dst[0];
        let last = dst.len() - 1;
        tmp[last] = dst[last];
        for i in 1..last {
            tmp[i] = 0.22 * dst[i - 1] + 0.56 * dst[i] + 0.22 * dst[i + 1];
        }
        dst.copy_from_slice(&tmp);
    }
}

/// Frequency-adaptive Gaussian smoothing across log-spaced spectrum bins:
/// keeps low-end fundamentals sharp while gently smoothing upper-mid/high comb-tooth jitter
/// (Pro-Q / SPAN style fractional-octave look).
fn smooth_spectrum_adaptive(src: &[f32], dst: &mut Vec<f32>, mode: ChartSmooth) {
    dst.clear();
    let n = src.len();
    if n < 4 || mode == ChartSmooth::Fast {
        dst.extend_from_slice(src);
        return;
    }
    let (base_sigma, hi_sigma) = match mode {
        ChartSmooth::Fast => return,
        ChartSmooth::Smooth => (1.1f32, 3.2f32),
        ChartSmooth::Silky => (1.8f32, 5.2f32),
    };
    dst.resize(n, 0.0);
    let inv_n = 1.0 / (n - 1) as f32;
    for i in 0..n {
        let u = i as f32 * inv_n;
        // Narrower kernel in bass (u < 0.25), wider fractional-octave kernel in mids/highs
        let sigma = base_sigma + (hi_sigma - base_sigma) * u.powf(0.8);
        let rad = (sigma * 2.2).ceil().clamp(1.0, 14.0) as isize;
        let inv_2var = 0.5 / (sigma * sigma);
        let lo = (i as isize - rad).max(0) as usize;
        let hi = (i as isize + rad).min((n - 1) as isize) as usize;
        let mut sum = 0.0f32;
        let mut wsum = 0.0f32;
        for j in lo..=hi {
            let d = (j as f32) - (i as f32);
            let w = (-d * d * inv_2var).exp();
            sum += src[j] * w;
            wsum += w;
        }
        dst[i] = if wsum > 0.0 { sum / wsum } else { src[i] };
    }
}

/// Upsample a polyline using Catmull-Rom cubic interpolation for extra-smooth charts.
fn catmull_rom_upsample(src: &[Vec2], dst: &mut Vec<Vec2>, subdivisions: usize, min_y: f32, max_y: f32) {
    dst.clear();
    let n = src.len();
    if n < 2 || subdivisions <= 1 {
        dst.extend_from_slice(src);
        return;
    }
    for i in 0..(n - 1) {
        let p0 = src[i.saturating_sub(1)];
        let p1 = src[i];
        let p2 = src[i + 1];
        let p3 = src[(i + 2).min(n - 1)];
        for s in 0..subdivisions {
            let t = s as f32 / subdivisions as f32;
            let t2 = t * t;
            let t3 = t2 * t;
            let x = 0.5
                * ((2.0 * p1.x)
                    + (-p0.x + p2.x) * t
                    + (2.0 * p0.x - 5.0 * p1.x + 4.0 * p2.x - p3.x) * t2
                    + (-p0.x + 3.0 * p1.x - 3.0 * p2.x + p3.x) * t3);
            let y = 0.5
                * ((2.0 * p1.y)
                    + (-p0.y + p2.y) * t
                    + (2.0 * p0.y - 5.0 * p1.y + 4.0 * p2.y - p3.y) * t2
                    + (-p0.y + 3.0 * p1.y - 3.0 * p2.y + p3.y) * t3);
            dst.push(Vec2::new(x, y.clamp(min_y, max_y)));
        }
    }
    dst.push(src[n - 1]);
}

impl App for AnalyzerView {
    fn init(&mut self, gpu: &mut Gpu) {
        let tex = gpu.ring_texture(1024, 160, RingTexFormat::R16Unorm);
        let (gx, gz) = self.mesh_quality.resolution();
        let hf = gpu.heightfield(tex, gx, gz);
        self.spec_tex = Some(tex);
        self.spec_hf = Some(hf);
    }

    fn frame(&mut self, d: &mut Draw) {
        // Pull live VIEW-tab preferences updated by any other Insigh instance (single atomic load).
        self.sync_global_prefs();

        // Process edge-triggered keyboard shortcuts (Space is never bound; forwarded to DAW).
        if !d.input.keys_pressed.is_empty() {
            let pressed: Vec<_> = d.input.keys_pressed.drain(..).collect();
            for (key, mods) in pressed {
                if let Some(action) = resolve_key(
                    key,
                    mods,
                    self.tab,
                    self.config_open,
                    self.cheat_sheet_open,
                ) {
                    self.handle_key_action(action);
                }
            }
        }
        if let Some(toast) = &mut self.hud_toast {
            if !toast.tick() {
                self.hud_toast = None;
            }
        }

        if let Some(tex) = self.spec_tex {
            for row in self.pending_rows.drain(..) {
                d.push_ring_row(tex, &row.data);
            }
        }

        let w = d.width;
        let h = d.height;
        let theme = self.palette.theme();
        d.theme = theme;
        let hairline = theme.hairline;
        let bar_bg = theme.bar_bg;

        d.clear_background(theme.bg);

        // --- Slim unified top bar (30 px, generous button vpadding) ---
        let top_h = 30.0;
        d.draw_rectangle_rec(Rect::new(0.0, 0.0, w, top_h), bar_bg);
        d.draw_line_ex(Vec2::new(0.0, top_h), Vec2::new(w, top_h), 1.0, hairline);

        d.draw_text("INSIGH", 10.0, 11.0, 8.0, theme.accent);

        // Inline view tabs directly in the top bar: STORY (primary) | SPEC | 2D | BOTH | 3D
        let tab_y = 4.0;
        let tab_h = 22.0;
        let t_story = Rect::new(62.0, tab_y, 56.0, tab_h);
        let t_spec = Rect::new(122.0, tab_y, 50.0, tab_h);
        let t_2d = Rect::new(176.0, tab_y, 36.0, tab_h);
        let t_both = Rect::new(216.0, tab_y, 50.0, tab_h);
        let t_3d = Rect::new(270.0, tab_y, 36.0, tab_h);
        if d.tab(t_story, "STORY", self.tab == ViewTab::Story) {
            self.tab = ViewTab::Story;
        }
        if d.tab(t_spec, "SPEC", self.tab == ViewTab::Spectrum) {
            self.tab = ViewTab::Spectrum;
        }
        if d.tab(t_2d, "2D", self.tab == ViewTab::Spectrogram2D) {
            self.tab = ViewTab::Spectrogram2D;
        }
        if d.tab(t_both, "BOTH", self.tab == ViewTab::Both) {
            self.tab = ViewTab::Both;
        }
        if d.tab(t_3d, "3D", self.tab == ViewTab::Spectrogram3D) {
            self.tab = ViewTab::Spectrogram3D;
        }

        let show_keycaps = self.keycaps_open || d.input.is_alt_down();

        // Link role quick badge + status info + KEY toggle + Help (?) toggle + collapsed config toggle on the right
        let cfg_btn = Rect::new(w - 54.0, tab_y, 46.0, tab_h);
        let help_btn = Rect::new(cfg_btn.x - 24.0, tab_y, 20.0, tab_h);
        if d.tab(help_btn, "?", self.help_mode) {
            self.help_mode = !self.help_mode;
        }
        let key_btn = Rect::new(help_btn.x - 24.0, tab_y, 20.0, tab_h);
        let key_hovered = key_btn.contains(d.mouse());
        if d.tab(key_btn, "#", show_keycaps) {
            self.keycaps_open = !self.keycaps_open;
        } else if key_hovered && d.input.right_pressed {
            self.cheat_sheet_open = !self.cheat_sheet_open;
        }
        let mut help = HelpTracker::new(self.help_mode, d.mouse());

        // Top-bar wiki registrations (clicking ? immediately displays HelpToggle on this same frame!)
        help.topic(Rect::new(4.0, 2.0, 54.0, 22.0), HelpTopic::BrandLogo, Color::CYAN);
        help.topic(t_story, HelpTopic::TabStory, Color::CYAN);
        help.topic(t_spec, HelpTopic::TabSpec, Color::CYAN);
        help.topic(t_2d, HelpTopic::Tab2D, Color::CYAN);
        help.topic(t_both, HelpTopic::TabBoth, Color::CYAN);
        help.topic(t_3d, HelpTopic::Tab3D, Color::CYAN);
        help.topic(key_btn, HelpTopic::KeyToggle, Color::AMBER);
        help.topic(help_btn, HelpTopic::HelpToggle, Color::AMBER);

        let link_lbl = match self.link_role {
            LinkRole::Solo => "SOLO".to_owned(),
            LinkRole::Main => "MAIN".to_owned(),
            LinkRole::Slave => match self.slave_mode {
                SlaveMode::EqMatch => format!("SLV EQ {}%", self.match_strength_pct),
                SlaveMode::Tap => "SLV TAP".to_owned(),
            },
        };
        // Fixed width sized for the longest possible label ("SLV EQ 100%") so the bar never jitters.
        let link_w = 11.0 * 6.0 + 12.0;
        let link_btn = Rect::new(key_btn.x - link_w - 6.0, tab_y, link_w, tab_h);
        match d.cycle_button(link_btn, &link_lbl) {
            1 => self.link_role = self.link_role.next(),
            -1 => self.link_role = self.link_role.prev(),
            _ => {}
        }
        if self.link_role != LinkRole::Solo {
            let rim = if self.link_role == LinkRole::Main {
                Color::CYAN
            } else {
                Color::AMBER
            };
            d.draw_rectangle_lines(link_btn, 1.0, rim);
        }
        help.topic_live(
            link_btn,
            HelpTopic::LinkBadge,
            Some(link_lbl.clone()),
            None,
            if self.link_role == LinkRole::Slave { Color::AMBER } else { Color::CYAN },
        );

        let status = format!(
            "{} {}CH {}K",
            self.snapshot.layout.label(),
            self.snapshot.channels,
            (self.snapshot.sample_rate / 1000.0).round() as u32
        );
        let status_x = link_btn.x - (status.len() as f32 * 6.0) - 10.0;
        if status_x > t_3d.x + t_3d.w + 8.0 {
            d.draw_text(&status, status_x, 9.0, 8.0, Color::MUTED);
            help.topic_live(
                Rect::new(status_x - 3.0, tab_y, status.len() as f32 * 6.0 + 6.0, tab_h),
                HelpTopic::StreamStatus,
                Some(status.clone()),
                None,
                Color::CYAN,
            );
        }
        if d.tab(cfg_btn, if self.config_open { "CFG-" } else { "CFG+" }, self.config_open) {
            self.config_open = !self.config_open;
        }
        help.topic(cfg_btn, HelpTopic::CfgToggle, self.palette.accent());

        // Subtle 1px focus accent line across top edge when Insigh owns keyboard focus.
        if d.input.window_focused {
            d.draw_line_ex(
                Vec2::new(0.0, 0.5),
                Vec2::new(w, 0.5),
                1.0,
                self.palette.accent().with_alpha(190),
            );
        }

        if show_keycaps {
            draw_keycap(d, t_story, "1", Color::CYAN);
            draw_keycap(d, t_spec, "2", Color::CYAN);
            draw_keycap(d, t_2d, "3", Color::CYAN);
            draw_keycap(d, t_both, "4", Color::CYAN);
            draw_keycap(d, t_3d, "5", Color::CYAN);
            draw_keycap(d, link_btn, "L", Color::AMBER);
            draw_keycap(d, key_btn, "K", Color::AMBER);
            draw_keycap(d, help_btn, "?", Color::AMBER);
            draw_keycap(d, cfg_btn, "C", self.palette.accent());
        }

        // --- Edge-to-edge split: dominant plot area | slim right rail ---
        let body_y = top_h + 1.0;
        let body_h = (h - body_y).max(160.0);
        let rail_w = 224.0f32.min(w * 0.28);
        let main_w = (w - rail_w - 1.0).max(320.0);

        // Vertical hairline divider
        d.draw_line_ex(Vec2::new(main_w, body_y), Vec2::new(main_w, h), 1.0, hairline);

        let plot = Rect::new(0.0, body_y, main_w, body_h);

        // --- Primary View ---
        let min_f = self.spectrum.min_freq.max(20.0);
        let max_f = self.spectrum.max_freq.max(1000.0);
        let ticks = freq_ticks(self.freq_scale, min_f, max_f);

        match self.tab {
            ViewTab::Spectrum => {
                // Horizontal dB grid + labels
                for (i, db_lbl) in ["0", "-24", "-48", "-72", "-96"].iter().enumerate() {
                    let frac = i as f32 / 4.0;
                    let gy = plot.y + 8.0 + (plot.h - 24.0) * frac;
                    d.draw_line_ex(
                        Vec2::new(plot.x, gy),
                        Vec2::new(plot.x + plot.w, gy),
                        1.0,
                        Color::rgb(22, 25, 32),
                    );
                    d.draw_text(db_lbl, plot.x + 4.0, gy - 9.0, 8.0, Color::rgba(130, 140, 158, 170));
                }
                // Vertical frequency grid aligned with LOG/LIN ticks
                for (u, lbl) in &ticks {
                    let gx = plot.x + u * plot.w;
                    d.draw_line_ex(
                        Vec2::new(gx, plot.y),
                        Vec2::new(gx, plot.y + plot.h - 14.0),
                        1.0,
                        Color::rgb(22, 25, 32),
                    );
                    let tx = (gx - lbl.len() as f32 * 3.0).clamp(plot.x + 2.0, plot.x + plot.w - lbl.len() as f32 * 6.0 - 2.0);
                    d.draw_text(lbl, tx, plot.y + plot.h - 11.0, 8.0, Color::MUTED);
                }
                if self.spectrum.bins.len() >= 2 {
                    self.update_smooth_spectrum();
                    let subdiv = match self.chart_smooth {
                        ChartSmooth::Fast => 1,
                        ChartSmooth::Smooth => 2,
                        ChartSmooth::Silky => 3,
                    };

                    self.curve_pts.clear();
                    self.hold_pts.clear();
                    let n = (self.smooth_bins.len() - 1) as f32;
                    let plot_inner_h = (plot.h - 24.0).max(40.0);
                    for (i, (&mag, &hold)) in self
                        .smooth_bins
                        .iter()
                        .zip(self.smooth_hold.iter())
                        .enumerate()
                    {
                        let x = plot.x + (i as f32 / n) * plot.w;
                        let y = plot.y + 8.0 + plot_inner_h * (1.0 - mag.clamp(0.0, 1.0));
                        let yh = plot.y + 8.0 + plot_inner_h * (1.0 - hold.clamp(0.0, 1.0));
                        self.curve_pts.push(Vec2::new(x, y));
                        self.hold_pts.push(Vec2::new(x, yh));
                    }

                    catmull_rom_upsample(
                        &self.curve_pts,
                        &mut self.spline_pts,
                        subdiv,
                        plot.y + 2.0,
                        plot.y + 8.0 + plot_inner_h,
                    );
                    self.spline_amps.clear();
                    for p in &self.spline_pts {
                        let amp = (1.0 - (p.y - (plot.y + 8.0)) / plot_inner_h).clamp(0.0, 1.0);
                        self.spline_amps.push(amp);
                    }
                    d.draw_palette_curve(
                        &self.spline_pts,
                        &self.spline_amps,
                        plot.y + 8.0 + plot_inner_h,
                        self.palette,
                    );
                    d.draw_line_strip(&self.hold_pts, 1.0, Color::rgba(245, 190, 65, 155));

                    // Tonal Balance Reference Curve + ±3 dB target band overlay directly inside SPEC
                    if self.show_tone_overlay {
                        let ref_prof = self.story_view.profile.reference;
                        let tilt = ref_prof.target_tilt_db_per_oct();
                        // Calm broadband midrange anchor (200 Hz .. 4 kHz) with slow ~1.5 s EMA
                        // so the reference corridor floats steadily instead of bouncing on transients.
                        let u_lo = freq_to_norm(200.0, min_f, max_f, self.freq_scale);
                        let u_hi = freq_to_norm(4000.0, min_f, max_f, self.freq_scale);
                        let i_lo = ((u_lo * n).floor() as usize).min(self.smooth_bins.len() - 1);
                        let i_hi = ((u_hi * n).ceil() as usize).clamp(i_lo, self.smooth_bins.len() - 1);
                        let mut mid_sum = 0.0f32;
                        for &v in &self.smooth_bins[i_lo..=i_hi] {
                            mid_sum += v;
                        }
                        let mid_avg = mid_sum / (i_hi - i_lo + 1) as f32;
                        let target_anchor = (-96.0 + mid_avg * 96.0).clamp(-64.0, -14.0);
                        if !self.paused && mid_avg > 0.05 {
                            self.tone_anchor_db += (target_anchor - self.tone_anchor_db) * 0.04;
                        }
                        let anchor_db = self.tone_anchor_db;
                        let steps = 48usize;
                        let mut ref_mid = Vec::with_capacity(steps);
                        let mut ref_hi = Vec::with_capacity(steps);
                        let mut ref_lo = Vec::with_capacity(steps);
                        for k in 0..steps {
                            let u = k as f32 / (steps - 1) as f32;
                            let f = norm_to_freq(u, min_f, max_f, self.freq_scale).max(20.0);
                            let db = anchor_db + tilt * (f / 1000.0).log2();
                            let to_y = |v_db: f32| -> f32 {
                                let norm = ((v_db + 96.0) / 96.0).clamp(0.0, 1.0);
                                plot.y + 8.0 + plot_inner_h * (1.0 - norm)
                            };
                            let px = plot.x + u * plot.w;
                            ref_mid.push(Vec2::new(px, to_y(db)));
                            ref_hi.push(Vec2::new(px, to_y(db + 3.0)));
                            ref_lo.push(Vec2::new(px, to_y(db - 3.0)));
                        }
                        d.draw_line_strip(&ref_hi, 1.0, Color::rgba(90, 215, 150, 75));
                        d.draw_line_strip(&ref_lo, 1.0, Color::rgba(90, 215, 150, 75));
                        d.draw_line_strip(&ref_mid, 1.2, Color::rgba(110, 230, 165, 155));
                        d.draw_text(
                            &format!("REF: {}", ref_prof.label()),
                            plot.x + plot.w - 134.0,
                            plot.y + 10.0,
                            8.0,
                            Color::rgba(110, 230, 165, 195),
                        );
                    }

                    // Pre-chain Slave ghost curve when in MAIN mode (smoothed)
                    if self.link_role == LinkRole::Main && self.disp_slave.len() >= 2 {
                        let mut ghost_smooth = Vec::with_capacity(self.disp_slave.len());
                        smooth_spectrum_adaptive(&self.disp_slave, &mut ghost_smooth, self.chart_smooth);
                        let sn = (ghost_smooth.len() - 1) as f32;
                        let mut ghost = Vec::with_capacity(ghost_smooth.len());
                        for (i, &mag) in ghost_smooth.iter().enumerate() {
                            let x = plot.x + (i as f32 / sn) * plot.w;
                            let y = plot.y + 8.0 + plot_inner_h * (1.0 - mag.clamp(0.0, 1.0));
                            ghost.push(Vec2::new(x, y));
                        }
                        d.draw_line_strip(&ghost, 1.1, Color::rgba(190, 165, 255, 140));
                    }
                }

                // Live hover cursor crosshair + exact Freq / Note / dB readout
                if plot.contains(d.mouse()) {
                    let mx = d.mouse().x;
                    let my = d.mouse().y;
                    let u = ((mx - plot.x) / plot.w.max(1.0)).clamp(0.0, 1.0);
                    let freq = norm_to_freq(u, min_f, max_f, self.freq_scale);
                    let plot_inner_h = (plot.h - 24.0).max(40.0);
                    let db = -96.0 * ((my - (plot.y + 8.0)) / plot_inner_h).clamp(0.0, 1.0);
                    let line_c = Color::rgba(220, 228, 244, 110);
                    d.draw_line_ex(Vec2::new(mx, plot.y), Vec2::new(mx, plot.y + plot.h - 14.0), 1.0, line_c);
                    d.draw_line_ex(Vec2::new(plot.x, my), Vec2::new(plot.x + plot.w, my), 1.0, line_c);
                    let note = freq_to_note(freq);
                    let readout = if freq >= 1000.0 {
                        format!("{:.2} KHZ  {}  {:.1} DB", freq / 1000.0, note, db)
                    } else {
                        format!("{:.0} HZ  {}  {:.1} DB", freq, note, db)
                    };
                    let rw = readout.len() as f32 * 6.0 + 10.0;
                    let rx_box = (mx + 10.0).min(plot.x + plot.w - rw - 4.0);
                    let ry_box = (my - 20.0).max(plot.y + 4.0);
                    let readout_box = Rect::new(rx_box, ry_box, rw, 16.0);
                    d.draw_rectangle_rec(readout_box, Color::rgba(14, 16, 22, 225));
                    d.draw_text(&readout, rx_box + 5.0, ry_box + 4.0, 8.0, self.palette.accent());
                    help.avoid(readout_box);
                }
                help.topic_live(
                    plot,
                    HelpTopic::SpecPlot,
                    Some(format!("{} {}", self.transform_mode.label(), self.analysis_mode.label())),
                    None,
                    self.palette.accent(),
                );
            }
            ViewTab::Spectrogram2D => {
                if let Some(tex) = self.spec_tex {
                    d.draw_spectrogram_2d(tex, plot, self.palette);
                }
                // Semi-transparent bottom frequency axis bar
                let axis_y = plot.y + plot.h - 15.0;
                d.draw_rectangle_rec(Rect::new(plot.x, axis_y, plot.w, 15.0), Color::rgba(10, 12, 16, 200));
                for (u, lbl) in &ticks {
                    let gx = plot.x + u * plot.w;
                    d.draw_line_ex(Vec2::new(gx, axis_y), Vec2::new(gx, axis_y + 3.0), 1.0, Color::MUTED);
                    let tx = (gx - lbl.len() as f32 * 3.0).clamp(plot.x + 2.0, plot.x + plot.w - lbl.len() as f32 * 6.0 - 2.0);
                    d.draw_text(lbl, tx, axis_y + 4.0, 8.0, Color::TEXT);
                }
                // Live hover frequency crosshair & readout on 2D spectrogram
                if plot.contains(d.mouse()) {
                    let mx = d.mouse().x;
                    let u = ((mx - plot.x) / plot.w.max(1.0)).clamp(0.0, 1.0);
                    let freq = norm_to_freq(u, min_f, max_f, self.freq_scale);
                    d.draw_line_ex(Vec2::new(mx, plot.y), Vec2::new(mx, axis_y), 1.0, Color::rgba(255, 255, 255, 115));
                    let note = freq_to_note(freq);
                    let readout = if freq >= 1000.0 {
                        format!("{:.2} KHZ  {}", freq / 1000.0, note)
                    } else {
                        format!("{:.0} HZ  {}", freq, note)
                    };
                    let rw = readout.len() as f32 * 6.0 + 10.0;
                    let rx_box = (mx + 10.0).min(plot.x + plot.w - rw - 4.0);
                    let readout_box = Rect::new(rx_box, plot.y + 8.0, rw, 16.0);
                    d.draw_rectangle_rec(readout_box, Color::rgba(14, 16, 22, 225));
                    d.draw_text(&readout, rx_box + 5.0, plot.y + 12.0, 8.0, self.palette.accent());
                    help.avoid(readout_box);
                }
                help.topic_live(
                    plot,
                    HelpTopic::Spectrogram2DPlot,
                    Some(format!("{} {}", self.freq_scale.label(), self.palette.label())),
                    None,
                    self.palette.accent(),
                );
            }
            ViewTab::Both => {
                // showcqt-style combined view: Spectrum (top) | Piano/Freq strip | Spectral stream (bottom)
                let strip_h = 20.0;
                let top_plot_h = ((plot.h - strip_h) * 0.42).max(90.0);
                let bot_plot_h = (plot.h - strip_h - top_plot_h).max(90.0);
                let top_rect = Rect::new(plot.x, plot.y, plot.w, top_plot_h);
                let strip_rect = Rect::new(plot.x, plot.y + top_plot_h, plot.w, strip_h);
                let bot_rect = Rect::new(plot.x, strip_rect.y + strip_h, plot.w, bot_plot_h);

                // Top: dB grid + vertical freq grid + amplitude-colored spline spectrum
                for (i, db_lbl) in ["0", "-32", "-64", "-96"].iter().enumerate() {
                    let frac = i as f32 / 3.0;
                    let gy = top_rect.y + 6.0 + (top_rect.h - 10.0) * frac;
                    d.draw_line_ex(
                        Vec2::new(top_rect.x, gy),
                        Vec2::new(top_rect.x + top_rect.w, gy),
                        1.0,
                        Color::rgb(22, 25, 32),
                    );
                    d.draw_text(db_lbl, top_rect.x + 4.0, gy - 8.0, 8.0, Color::rgba(130, 140, 158, 160));
                }
                for (u, _) in &ticks {
                    let gx = top_rect.x + u * top_rect.w;
                    d.draw_line_ex(
                        Vec2::new(gx, top_rect.y),
                        Vec2::new(gx, top_rect.y + top_rect.h),
                        1.0,
                        Color::rgb(22, 25, 32),
                    );
                }
                if self.spectrum.bins.len() >= 2 {
                    self.update_smooth_spectrum();
                    let subdiv = match self.chart_smooth {
                        ChartSmooth::Fast => 1,
                        ChartSmooth::Smooth => 2,
                        ChartSmooth::Silky => 3,
                    };
                    self.curve_pts.clear();
                    self.hold_pts.clear();
                    let n = (self.smooth_bins.len() - 1) as f32;
                    let inner_h = (top_rect.h - 10.0).max(30.0);
                    for (i, (&mag, &hold)) in self
                        .smooth_bins
                        .iter()
                        .zip(self.smooth_hold.iter())
                        .enumerate()
                    {
                        let x = top_rect.x + (i as f32 / n) * top_rect.w;
                        let y = top_rect.y + 6.0 + inner_h * (1.0 - mag.clamp(0.0, 1.0));
                        let yh = top_rect.y + 6.0 + inner_h * (1.0 - hold.clamp(0.0, 1.0));
                        self.curve_pts.push(Vec2::new(x, y));
                        self.hold_pts.push(Vec2::new(x, yh));
                    }
                    catmull_rom_upsample(
                        &self.curve_pts,
                        &mut self.spline_pts,
                        subdiv,
                        top_rect.y + 2.0,
                        top_rect.y + 6.0 + inner_h,
                    );
                    self.spline_amps.clear();
                    for p in &self.spline_pts {
                        let amp = (1.0 - (p.y - (top_rect.y + 6.0)) / inner_h).clamp(0.0, 1.0);
                        self.spline_amps.push(amp);
                    }
                    d.draw_palette_curve(
                        &self.spline_pts,
                        &self.spline_amps,
                        top_rect.y + 6.0 + inner_h,
                        self.palette,
                    );
                    d.draw_line_strip(&self.hold_pts, 1.0, Color::rgba(245, 190, 65, 145));
                }

                // Middle: subtle showcqt-inspired piano-key strip + aligned freq labels
                d.draw_rectangle_rec(strip_rect, Color::rgb(16, 18, 24));
                const IS_BLACK: [bool; 12] = [
                    false, true, false, true, false, false, true, false, true, false, true, false,
                ];
                for midi in 16..=127 {
                    let f = 440.0 * 2.0_f32.powf((midi as f32 - 69.0) / 12.0);
                    if f < min_f || f > max_f {
                        continue;
                    }
                    let u = freq_to_norm(f, min_f, max_f, self.freq_scale);
                    let px = strip_rect.x + u * strip_rect.w;
                    let note = (midi % 12) as usize;
                    if IS_BLACK[note] {
                        d.draw_rectangle_rec(
                            Rect::new(px - 1.0, strip_rect.y, 2.0, 8.0),
                            Color::rgb(8, 9, 12),
                        );
                    } else if note == 0 {
                        // Mark C notes with a faint tick
                        d.draw_line_ex(
                            Vec2::new(px, strip_rect.y),
                            Vec2::new(px, strip_rect.y + strip_h),
                            1.0,
                            Color::rgb(52, 58, 72),
                        );
                    }
                }
                for (u, lbl) in &ticks {
                    let gx = strip_rect.x + u * strip_rect.w;
                    let tx = (gx - lbl.len() as f32 * 3.0)
                        .clamp(strip_rect.x + 2.0, strip_rect.x + strip_rect.w - lbl.len() as f32 * 6.0 - 2.0);
                    d.draw_text(lbl, tx, strip_rect.y + 9.0, 8.0, Color::TEXT);
                }
                d.draw_line_ex(
                    Vec2::new(strip_rect.x, strip_rect.y),
                    Vec2::new(strip_rect.x + strip_rect.w, strip_rect.y),
                    1.0,
                    Color::rgb(42, 48, 60),
                );
                d.draw_line_ex(
                    Vec2::new(strip_rect.x, strip_rect.y + strip_h),
                    Vec2::new(strip_rect.x + strip_rect.w, strip_rect.y + strip_h),
                    1.0,
                    Color::rgb(42, 48, 60),
                );

                // Bottom: scrolling 2D spectral stream locked to the exact same frequency axis
                if let Some(tex) = self.spec_tex {
                    d.draw_spectrogram_2d(tex, bot_rect, self.palette);
                }

                // Unified hover crosshair spanning both spectrum and waterfall stream
                if plot.contains(d.mouse()) {
                    let mx = d.mouse().x;
                    let my = d.mouse().y;
                    let u = ((mx - plot.x) / plot.w.max(1.0)).clamp(0.0, 1.0);
                    let freq = norm_to_freq(u, min_f, max_f, self.freq_scale);
                    d.draw_line_ex(
                        Vec2::new(mx, plot.y),
                        Vec2::new(mx, plot.y + plot.h),
                        1.0,
                        Color::rgba(255, 255, 255, 115),
                    );
                    let note = freq_to_note(freq);
                    let readout = if top_rect.contains(d.mouse()) {
                        let inner_h = (top_rect.h - 10.0).max(30.0);
                        let db = -96.0 * ((my - (top_rect.y + 6.0)) / inner_h).clamp(0.0, 1.0);
                        if freq >= 1000.0 {
                            format!("{:.2} KHZ  {}  {:.1} DB", freq / 1000.0, note, db)
                        } else {
                            format!("{:.0} HZ  {}  {:.1} DB", freq, note, db)
                        }
                    } else if freq >= 1000.0 {
                        format!("{:.2} KHZ  {}", freq / 1000.0, note)
                    } else {
                        format!("{:.0} HZ  {}", freq, note)
                    };
                    let rw = readout.len() as f32 * 6.0 + 10.0;
                    let rx_box = (mx + 10.0).min(plot.x + plot.w - rw - 4.0);
                    let readout_box = Rect::new(rx_box, plot.y + 6.0, rw, 16.0);
                    d.draw_rectangle_rec(readout_box, Color::rgba(14, 16, 22, 230));
                    d.draw_text(&readout, rx_box + 5.0, plot.y + 10.0, 8.0, self.palette.accent());
                    help.avoid(readout_box);
                }
                help.topic(top_rect, HelpTopic::BothSpectrumPanel, self.palette.accent());
                help.topic(strip_rect, HelpTopic::BothPianoStrip, Color::CYAN);
                help.topic(bot_rect, HelpTopic::BothWaterfallPanel, self.palette.accent());
            }
            ViewTab::Spectrogram3D => {
                // Capture drags starting inside the plot (excluding the top-left floating nav bar).
                let nav_bar = Rect::new(plot.x + 4.0, plot.y + 4.0, 300.0, 28.0);
                let in_plot = plot.contains(d.mouse());
                if in_plot && !nav_bar.contains(d.mouse()) && d.input.left_pressed {
                    self.orbiting_3d = true;
                }
                if !d.is_mouse_down(MouseButton::Left) {
                    self.orbiting_3d = false;
                }
                let pan_down =
                    d.is_mouse_down(MouseButton::Right) || d.is_mouse_down(MouseButton::Middle);
                if in_plot && pan_down && !self.panning_3d {
                    self.panning_3d = true;
                }
                if !pan_down {
                    self.panning_3d = false;
                }

                let delta = d.input.delta();
                if self.orbiting_3d {
                    // Unrestricted 360° yaw + full hemisphere pitch (including looking from underneath)
                    self.camera.yaw += delta.x * 0.0085;
                    self.camera.pitch = (self.camera.pitch - delta.y * 0.0085).clamp(-1.52, 1.56);
                } else if self.panning_3d {
                    let pan_scale = 0.0022 * self.camera.distance.max(0.45);
                    self.camera.pan_x = (self.camera.pan_x + delta.x * pan_scale).clamp(-6.0, 6.0);
                    self.camera.pan_y = (self.camera.pan_y + delta.y * pan_scale).clamp(-6.0, 6.0);
                }
                if in_plot && d.input.wheel != 0.0 {
                    // Smooth exponential zoom across wide range [0.25 .. 12.0]
                    self.camera.distance =
                        (self.camera.distance * 0.88_f32.powf(d.input.wheel)).clamp(0.25, 12.0);
                }
                self.camera.mesh_res = Some(self.mesh_quality.resolution());
                self.camera.palette = self.palette;
                self.camera.freq_labels = match self.freq_scale {
                    FreqScale::Log => vec![
                        (freq_to_norm(50.0, min_f, max_f, FreqScale::Log), "50"),
                        (freq_to_norm(100.0, min_f, max_f, FreqScale::Log), "100"),
                        (freq_to_norm(500.0, min_f, max_f, FreqScale::Log), "500"),
                        (freq_to_norm(1000.0, min_f, max_f, FreqScale::Log), "1K"),
                        (freq_to_norm(5000.0, min_f, max_f, FreqScale::Log), "5K"),
                        (freq_to_norm(20_000.0, min_f, max_f, FreqScale::Log), "20K"),
                    ],
                    FreqScale::Linear => vec![
                        (0.0, "0"),
                        (0.25, "5K"),
                        (0.5, "10K"),
                        (0.75, "15K"),
                        (1.0, "20K"),
                    ],
                };
                if let Some(hf) = self.spec_hf {
                    d.draw_heightfield_3d(hf, plot, &self.camera);
                }

                // Register 3D viewport panel first, then floating nav buttons override it on hover
                help.topic_live(
                    plot,
                    HelpTopic::Spectrogram3DPlot,
                    Some(format!("{}X{}", self.mesh_quality.resolution().0, self.mesh_quality.resolution().1)),
                    None,
                    self.palette.accent(),
                );

                // Minimal floating 3D nav bar in top-left corner of viewport
                let nx = plot.x + 8.0;
                let ny = plot.y + 8.0;
                let b_iso = Rect::new(nx, ny, 34.0, 21.0);
                if d.button(b_iso, "ISO") {
                    self.camera.preset_iso();
                }
                help.topic(b_iso, HelpTopic::CamIso, Color::CYAN);
                let b_top = Rect::new(nx + 37.0, ny, 34.0, 21.0);
                if d.button(b_top, "TOP") {
                    self.camera.preset_top();
                }
                help.topic(b_top, HelpTopic::CamTop, Color::CYAN);
                let b_frnt = Rect::new(nx + 74.0, ny, 36.0, 21.0);
                if d.button(b_frnt, "FRNT") {
                    self.camera.preset_front();
                }
                help.topic(b_frnt, HelpTopic::CamFront, Color::CYAN);
                let b_side = Rect::new(nx + 113.0, ny, 36.0, 21.0);
                if d.button(b_side, "SIDE") {
                    self.camera.preset_side();
                }
                help.topic(b_side, HelpTopic::CamSide, Color::CYAN);
                let q_lbl = self.mesh_quality.label();
                let b_q = Rect::new(nx + 152.0, ny, 44.0, 21.0);
                match d.cycle_button(b_q, q_lbl) {
                    1 => self.set_mesh_quality(self.mesh_quality.next()),
                    -1 => self.set_mesh_quality(self.mesh_quality.prev()),
                    _ => {}
                }
                help.topic_live(b_q, HelpTopic::CamMeshQuality, Some(q_lbl.to_owned()), None, Color::AMBER);
                let b_sc = Rect::new(nx + 199.0, ny, 34.0, 21.0);
                if d.cycle_button(b_sc, self.freq_scale.label()) != 0 {
                    self.freq_scale = self.freq_scale.toggle();
                    self.pending_freq_scale = Some(self.freq_scale);
                }
                help.topic_live(b_sc, HelpTopic::CamFreqScale, Some(self.freq_scale.label().to_owned()), None, Color::CYAN);
                let b_pal = Rect::new(nx + 236.0, ny, 56.0, 21.0);
                match d.cycle_button(b_pal, self.palette.label()) {
                    1 => {
                        self.palette = self.palette.next();
                        self.camera.palette = self.palette;
                    }
                    -1 => {
                        self.palette = self.palette.prev();
                        self.camera.palette = self.palette;
                    }
                    _ => {}
                }
                help.topic_live(b_pal, HelpTopic::CamPalette, Some(self.palette.label().to_owned()), None, self.palette.accent());
                if show_keycaps {
                    draw_keycap(d, b_iso, "6", Color::CYAN);
                    draw_keycap(d, b_top, "7", Color::CYAN);
                    draw_keycap(d, b_frnt, "8", Color::CYAN);
                    draw_keycap(d, b_side, "9", Color::CYAN);
                    draw_keycap(d, b_q, "Q", Color::AMBER);
                    draw_keycap(d, b_sc, "S", Color::CYAN);
                    draw_keycap(d, b_pal, "G", self.palette.accent());
                }
                let hint = format!(
                    "{}X{}  L:ORB R:PAN WHL:ZM",
                    self.mesh_quality.resolution().0,
                    self.mesh_quality.resolution().1
                );
                d.draw_text(&hint, plot.x + 8.0, plot.y + plot.h - 14.0, 8.0, Color::rgba(150, 160, 178, 170));
            }
            ViewTab::Story => {
                let act = self.story_view.draw_main(d, plot, self.paused, self.palette, show_keycaps, &mut help);
                if let Some(p) = act.profile_changed {
                    self.pending_lint_profile = Some(p);
                }
                if act.export_json {
                    self.pending_export = true;
                }
                if act.reset_take {
                    self.clear_history();
                    self.pending_reset = true;
                }
            }
        }

        // --- Compact Right Rail (flat sections separated by 1px hairlines) ---
        let rx = main_w + 1.0;
        let pad = 10.0;
        let rw = rail_w - 2.0 * pad;

        if self.tab == ViewTab::Story {
            self.vec_pts.clear();
            for p in &self.vectorscope {
                self.vec_pts.push(Vec2::new(p.x, p.y));
            }
            self.story_view.draw_rail(
                d,
                rx,
                body_y,
                rw,
                w,
                h,
                hairline,
                &self.snapshot,
                &self.vec_pts,
                &mut help,
            );
        } else {

        // Section 1: Loudness numbers + sparkline
        let mut y = body_y + 8.0;
        let loud_y0 = body_y;
        let i_str = format!("I {}", fmt_db(self.snapshot.loudness.integrated_lufs));
        d.draw_text(&i_str, rx + pad, y, 16.0, Color::CYAN);
        y += 22.0;
        let ms_str = format!(
            "M{}  S{}",
            fmt_db(self.snapshot.loudness.momentary_lufs),
            fmt_db(self.snapshot.loudness.short_term_lufs)
        );
        d.draw_text(&ms_str, rx + pad, y, 8.0, Color::TEXT);
        y += 12.0;
        let tp_col = if self.snapshot.levels.true_peak_max_db > -1.0 {
            Color::RED
        } else {
            Color::GREEN
        };
        let lt_str = format!(
            "LRA{:4.1}  TP{}",
            self.snapshot.loudness.lra_lu,
            fmt_db(self.snapshot.levels.true_peak_max_db)
        );
        d.draw_text(&lt_str, rx + pad, y, 8.0, tp_col);
        y += 14.0;
        let loud_quip = if self.snapshot.levels.true_peak_max_db > -1.0 {
            Some(format!(
                "It's clipping bro! TP {:+.1} dBTP - AAC/MP3 is gonna crunch this.",
                self.snapshot.levels.true_peak_max_db
            ))
        } else {
            None
        };
        help.topic_live(
            Rect::new(rx, loud_y0, (w - rx).max(40.0), y - loud_y0),
            HelpTopic::RailLoudnessPanel,
            if self.snapshot.loudness.integrated_lufs.is_finite() {
                Some(format!("{:+.1} LUFS", self.snapshot.loudness.integrated_lufs))
            } else {
                None
            },
            loud_quip,
            tp_col,
        );

        // Compact smoothed loudness sparkline
        let spark = Rect::new(rx + pad, y, rw, 58.0);
        d.draw_rectangle_rec(spark, Color::rgb(13, 15, 20));
        let target_norm = db_to_norm(self.target.lufs(), -48.0, 0.0);
        let target_y = spark.y + spark.h * (1.0 - target_norm);
        d.draw_line_ex(
            Vec2::new(spark.x, target_y),
            Vec2::new(spark.x + spark.w, target_y),
            1.0,
            Color::rgba(245, 190, 65, 160),
        );
        if self.loudness_history.len() >= 2 {
            self.curve_pts.clear();
            let n = (self.loudness_history.len() - 1) as f32;
            for (idx, &lufs) in self.loudness_history.iter().enumerate() {
                let x = spark.x + (idx as f32 / n) * spark.w;
                let py = spark.y + spark.h * (1.0 - db_to_norm(lufs, -48.0, 0.0));
                self.curve_pts.push(Vec2::new(x, py));
            }
            catmull_rom_upsample(
                &self.curve_pts,
                &mut self.spline_pts,
                2,
                spark.y + 1.0,
                spark.y + spark.h - 1.0,
            );
            d.draw_filled_curve(
                &self.spline_pts,
                spark.y + spark.h - 1.0,
                Color::rgba(56, 200, 235, 72),
                Color::rgba(13, 15, 20, 8),
            );
            d.draw_line_strip(&self.spline_pts, 1.2, Color::CYAN);
        }
        help.topic_live(
            spark,
            HelpTopic::RailSparklinePanel,
            Some(self.target.label().to_owned()),
            None,
            Color::CYAN,
        );
        y = spark.y + spark.h + 10.0;
        d.draw_line_ex(Vec2::new(rx, y), Vec2::new(w, y), 1.0, hairline);
        let meter_y0 = y;
        y += 8.0;

        // Section 2: Slim multi-channel level meters (adapts to Stereo, 5.1, 7.1, 8.1, Ambisonics IEM)
        let ch_count = self.snapshot.channels.clamp(1, 16);
        let names = self.snapshot.layout.channel_names();
        let meter_h = (body_h * 0.30).clamp(110.0, 185.0);
        let bar_gap = 2.0;
        let bar_w = ((rw - bar_gap * (ch_count.saturating_sub(1) as f32)) / ch_count as f32).max(5.0);
        for c in 0..ch_count {
            let bx = rx + pad + c as f32 * (bar_w + bar_gap);
            let track_h = meter_h - 14.0;
            d.draw_rectangle_rec(Rect::new(bx, y, bar_w, track_h), Color::rgb(14, 16, 22));
            let peak_n = db_to_norm(self.snapshot.levels.per_ch_peak_db[c], -60.0, 0.0);
            let rms_n = db_to_norm(self.snapshot.levels.per_ch_rms_db[c], -60.0, 0.0);
            let fill_h = track_h * peak_n;
            let bar_col = if peak_n > 0.96 {
                Color::RED
            } else if peak_n > 0.80 {
                Color::AMBER
            } else {
                Color::GREEN
            };
            d.draw_rectangle_rec(Rect::new(bx, y + track_h - fill_h, bar_w, fill_h), bar_col);
            let rms_y = y + track_h * (1.0 - rms_n);
            d.draw_line_ex(Vec2::new(bx, rms_y), Vec2::new(bx + bar_w, rms_y), 1.0, Color::WHITE);
            let label = names.get(c).copied().unwrap_or("?");
            if bar_w >= 11.0 || ch_count <= 9 {
                d.draw_text(
                    label,
                    bx + (bar_w - label.len() as f32 * 6.0).max(0.0) * 0.5,
                    y + track_h + 4.0,
                    8.0,
                    Color::MUTED,
                );
            }
        }
        y += meter_h + 6.0;
        help.topic_live(
            Rect::new(rx, meter_y0, (w - rx).max(40.0), y - meter_y0),
            HelpTopic::RailLevelMetersPanel,
            Some(format!("{} {}CH", self.snapshot.layout.label(), ch_count)),
            None,
            Color::GREEN,
        );
        d.draw_line_ex(Vec2::new(rx, y), Vec2::new(w, y), 1.0, hairline);
        y += 8.0;

        // Section 3: Compact Vectorscope + Correlation bar
        let scope_h = (h - y - 34.0).max(80.0);
        let scope = Rect::new(rx + pad, y, rw, scope_h);
        d.draw_rectangle_rec(scope, Color::rgb(12, 14, 19));
        let scx = scope.x + scope.w * 0.5;
        let scy = scope.y + scope.h * 0.5;
        d.draw_line_ex(Vec2::new(scx, scope.y), Vec2::new(scx, scope.y + scope.h), 1.0, Color::rgb(26, 30, 38));
        d.draw_line_ex(Vec2::new(scope.x, scy), Vec2::new(scope.x + scope.w, scy), 1.0, Color::rgb(26, 30, 38));
        self.vec_pts.clear();
        for p in &self.vectorscope {
            self.vec_pts.push(Vec2::new(p.x, p.y));
        }
        d.draw_vector_points(scope, &self.vec_pts, Color::rgba(58, 224, 152, 215));
        help.topic(scope, HelpTopic::RailVectorscopePanel, Color::GREEN);

        let corr_y = scope.y + scope.h + 6.0;
        let corr_bar = Rect::new(rx + pad, corr_y, rw, 8.0);
        d.draw_rectangle_rec(corr_bar, Color::rgb(16, 18, 24));
        let mid_x = corr_bar.x + corr_bar.w * 0.5;
        let corr = self.snapshot.stereo.correlation.clamp(-1.0, 1.0);
        let cx = mid_x + corr * (corr_bar.w * 0.48);
        let corr_col = if corr < 0.0 { Color::RED } else { Color::GREEN };
        d.draw_rectangle_rec(
            Rect::new(cx.min(mid_x), corr_bar.y + 1.0, (cx - mid_x).abs().max(2.0), corr_bar.h - 2.0),
            corr_col,
        );
        let vs_tag = if matches!(
            self.snapshot.layout,
            ChannelLayout::AmbisonicsFoa | ChannelLayout::AmbisonicsSoa | ChannelLayout::AmbisonicsToa
        ) {
            format!("CORR{:+.2} IEM", corr)
        } else {
            format!("CORR{:+.2} W{:2.0}%", corr, self.snapshot.stereo.width * 100.0)
        };
        d.draw_text(&vs_tag, corr_bar.x, corr_bar.y + 11.0, 8.0, Color::MUTED);
        help.topic_live(
            Rect::new(corr_bar.x, corr_bar.y - 1.0, corr_bar.w, 20.0),
            HelpTopic::RailCorrelationBar,
            Some(format!("{corr:+.2}")),
            if corr < 0.0 {
                Some("Out-of-phase! Mono fold-down is about to Thanos-snap this.".to_owned())
            } else {
                None
            },
            corr_col,
        );
        } // end non-Story right rail

        // --- Concise 3-Tab Configuration Popover (LINT | SPEC | VIEW; L-click next, R-click prev) ---
        if self.config_open {
            let pop_w = 224.0;
            let pop_h = 236.0;
            let pop = Rect::new(w - pop_w - 8.0, top_h + 6.0, pop_w, pop_h);
            d.draw_rectangle_rec(pop, theme.panel_bg);
            d.draw_rectangle_lines(pop, 1.0, theme.accent);
            d.draw_line_ex(
                Vec2::new(pop.x + 1.0, pop.y + 1.0),
                Vec2::new(pop.x + pop.w - 1.0, pop.y + 1.0),
                1.0,
                theme.bevel_hi,
            );
            // Catch popover background so underlying charts don't bleed through in Help Mode
            help.topic(pop, HelpTopic::CfgPopoverPanel, self.palette.accent());

            let lx = pop.x + 8.0;
            let bw = pop.w - 16.0;
            let mut cy = pop.y + 8.0;

            // 3 category tabs
            let tw = (bw - 6.0) / 3.0;
            let r_tl = Rect::new(lx, cy, tw, 22.0);
            if d.tab(r_tl, "LINT", self.cfg_tab == CfgTab::Lint) {
                self.cfg_tab = CfgTab::Lint;
            }
            help.topic(r_tl, HelpTopic::CfgTabLint, Color::CYAN);
            let r_ts = Rect::new(lx + tw + 3.0, cy, tw, 22.0);
            if d.tab(r_ts, "SPEC", self.cfg_tab == CfgTab::Spec) {
                self.cfg_tab = CfgTab::Spec;
            }
            help.topic(r_ts, HelpTopic::CfgTabSpec, Color::CYAN);
            let r_tv = Rect::new(lx + (tw + 3.0) * 2.0, cy, tw, 22.0);
            if d.tab(r_tv, "VIEW", self.cfg_tab == CfgTab::View) {
                self.cfg_tab = CfgTab::View;
            }
            help.topic(r_tv, HelpTopic::CfgTabView, Color::CYAN);
            cy += 28.0;
            let half = (bw - 4.0) * 0.5;

            match self.cfg_tab {
                CfgTab::Lint => {
                    let r_dlv = Rect::new(lx, cy, bw, 20.0);
                    match d.cycle_button(
                        r_dlv,
                        &format!("DLV: {}", self.story_view.profile.delivery.label()),
                    ) {
                        1 => {
                            self.story_view.profile.delivery = self.story_view.profile.delivery.next();
                            self.pending_lint_profile = Some(self.story_view.profile);
                        }
                        -1 => {
                            self.story_view.profile.delivery = self.story_view.profile.delivery.prev();
                            self.pending_lint_profile = Some(self.story_view.profile);
                        }
                        _ => {}
                    }
                    help.topic_live(r_dlv, HelpTopic::CfgDelivery, Some(self.story_view.profile.delivery.label().to_owned()), None, Color::AMBER);
                    cy += 24.0;

                    let r_ref = Rect::new(lx, cy, bw, 20.0);
                    match d.cycle_button(
                        r_ref,
                        &format!("REF: {}", self.story_view.profile.reference.label()),
                    ) {
                        1 => {
                            self.story_view.profile.reference = self.story_view.profile.reference.next();
                            self.pending_lint_profile = Some(self.story_view.profile);
                        }
                        -1 => {
                            self.story_view.profile.reference = self.story_view.profile.reference.prev();
                            self.pending_lint_profile = Some(self.story_view.profile);
                        }
                        _ => {}
                    }
                    help.topic_live(r_ref, HelpTopic::CfgReference, Some(self.story_view.profile.reference.label().to_owned()), None, Color::GREEN);
                    cy += 24.0;

                    let r_lnk = Rect::new(lx, cy, bw, 20.0);
                    match d.cycle_button(
                        r_lnk,
                        &format!("LINK: {}", self.link_role.label()),
                    ) {
                        1 => self.link_role = self.link_role.next(),
                        -1 => self.link_role = self.link_role.prev(),
                        _ => {}
                    }
                    help.topic_live(r_lnk, HelpTopic::CfgLinkRole, Some(self.link_role.label().to_owned()), None, Color::CYAN);
                    cy += 24.0;

                    let r_sm = Rect::new(lx, cy, half, 20.0);
                    if d.cycle_button(r_sm, self.slave_mode.label()) != 0 {
                        self.slave_mode = self.slave_mode.toggle();
                    }
                    help.topic(r_sm, HelpTopic::CfgSlaveMode, Color::AMBER);
                    let r_ms = Rect::new(lx + half + 4.0, cy, half, 20.0);
                    match d.cycle_button(
                        r_ms,
                        &format!("MATCH {}%", self.match_strength_pct),
                    ) {
                        1 => self.match_strength_pct = (self.match_strength_pct + 25) % 125,
                        -1 => {
                            self.match_strength_pct = if self.match_strength_pct == 0 {
                                100
                            } else {
                                self.match_strength_pct.saturating_sub(25)
                            };
                        }
                        _ => {}
                    }
                    help.topic_live(r_ms, HelpTopic::CfgMatchStrength, Some(format!("{}%", self.match_strength_pct)), None, Color::AMBER);
                    cy += 24.0;

                    let r_tgt = Rect::new(lx, cy, bw, 20.0);
                    match d.cycle_button(
                        r_tgt,
                        &format!("METER TGT: {}", self.target.label()),
                    ) {
                        1 => self.target = self.target.next(),
                        -1 => self.target = self.target.prev(),
                        _ => {}
                    }
                    help.topic_live(r_tgt, HelpTopic::CfgMeterTarget, Some(self.target.label().to_owned()), None, Color::AMBER);
                    cy += 24.0;

                    let r_exp = Rect::new(lx, cy, half, 20.0);
                    if d.button(r_exp, "EXPORT JSON") {
                        self.pending_export = true;
                    }
                    help.topic(r_exp, HelpTopic::CfgExportJson, Color::CYAN);
                    let r_rst = Rect::new(lx + half + 4.0, cy, half, 20.0);
                    if d.button(r_rst, "RESET") {
                        self.clear_history();
                        self.pending_reset = true;
                    }
                    help.topic(r_rst, HelpTopic::CfgReset, Color::AMBER);
                    if show_keycaps {
                        draw_keycap(d, r_dlv, "D", Color::AMBER);
                        draw_keycap(d, r_ref, "T", Color::GREEN);
                        draw_keycap(d, r_lnk, "L", Color::CYAN);
                        draw_keycap(d, r_sm, "U", Color::AMBER);
                        draw_keycap(d, r_ms, "I", Color::AMBER);
                        draw_keycap(d, r_tgt, "Y", Color::AMBER);
                        draw_keycap(d, r_exp, "E", Color::CYAN);
                        draw_keycap(d, r_rst, "R", Color::AMBER);
                    }
                }
                CfgTab::Spec => {
                    let r_mod = Rect::new(lx, cy, bw, 20.0);
                    match d.cycle_button(
                        r_mod,
                        &format!("MODE: {}", self.transform_mode.label()),
                    ) {
                        1 => {
                            self.transform_mode = self.transform_mode.next();
                            self.pending_transform_mode = Some(self.transform_mode);
                        }
                        -1 => {
                            self.transform_mode = self.transform_mode.prev();
                            self.pending_transform_mode = Some(self.transform_mode);
                        }
                        _ => {}
                    }
                    help.topic_live(r_mod, HelpTopic::CfgTransformMode, Some(self.transform_mode.label().to_owned()), None, Color::CYAN);
                    cy += 24.0;

                    let r_mix = Rect::new(lx, cy, bw, 20.0);
                    match d.cycle_button(
                        r_mix,
                        &format!("MIX: {}", self.analysis_mode.label()),
                    ) {
                        1 => {
                            self.analysis_mode = self.analysis_mode.next();
                            self.pending_analysis_mode = Some(self.analysis_mode);
                        }
                        -1 => {
                            self.analysis_mode = self.analysis_mode.prev();
                            self.pending_analysis_mode = Some(self.analysis_mode);
                        }
                        _ => {}
                    }
                    help.topic_live(r_mix, HelpTopic::CfgAnalysisMode, Some(self.analysis_mode.label().to_owned()), None, Color::CYAN);
                    cy += 24.0;

                    let r_fft = Rect::new(lx, cy, half, 20.0);
                    match d.cycle_button(
                        r_fft,
                        &format!("FFT:{}", self.fft_size.label()),
                    ) {
                        1 => {
                            self.fft_size = self.fft_size.next();
                            self.pending_fft_config = Some((self.fft_size, self.window_kind));
                        }
                        -1 => {
                            self.fft_size = self.fft_size.prev();
                            self.pending_fft_config = Some((self.fft_size, self.window_kind));
                        }
                        _ => {}
                    }
                    help.topic_live(r_fft, HelpTopic::CfgFftSize, Some(self.fft_size.label().to_owned()), None, Color::CYAN);
                    let r_win = Rect::new(lx + half + 4.0, cy, half, 20.0);
                    match d.cycle_button(r_win, self.window_kind.label()) {
                        1 => {
                            self.window_kind = self.window_kind.next();
                            self.pending_fft_config = Some((self.fft_size, self.window_kind));
                        }
                        -1 => {
                            self.window_kind = self.window_kind.prev();
                            self.pending_fft_config = Some((self.fft_size, self.window_kind));
                        }
                        _ => {}
                    }
                    help.topic_live(r_win, HelpTopic::CfgWindowKind, Some(self.window_kind.label().to_owned()), None, Color::CYAN);
                    cy += 24.0;

                    let r_sc = Rect::new(lx, cy, half, 20.0);
                    if d.cycle_button(
                        r_sc,
                        &format!("SCALE:{}", self.freq_scale.label()),
                    ) != 0
                    {
                        self.freq_scale = self.freq_scale.toggle();
                        self.pending_freq_scale = Some(self.freq_scale);
                    }
                    help.topic_live(r_sc, HelpTopic::CfgFreqScale, Some(self.freq_scale.label().to_owned()), None, Color::CYAN);
                    let r_dec = Rect::new(lx + half + 4.0, cy, half, 20.0);
                    match d.cycle_button(
                        r_dec,
                        &format!("DEC:{}", self.decay_rate.label()),
                    ) {
                        1 => {
                            self.decay_rate = self.decay_rate.next();
                            self.pending_decay_rate = Some(self.decay_rate);
                        }
                        -1 => {
                            self.decay_rate = self.decay_rate.prev();
                            self.pending_decay_rate = Some(self.decay_rate);
                        }
                        _ => {}
                    }
                    help.topic_live(r_dec, HelpTopic::CfgDecayRate, Some(self.decay_rate.label().to_owned()), None, Color::CYAN);
                    cy += 24.0;

                    let r_ov = Rect::new(lx, cy, bw, 20.0);
                    if d.cycle_button(
                        r_ov,
                        if self.show_tone_overlay {
                            "TONE OVERLAY: ON"
                        } else {
                            "TONE OVERLAY: OFF"
                        },
                    ) != 0
                    {
                        self.show_tone_overlay = !self.show_tone_overlay;
                    }
                    help.topic(r_ov, HelpTopic::CfgToneOverlay, Color::GREEN);
                    if show_keycaps {
                        draw_keycap(d, r_mod, "M", Color::CYAN);
                        draw_keycap(d, r_mix, "X", Color::CYAN);
                        draw_keycap(d, r_fft, "F", Color::CYAN);
                        draw_keycap(d, r_win, "W", Color::CYAN);
                        draw_keycap(d, r_sc, "S", Color::CYAN);
                        draw_keycap(d, r_dec, "A", Color::CYAN);
                        draw_keycap(d, r_ov, "O", Color::GREEN);
                    }
                }
                CfgTab::View => {
                    let r_ui = Rect::new(lx, cy, bw, 20.0);
                    let scale_lbl = if self.ui_scale_pct == 0 {
                        format!("UI SCALE: AUTO ({:.0}%)", d.ui_scale * 100.0)
                    } else {
                        format!("UI SCALE: {}%", self.ui_scale_pct)
                    };
                    match d.cycle_button(r_ui, &scale_lbl) {
                        1 => self.cycle_ui_scale(1),
                        -1 => self.cycle_ui_scale(-1),
                        _ => {}
                    }
                    cy += 24.0;

                    let r_pal = Rect::new(lx, cy, bw, 20.0);
                    match d.cycle_button(
                        r_pal,
                        &format!("COLOR: {}", self.palette.label()),
                    ) {
                        1 => {
                            self.palette = self.palette.next();
                            self.camera.palette = self.palette;
                        }
                        -1 => {
                            self.palette = self.palette.prev();
                            self.camera.palette = self.palette;
                        }
                        _ => {}
                    }
                    help.topic_live(r_pal, HelpTopic::CfgPalette, Some(self.palette.label().to_owned()), None, self.palette.accent());
                    cy += 24.0;

                    let r_sm = Rect::new(lx, cy, bw, 20.0);
                    match d.cycle_button(
                        r_sm,
                        &format!("SMOOTH: {}", self.chart_smooth.label()),
                    ) {
                        1 => self.chart_smooth = self.chart_smooth.next(),
                        -1 => self.chart_smooth = self.chart_smooth.prev(),
                        _ => {}
                    }
                    help.topic_live(r_sm, HelpTopic::CfgChartSmooth, Some(self.chart_smooth.label().to_owned()), None, Color::CYAN);
                    cy += 24.0;

                    let r_mq = Rect::new(lx, cy, bw, 20.0);
                    match d.cycle_button(
                        r_mq,
                        &format!("3D MESH: {}", self.mesh_quality.label()),
                    ) {
                        1 => self.set_mesh_quality(self.mesh_quality.next()),
                        -1 => self.set_mesh_quality(self.mesh_quality.prev()),
                        _ => {}
                    }
                    help.topic_live(r_mq, HelpTopic::CfgMeshQuality, Some(self.mesh_quality.label().to_owned()), None, Color::AMBER);
                    cy += 24.0;

                    let r_w = Rect::new(lx, cy, half, 20.0);
                    if d.cycle_button(
                        r_w,
                        if self.camera.show_wireframe { "WIRE: ON" } else { "WIRE: OFF" },
                    ) != 0
                    {
                        self.camera.show_wireframe = !self.camera.show_wireframe;
                    }
                    help.topic(r_w, HelpTopic::CfgWireframe, Color::CYAN);
                    let r_g = Rect::new(lx + half + 4.0, cy, half, 20.0);
                    if d.cycle_button(
                        r_g,
                        if self.camera.show_grid { "GRID: ON" } else { "GRID: OFF" },
                    ) != 0
                    {
                        self.camera.show_grid = !self.camera.show_grid;
                    }
                    help.topic(r_g, HelpTopic::CfgGrid, Color::CYAN);
                    cy += 24.0;

                    let r_gm = Rect::new(lx, cy, half, 20.0);
                    if d.button(r_gm, "3D GAIN -") {
                        self.camera.height_scale = (self.camera.height_scale - 0.10).max(0.20);
                    }
                    help.topic(r_gm, HelpTopic::CfgGainDown, Color::AMBER);
                    let r_gp = Rect::new(lx + half + 4.0, cy, half, 20.0);
                    if d.button(r_gp, "3D GAIN +") {
                        self.camera.height_scale = (self.camera.height_scale + 0.10).min(1.20);
                    }
                    help.topic(r_gp, HelpTopic::CfgGainUp, Color::AMBER);
                    cy += 24.0;

                    let r_p = Rect::new(lx, cy, half, 20.0);
                    if d.button(r_p, if self.paused { "RESUME" } else { "PAUSE" }) {
                        self.paused = !self.paused;
                    }
                    help.topic(r_p, HelpTopic::CfgPause, Color::AMBER);
                    let r_rv = Rect::new(lx + half + 4.0, cy, half, 20.0);
                    if d.button(r_rv, "RESET VIEW") {
                        self.clear_history();
                        self.pending_reset = true;
                        self.camera.preset_iso();
                    }
                    help.topic(r_rv, HelpTopic::CfgResetView, Color::AMBER);
                    if show_keycaps {
                        draw_keycap(d, r_ui, "Z", Color::CYAN);
                        draw_keycap(d, r_pal, "G", self.palette.accent());
                        draw_keycap(d, r_sm, "H", Color::CYAN);
                        draw_keycap(d, r_mq, "Q", Color::AMBER);
                        draw_keycap(d, r_w, "V", Color::CYAN);
                        draw_keycap(d, r_g, "B", Color::CYAN);
                        draw_keycap(d, r_gm, "[", Color::AMBER);
                        draw_keycap(d, r_gp, "]", Color::AMBER);
                        draw_keycap(d, r_p, "P", Color::AMBER);
                        draw_keycap(d, r_rv, "S+R", Color::AMBER);
                    }
                }
            }

            if show_keycaps {
                draw_keycap(d, r_tl, "TAB", Color::CYAN);
            }
        }

        // Persist global VIEW-tab user preferences whenever changed.
        self.save_user_prefs_if_dirty();

        // Transient HUD toast for modal-free keyboard shortcut feedback.
        if let Some(toast) = &self.hud_toast {
            toast.draw(d, self.palette.accent());
        }

        // Built-in keyboard shortcut cheat sheet (`K` or `Esc` to close).
        if self.cheat_sheet_open {
            draw_cheat_sheet(d, self.palette.accent());
        }

        // Render active Help Mode panel highlight & floating wiki card on top of everything.
        help.draw(d);
    }
}

/// Minimal editor handle for truce plugin registration.
/// Native Win32/D3D11 host-embedded window attaches here.
pub struct NullEditor;

impl Editor for NullEditor {
    fn size(&self) -> (u32, u32) {
        (920, 520)
    }

    fn open(&mut self, _parent: truce::core::editor::RawWindowHandle, _context: PluginContext) {}

    fn close(&mut self) {}
}
