//! STORY tab renderer: linear rolling timeline (waveform, M/S/I loudness, PSR dynamics,
//! 6-band tone ribbon, full/low-end stereo correlation, sections, event markers, findings/story
//! list) plus right-rail tonal-balance bars and 20-rule lint scorecard.

use crate::help::{HelpTopic, HelpTracker};
use crate::keymap::draw_keycap;
use insigh_dsp::{AnalysisSnapshot, MACRO_LABELS, Slot, WavePeak};
use insigh_gfx::{Color, Draw, MouseButton, Palette, Rect, Vec2};
use insigh_lint::{
    CheckStatus, EnergyTier, LintProfile, LintReport, RuleCategory, Severity, StoryStore, fmt_time,
};

/// Timeline zoom window preset.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TimeWindow {
    /// Live 15-second scrolling window (default for immediate streaming feel).
    #[default]
    Sec15,
    /// Last 30 seconds scrolling window.
    Sec30,
    /// Last 2 minutes scrolling window.
    Min2,
    /// Entire retained take fitted to width.
    All,
}

impl TimeWindow {
    /// Duration in seconds (`None` = fit all retained slots).
    #[inline]
    pub const fn seconds(self) -> Option<f32> {
        match self {
            Self::Sec15 => Some(15.0),
            Self::Sec30 => Some(30.0),
            Self::Min2 => Some(120.0),
            Self::All => None,
        }
    }
}

/// Actions emitted by the STORY tab toolbar for `AnalyzerView` / worker to execute.
#[derive(Clone, Copy, Debug, Default)]
pub struct StoryActions {
    /// User cycled delivery or reference profile.
    pub profile_changed: Option<LintProfile>,
    /// User clicked EXPORT JSON.
    pub export_json: bool,
    /// User clicked RESET / NEW TAKE.
    pub reset_take: bool,
}

/// UI-side cached state for the STORY tab (synced from `StoryStore` only when `version` changes).
pub struct StoryViewState {
    /// Cached 100 ms slots.
    pub slots: Vec<Slot>,
    /// Cached 10 ms stereo waveform peaks.
    pub waves: Vec<WavePeak>,
    /// Cached latest lint/section/story report.
    pub report: LintReport,
    /// Active lint profile.
    pub profile: LintProfile,
    /// Last synced `StoryStore::version`.
    pub version: u64,
    /// Last exported JSON file path (short status feedback).
    pub last_export_path: Option<String>,
    /// Active zoom preset.
    pub window: TimeWindow,
    /// Custom zoom span in seconds when zoomed via mouse wheel.
    pub custom_window_s: Option<f32>,
    /// Pan offset in seconds from the right edge (0 = pinned to live right edge).
    pub pan_offset_s: f32,
    /// Whether the bottom drawer shows Story narrative (`true`) or Findings (`false`).
    pub show_story: bool,
    /// Scroll index in the bottom list.
    pub list_scroll: usize,
    /// Expand/collapse state per rule category `[Loud, Dyn, Tone, Stereo, Integ]`.
    pub cat_expanded: [bool; 5],
    /// Currently hovered finding/story time range `(t0, t1)` highlighted across all lanes.
    pub highlight_span: Option<(f32, f32)>,
    /// Index of the finding currently selected via keyboard (`J` / `Shift+J`).
    pub selected_finding: Option<usize>,
    /// Drag-panning state when paused.
    panning: bool,
    /// Smoothly interpolated live playhead time (eliminates 10 ms vs 60 FPS scroll stutter).
    display_time_s: f32,
    /// Scratch polyline buffer to avoid per-frame allocations.
    pts_a: Vec<Vec2>,
    pts_b: Vec<Vec2>,
    pts_c: Vec<Vec2>,
    pts_d: Vec<Vec2>,
}

impl StoryViewState {
    /// Create an empty story view state.
    pub fn new() -> Self {
        Self {
            slots: Vec::new(),
            waves: Vec::new(),
            report: LintReport::default(),
            profile: LintProfile::default(),
            version: u64::MAX,
            last_export_path: None,
            window: TimeWindow::Sec15,
            custom_window_s: None,
            pan_offset_s: 0.0,
            show_story: false,
            list_scroll: 0,
            cat_expanded: [true, false, false, false, false],
            highlight_span: None,
            selected_finding: None,
            panning: false,
            display_time_s: 0.0,
            pts_a: Vec::with_capacity(512),
            pts_b: Vec::with_capacity(512),
            pts_c: Vec::with_capacity(512),
            pts_d: Vec::with_capacity(512),
        }
    }

    /// Clear cached live playback buffers immediately (called on transport Play start).
    pub fn reset_live(&mut self) {
        self.slots.clear();
        self.waves.clear();
        self.report = LintReport {
            profile: self.profile,
            ..LintReport::default()
        };
        self.pan_offset_s = 0.0;
        self.display_time_s = 0.0;
        self.highlight_span = None;
        self.selected_finding = None;
        self.list_scroll = 0;
        self.version = u64::MAX;
    }
    /// Toggle the bottom drawer between Findings and Story narrative.
    pub fn toggle_drawer_tab(&mut self) {
        self.show_story = !self.show_story;
        self.list_scroll = 0;
    }

    /// Expand or collapse a rule category row (`0..5`).
    pub fn toggle_category(&mut self, idx: usize) {
        if idx < self.cat_expanded.len() {
            self.cat_expanded[idx] = !self.cat_expanded[idx];
        }
    }

    /// Step keyboard selection to the next (`rev = false`) or previous (`rev = true`)
    /// `FAIL` or `WARN` finding, expanding its category and highlighting its span.
    pub fn step_finding(&mut self, rev: bool) -> Option<String> {
        let indices: Vec<usize> = self
            .report
            .findings
            .iter()
            .enumerate()
            .filter(|(_, f)| matches!(f.severity, Severity::Fail | Severity::Warn))
            .map(|(i, _)| i)
            .collect();
        if indices.is_empty() {
            self.selected_finding = None;
            return None;
        }
        let pos = self
            .selected_finding
            .and_then(|sel| indices.iter().position(|&i| i == sel));
        let next_pos = match (pos, rev) {
            (Some(p), false) => (p + 1) % indices.len(),
            (Some(p), true) => (p + indices.len() - 1) % indices.len(),
            (None, false) => 0,
            (None, true) => indices.len() - 1,
        };
        let f_idx = indices[next_pos];
        self.selected_finding = Some(f_idx);
        self.show_story = false;
        let f = &self.report.findings[f_idx];
        self.cat_expanded[f.rule.category().index()] = true;
        self.highlight_span = Some((f.t0, f.t1));
        Some(format!("{} @ {}", f.rule.code(), fmt_time(f.t0)))
    }

    /// Pan the timeline by `delta_s` seconds (used when paused).
    pub fn pan_by(&mut self, delta_s: f32) {
        let total_s = (self.waves.len() as f32 * 0.01).max(self.slots.len() as f32 * 0.1);
        let span_s = self
            .custom_window_s
            .or_else(|| self.window.seconds())
            .unwrap_or(total_s)
            .max(3.0);
        let max_p = (total_s - span_s).max(0.0);
        self.pan_offset_s = (self.pan_offset_s + delta_s).clamp(0.0, max_p);
    }

    /// Multiply the visible time window by `factor`.
    pub fn zoom_by(&mut self, factor: f32) {
        let total_s = (self.waves.len() as f32 * 0.01).max(self.slots.len() as f32 * 0.1);
        let cur = self
            .custom_window_s
            .or_else(|| self.window.seconds())
            .unwrap_or(total_s.max(15.0));
        self.custom_window_s = Some((cur * factor).clamp(5.0, total_s.max(30.0)));
    }

    /// Jump to the start (`0:00`) of the take when paused.
    pub fn jump_start(&mut self) {
        let total_s = (self.waves.len() as f32 * 0.01).max(self.slots.len() as f32 * 0.1);
        let span_s = self
            .custom_window_s
            .or_else(|| self.window.seconds())
            .unwrap_or(total_s)
            .max(3.0);
        self.pan_offset_s = (total_s - span_s).max(0.0);
    }

    /// Jump to the live right edge.
    pub fn jump_live(&mut self) {
        self.pan_offset_s = 0.0;
    }

    /// Scroll the bottom Findings / Story list by `delta` rows.
    pub fn scroll_list(&mut self, delta: i32) {
        if delta < 0 {
            self.list_scroll = self.list_scroll.saturating_sub((-delta) as usize);
        } else {
            self.list_scroll = self.list_scroll.saturating_add(delta as usize);
        }
    }

    pub fn sync_from(&mut self, store: &StoryStore) {
        if self.version == store.version {
            return;
        }
        self.slots.clear();
        self.slots.extend(store.slots.iter().copied());
        self.waves.clear();
        self.waves.extend(store.waves.iter().copied());
        // Include in-progress 10 ms waveform peaks so the right edge streams smoothly at 60 FPS
        self.waves.extend(store.pending_waves.iter().copied());
        self.report = store.report.clone();
        self.profile = store.profile;
        self.last_export_path = store.last_export_path.clone();
        self.version = store.version;
    }

    /// Render the STORY primary viewport (toolbar, section strip, 5 aligned lanes, findings/story list).
    pub fn draw_main(
        &mut self,
        d: &mut Draw,
        plot: Rect,
        paused: bool,
        palette: Palette,
        show_keycaps: bool,
        help: &mut HelpTracker,
    ) -> StoryActions {
        let mut actions = StoryActions::default();
        let theme = d.theme;
        let hairline = theme.hairline;
        let lane_bg = theme.lane_bg;

        // --- Compact STORY sub-toolbar (28 px, generous button vpadding) ---
        let bar_h = 28.0;
        let bar = Rect::new(plot.x, plot.y, plot.w, bar_h);
        d.draw_rectangle_rec(bar, theme.bar_bg);
        d.draw_line_ex(
            Vec2::new(bar.x, bar.y + bar_h),
            Vec2::new(bar.x + bar.w, bar.y + bar_h),
            1.0,
            hairline,
        );

        let mut bx = bar.x + 6.0;
        let by = bar.y + 4.0;
        let bh = 20.0;

        let r_15s = Rect::new(bx, by, 30.0, bh);
        if d.tab(r_15s, "15S", self.window == TimeWindow::Sec15 && self.custom_window_s.is_none()) {
            self.window = TimeWindow::Sec15;
            self.custom_window_s = None;
            self.pan_offset_s = 0.0;
        }
        help.topic(r_15s, HelpTopic::StoryWin15s, Color::CYAN);
        bx += 33.0;
        let r_30s = Rect::new(bx, by, 30.0, bh);
        if d.tab(r_30s, "30S", self.window == TimeWindow::Sec30 && self.custom_window_s.is_none()) {
            self.window = TimeWindow::Sec30;
            self.custom_window_s = None;
            self.pan_offset_s = 0.0;
        }
        help.topic(r_30s, HelpTopic::StoryWin30s, Color::CYAN);
        bx += 33.0;
        let r_2m = Rect::new(bx, by, 26.0, bh);
        if d.tab(r_2m, "2M", self.window == TimeWindow::Min2 && self.custom_window_s.is_none()) {
            self.window = TimeWindow::Min2;
            self.custom_window_s = None;
            self.pan_offset_s = 0.0;
        }
        help.topic(r_2m, HelpTopic::StoryWin2m, Color::CYAN);
        bx += 29.0;
        let r_all = Rect::new(bx, by, 28.0, bh);
        if d.tab(r_all, "ALL", self.window == TimeWindow::All && self.custom_window_s.is_none()) {
            self.window = TimeWindow::All;
            self.custom_window_s = None;
            self.pan_offset_s = 0.0;
        }
        help.topic(r_all, HelpTopic::StoryWinAll, Color::CYAN);
        bx += 34.0;

        // Fixed widths computed from the longest label so buttons never jitter while cycling.
        let deliv_lbl = format!("DLV:{}", self.profile.delivery.label());
        let max_deliv_chars = insigh_lint::DeliveryProfile::ALL
            .iter()
            .map(|p| p.label().len())
            .max()
            .unwrap_or(8)
            + 4;
        let deliv_w = max_deliv_chars as f32 * 6.0 + 16.0;
        let deliv_r = Rect::new(bx, by, deliv_w, bh);
        match d.cycle_button(deliv_r, &deliv_lbl) {
            1 => {
                self.profile.delivery = self.profile.delivery.next();
                actions.profile_changed = Some(self.profile);
            }
            -1 => {
                self.profile.delivery = self.profile.delivery.prev();
                actions.profile_changed = Some(self.profile);
            }
            _ => {}
        }
        help.topic_live(
            deliv_r,
            HelpTopic::StoryDelivery,
            Some(format!("TGT {:.0} LUFS", self.profile.delivery.target_lufs())),
            None,
            Color::AMBER,
        );
        bx += deliv_w + 4.0;

        let ref_lbl = format!("REF:{}", self.profile.reference.label());
        let max_ref_chars = [
            insigh_lint::ReferenceProfile::Commercial45,
            insigh_lint::ReferenceProfile::BassHeavy,
            insigh_lint::ReferenceProfile::BandRock,
            insigh_lint::ReferenceProfile::AcousticOrchestral,
        ]
        .iter()
        .map(|p| p.label().len())
        .max()
        .unwrap_or(15)
            + 4;
        let ref_w = max_ref_chars as f32 * 6.0 + 16.0;
        let ref_r = Rect::new(bx, by, ref_w, bh);
        match d.cycle_button(ref_r, &ref_lbl) {
            1 => {
                self.profile.reference = self.profile.reference.next();
                actions.profile_changed = Some(self.profile);
            }
            -1 => {
                self.profile.reference = self.profile.reference.prev();
                actions.profile_changed = Some(self.profile);
            }
            _ => {}
        }
        help.topic_live(
            ref_r,
            HelpTopic::StoryReference,
            Some(format!("{:.1} dB/oct", self.profile.reference.target_tilt_db_per_oct())),
            None,
            Color::GREEN,
        );

        // Right-aligned LIVE timer + EXPORT JSON + RESET buttons
        let reset_r = Rect::new(bar.x + bar.w - 42.0, by, 36.0, bh);
        let export_r = Rect::new(reset_r.x - 48.0, by, 44.0, bh);
        if d.button(export_r, "JSON") {
            actions.export_json = true;
        }
        help.topic(export_r, HelpTopic::StoryExportJson, Color::CYAN);
        if d.button(reset_r, "RST") {
            actions.reset_take = true;
        }
        help.topic(reset_r, HelpTopic::StoryReset, Color::AMBER);

        if show_keycaps {
            draw_keycap(d, r_15s, "6", Color::CYAN);
            draw_keycap(d, r_30s, "7", Color::CYAN);
            draw_keycap(d, r_2m, "8", Color::CYAN);
            draw_keycap(d, r_all, "9", Color::CYAN);
            draw_keycap(d, deliv_r, "D", Color::AMBER);
            draw_keycap(d, ref_r, "T", Color::GREEN);
            draw_keycap(d, export_r, "E", Color::CYAN);
            draw_keycap(d, reset_r, "R", Color::AMBER);
        }

        let content = Rect::new(plot.x, plot.y + bar_h + 1.0, plot.w, (plot.h - bar_h - 1.0).max(100.0));
        let total_s = (self.waves.len() as f32 * 0.01).max(self.slots.len() as f32 * 0.1);

        let live_lbl = if paused {
            format!("PAUSED {}", fmt_time(total_s))
        } else if total_s > 0.0 {
            format!("LIVE {}", fmt_time(total_s))
        } else {
            "LIVE 0:00".to_owned()
        };
        let live_x = export_r.x - live_lbl.len() as f32 * 6.0 - 8.0;
        if live_x > bx + ref_w + 4.0 {
            let live_col = if paused { Color::AMBER } else { Color::GREEN };
            d.draw_text(&live_lbl, live_x, by + 4.0, 8.0, live_col);
            help.topic_live(
                Rect::new(live_x - 3.0, by, live_lbl.len() as f32 * 6.0 + 6.0, bh),
                HelpTopic::StoryLiveClock,
                Some(if paused { "PAUSED".to_owned() } else { "LIVE".to_owned() }),
                None,
                live_col,
            );
        }

        // Smooth continuous scroll clock: irons out 10 ms worker packet vs 60 FPS render cadence.
        if paused || total_s < self.display_time_s || (total_s - self.display_time_s) > 0.35 {
            self.display_time_s = total_s;
        } else {
            self.display_time_s += (total_s - self.display_time_s) * 0.28;
        }
        let scroll_now = self.display_time_s;

        // Visible time span [t_start, t_end]:
        // In scrolling windows (15S / 30S / 2M / wheel-zoom), pin NOW to the right edge so audio
        // visibly streams in right-to-left from the very first 10 ms!
        let (t_start, t_end, max_pan) = if let Some(win_s) = self.custom_window_s.or_else(|| self.window.seconds()) {
            let span_s = win_s.max(3.0);
            let max_p = (scroll_now - span_s).max(0.0);
            if !paused {
                self.pan_offset_s = 0.0;
            } else {
                self.pan_offset_s = self.pan_offset_s.clamp(0.0, max_p);
            }
            let te = scroll_now - self.pan_offset_s;
            let ts = te - span_s; // may be negative while filling the first window -> right-aligned stream!
            (ts, te, max_p)
        } else {
            self.pan_offset_s = 0.0;
            (0.0, scroll_now.max(1.0), 0.0)
        };
        let t_span = (t_end - t_start).max(0.1);
        let span_s = t_span;

        // Layout heights
        let sec_h = 15.0;
        let lanes_total_h = (content.h * 0.72).clamp(160.0, content.h - 68.0);
        let wave_h = lanes_total_h * 0.28;
        let loud_h = lanes_total_h * 0.28;
        let dyn_h = lanes_total_h * 0.14;
        let tone_h = lanes_total_h * 0.15;
        let stereo_h = (lanes_total_h - sec_h - wave_h - loud_h - dyn_h - tone_h).max(22.0);

        let mut y = content.y;
        let r_sec = Rect::new(content.x, y, content.w, sec_h);
        y += sec_h + 1.0;
        let r_wave = Rect::new(content.x, y, content.w, wave_h);
        y += wave_h + 1.0;
        let r_loud = Rect::new(content.x, y, content.w, loud_h);
        y += loud_h + 1.0;
        let r_dyn = Rect::new(content.x, y, content.w, dyn_h);
        y += dyn_h + 1.0;
        let r_tone = Rect::new(content.x, y, content.w, tone_h);
        y += tone_h + 1.0;
        let r_stereo = Rect::new(content.x, y, content.w, stereo_h);
        y += stereo_h + 2.0;
        let r_list = Rect::new(content.x, y, content.w, (content.y + content.h - y).max(40.0));

        let lanes_rect = Rect::new(content.x, r_sec.y, content.w, (r_stereo.y + r_stereo.h) - r_sec.y);

        // Mouse wheel zoom & paused drag-pan inside lanes_rect
        let mouse = d.mouse();
        if lanes_rect.contains(mouse) {
            if d.input.wheel != 0.0 {
                let factor = if d.input.wheel > 0.0 { 0.8 } else { 1.25 };
                let next = (span_s * factor).clamp(5.0, total_s.max(30.0));
                self.custom_window_s = Some(next);
            }
            if paused && d.input.left_pressed {
                self.panning = true;
            }
        }
        if !d.is_mouse_down(MouseButton::Left) {
            self.panning = false;
        }
        if self.panning && paused {
            let dx = d.input.delta().x;
            let dt = (dx / lanes_rect.w.max(1.0)) * t_span;
            self.pan_offset_s = (self.pan_offset_s + dt).clamp(0.0, max_pan);
        }

        let time_to_x = |t: f32| -> f32 {
            content.x + ((t - t_start) / t_span).clamp(0.0, 1.0) * content.w
        };

        // --- 1. Section strip ---
        d.draw_rectangle_rec(r_sec, Color::rgb(15, 17, 24));
        for sec in &self.report.sections {
            if sec.t1 < t_start || sec.t0 > t_end {
                continue;
            }
            let x0 = time_to_x(sec.t0.max(t_start));
            let x1 = time_to_x(sec.t1.min(t_end));
            let sw = (x1 - x0).max(1.0);
            let col = match sec.tier {
                EnergyTier::Quiet => Color::rgba(56, 110, 165, 95),
                EnergyTier::Build => Color::rgba(58, 175, 155, 105),
                EnergyTier::Full => Color::rgba(215, 160, 52, 115),
                EnergyTier::Peak => Color::rgba(225, 82, 74, 125),
            };
            d.draw_rectangle_rec(Rect::new(x0, r_sec.y, sw - 1.0, r_sec.h), col);
            if sw > 36.0 {
                let lbl = format!("{} {}", sec.label, sec.tier.label());
                d.draw_text(&lbl, x0 + 4.0, r_sec.y + 4.0, 8.0, Color::TEXT);
            }
        }
        d.draw_line_ex(Vec2::new(r_sec.x, r_sec.y + r_sec.h), Vec2::new(r_sec.x + r_sec.w, r_sec.y + r_sec.h), 1.0, hairline);
        help.topic_live(
            r_sec,
            HelpTopic::StorySectionStrip,
            Some(format!("{} SEC", self.report.sections.len())),
            None,
            Color::AMBER,
        );

        // --- 2. Waveform lane (world-index-aligned dual-layer peak + body ribbon; zero scroll twitch) ---
        d.draw_rectangle_rec(r_wave, lane_bg);
        let wmid = r_wave.y + r_wave.h * 0.5;
        d.draw_line_ex(Vec2::new(r_wave.x, wmid), Vec2::new(r_wave.x + r_wave.w, wmid), 1.0, Color::rgb(24, 28, 36));
        let wave_start = ((t_start.max(0.0) * 100.0).floor() as usize).min(self.waves.len());
        let wave_end = ((t_end.max(0.0) * 100.0).ceil() as usize).min(self.waves.len());
        if wave_end > wave_start + 1 {
            // Pick a stable integer bucket stride based ONLY on zoom span & pixel width
            // (never on visible_waves), then align every bucket to world wave indices `b * stride`.
            // Result: historical peaks NEVER shift buckets or change height while scrolling!
            let raw_stride = ((t_span * 100.0) / (r_wave.w / 2.5).max(16.0)).ceil().max(1.0) as usize;
            const STRIDES: &[usize] = &[1, 2, 3, 4, 6, 8, 12, 16, 24, 32, 48, 64, 96, 128, 192, 256];
            let stride = STRIDES.iter().copied().find(|&s| s >= raw_stride).unwrap_or(raw_stride);

            let b_start = (wave_start / stride).saturating_sub(1);
            let total_buckets = self.waves.len().div_ceil(stride);
            let b_end = (wave_end.div_ceil(stride) + 1).min(total_buckets);
            let nb = b_end.saturating_sub(b_start);
            if nb >= 2 {
                let half_h = r_wave.h * 0.46;
                let mut hi_pk = Vec::with_capacity(nb);
                let mut lo_pk = Vec::with_capacity(nb);
                let mut hi_bd = Vec::with_capacity(nb);
                let mut lo_bd = Vec::with_capacity(nb);
                let mut xs = Vec::with_capacity(nb);

                for b in b_start..b_end {
                    let i0 = b * stride;
                    let i1 = ((b + 1) * stride).min(self.waves.len());
                    if i0 >= i1 {
                        continue;
                    }
                    let mut pk_hi = 0.0f32;
                    let mut pk_lo = 0.0f32;
                    let mut sum_hi = 0.0f32;
                    let mut sum_lo = 0.0f32;
                    let cnt = (i1 - i0) as f32;
                    for wp in &self.waves[i0..i1] {
                        let p_hi = wp.max[0].max(wp.max[1]).clamp(0.0, 1.0);
                        let p_lo = (-wp.min[0].min(wp.min[1])).clamp(0.0, 1.0);
                        if p_hi > pk_hi { pk_hi = p_hi; }
                        if p_lo > pk_lo { pk_lo = p_lo; }
                        sum_hi += p_hi;
                        sum_lo += p_lo;
                    }
                    let t_mid = (i0 as f32 + (i1 - i0) as f32 * 0.5) * 0.01;
                    xs.push(time_to_x(t_mid));
                    hi_pk.push(pk_hi);
                    lo_pk.push(pk_lo);
                    hi_bd.push((sum_hi / cnt) * 0.88);
                    lo_bd.push((sum_lo / cnt) * 0.88);
                }

                // Single world-aligned 3-tap smoothing pass keeps curves organic & 100% scroll-invariant
                let m = xs.len();
                if m >= 3 {
                    let smooth_once = |v: &mut [f32]| {
                        let mut tmp = v.to_vec();
                        for i in 1..(v.len() - 1) {
                            tmp[i] = 0.20 * v[i - 1] + 0.60 * v[i] + 0.20 * v[i + 1];
                        }
                        v.copy_from_slice(&tmp);
                    };
                    smooth_once(&mut hi_pk);
                    smooth_once(&mut lo_pk);
                    smooth_once(&mut hi_bd);
                    smooth_once(&mut lo_bd);
                }

                self.pts_a.clear();
                self.pts_b.clear();
                self.pts_c.clear();
                self.pts_d.clear();
                for i in 0..m {
                    let b = b_start + i;
                    let i0 = b * stride;
                    let i1 = ((b + 1) * stride).min(self.waves.len());
                    let t_mid = (i0 as f32 + (i1 - i0) as f32 * 0.5) * 0.01;
                    if t_mid < t_start || t_mid > t_end {
                        continue;
                    }
                    let x = xs[i];
                    self.pts_a.push(Vec2::new(x, wmid - hi_pk[i] * half_h));
                    self.pts_b.push(Vec2::new(x, wmid + lo_pk[i] * half_h));
                    self.pts_c.push(Vec2::new(x, wmid - hi_bd[i] * half_h));
                    self.pts_d.push(Vec2::new(x, wmid + lo_bd[i] * half_h));
                }
                if self.pts_a.len() >= 2 {
                    // Outer peak halo
                    let peak_hi = Color::rgba(56, 178, 224, 58);
                    let peak_mid = Color::rgba(32, 92, 134, 18);
                    // Inner dense body
                    let body_hi = Color::rgba(82, 208, 245, 135);
                    let body_mid = Color::rgba(46, 132, 182, 48);
                    let edge_col = Color::rgba(128, 226, 252, 195);

                    d.draw_filled_curve(&self.pts_a, wmid, peak_hi, peak_mid);
                    d.draw_filled_curve(&self.pts_b, wmid, peak_hi, peak_mid);
                    d.draw_filled_curve(&self.pts_c, wmid, body_hi, body_mid);
                    d.draw_filled_curve(&self.pts_d, wmid, body_hi, body_mid);
                    d.draw_line_strip(&self.pts_a, 1.1, edge_col);
                    d.draw_line_strip(&self.pts_b, 1.1, edge_col);
                }
            }
        }
        // Event ticks on waveform: red for clips/overs, amber for clicks
        let slot_start = ((t_start.max(0.0) * 10.0).floor() as usize).min(self.slots.len());
        let slot_end = ((t_end.max(0.0) * 10.0).ceil() as usize).min(self.slots.len());
        let vis_slots = &self.slots[slot_start..slot_end];
        for (k, sl) in vis_slots.iter().enumerate() {
            let t = (slot_start + k) as f32 * 0.1;
            let x = time_to_x(t);
            if sl.clips > 0 || sl.overs > 0 {
                d.draw_line_ex(Vec2::new(x, r_wave.y), Vec2::new(x, r_wave.y + r_wave.h), 1.5, Color::rgba(240, 72, 72, 220));
            } else if sl.clicks > 0 {
                d.draw_line_ex(Vec2::new(x, r_wave.y), Vec2::new(x, r_wave.y + r_wave.h), 1.0, Color::rgba(245, 190, 65, 200));
            }
        }
        d.draw_text("WAVE", r_wave.x + 4.0, r_wave.y + 3.0, 8.0, Color::MUTED);
        d.draw_line_ex(Vec2::new(r_wave.x, r_wave.y + r_wave.h), Vec2::new(r_wave.x + r_wave.w, r_wave.y + r_wave.h), 1.0, hairline);
        help.topic(r_wave, HelpTopic::StoryWaveLane, Color::CYAN);

        // --- 3. Loudness lane (M thin, S bold cyan, I gold, target line) ---
        d.draw_rectangle_rec(r_loud, lane_bg);
        let lufs_to_y = |lufs: f32| -> f32 {
            let n = ((lufs - (-42.0)) / 42.0).clamp(0.0, 1.0);
            r_loud.y + r_loud.h * (1.0 - n)
        };
        // Target line
        let tgt = self.profile.delivery.target_lufs();
        let ty = lufs_to_y(tgt);
        d.draw_line_ex(Vec2::new(r_loud.x, ty), Vec2::new(r_loud.x + r_loud.w, ty), 1.0, Color::rgba(245, 190, 65, 145));
        if vis_slots.len() >= 2 {
            self.pts_a.clear();
            self.pts_b.clear();
            self.pts_c.clear();
            let stride = (vis_slots.len() / 360).max(1);
            for (k, sl) in vis_slots.iter().enumerate().step_by(stride) {
                let t = (slot_start + k) as f32 * 0.1;
                let x = time_to_x(t);
                if sl.m_lufs.is_finite() {
                    self.pts_a.push(Vec2::new(x, lufs_to_y(sl.m_lufs)));
                }
                if sl.s_lufs.is_finite() {
                    self.pts_b.push(Vec2::new(x, lufs_to_y(sl.s_lufs)));
                }
                if sl.i_lufs.is_finite() {
                    self.pts_c.push(Vec2::new(x, lufs_to_y(sl.i_lufs)));
                }
            }
            if self.pts_a.len() >= 2 {
                d.draw_line_strip(&self.pts_a, 1.0, Color::rgba(110, 150, 190, 95));
            }
            if self.pts_b.len() >= 2 {
                d.draw_filled_curve(
                    &self.pts_b,
                    r_loud.y + r_loud.h - 1.0,
                    Color::rgba(56, 200, 235, 52),
                    Color::rgba(12, 14, 19, 4),
                );
                d.draw_line_strip(&self.pts_b, 1.5, Color::CYAN);
            }
            if self.pts_c.len() >= 2 {
                d.draw_line_strip(&self.pts_c, 1.2, Color::AMBER);
            }
        }
        d.draw_text("LUFS M/S/I", r_loud.x + 4.0, r_loud.y + 3.0, 8.0, Color::MUTED);
        d.draw_text(&format!("TGT {tgt:.0}"), r_loud.x + r_loud.w - 48.0, (ty - 9.0).max(r_loud.y + 2.0), 8.0, Color::AMBER);
        d.draw_line_ex(Vec2::new(r_loud.x, r_loud.y + r_loud.h), Vec2::new(r_loud.x + r_loud.w, r_loud.y + r_loud.h), 1.0, hairline);
        let loud_badge = if self.report.summary.integrated_lufs.is_finite() {
            Some(format!("I {:+.1} LUFS", self.report.summary.integrated_lufs))
        } else {
            None
        };
        let loud_quip = if self.report.summary.integrated_lufs.is_finite()
            && self.report.summary.integrated_lufs > tgt + 2.5
        {
            Some(format!(
                "+{:.1} dB past target - Spotify normalization is about to humble this.",
                self.report.summary.integrated_lufs - tgt
            ))
        } else {
            None
        };
        help.topic_live(r_loud, HelpTopic::StoryLoudnessLane, loud_badge, loud_quip, Color::CYAN);

        // --- 4. Dynamics lane (PSR over Dynameter zones: <6 red, 6-8 amber, 8-12 green, >12 cyan) ---
        d.draw_rectangle_rec(r_dyn, lane_bg);
        let psr_to_y = |psr: f32| -> f32 {
            let n = ((psr - 4.0) / 14.0).clamp(0.0, 1.0);
            r_dyn.y + r_dyn.h * (1.0 - n)
        };
        let y8 = psr_to_y(8.0);
        let y6 = psr_to_y(6.0);
        d.draw_rectangle_rec(Rect::new(r_dyn.x, y6, r_dyn.w, (r_dyn.y + r_dyn.h - y6).max(0.0)), Color::rgba(240, 72, 72, 32));
        d.draw_rectangle_rec(Rect::new(r_dyn.x, y8, r_dyn.w, (y6 - y8).max(0.0)), Color::rgba(245, 190, 65, 24));
        d.draw_line_ex(Vec2::new(r_dyn.x, y8), Vec2::new(r_dyn.x + r_dyn.w, y8), 1.0, Color::rgba(245, 190, 65, 90));
        if vis_slots.len() >= 2 {
            self.pts_a.clear();
            let stride = (vis_slots.len() / 360).max(1);
            for (k, sl) in vis_slots.iter().enumerate().step_by(stride) {
                if sl.psr_db.is_finite() {
                    let t = (slot_start + k) as f32 * 0.1;
                    self.pts_a.push(Vec2::new(time_to_x(t), psr_to_y(sl.psr_db)));
                }
            }
            if self.pts_a.len() >= 2 {
                d.draw_line_strip(&self.pts_a, 1.3, Color::GREEN);
            }
        }
        d.draw_text("PSR", r_dyn.x + 4.0, r_dyn.y + 3.0, 8.0, Color::MUTED);
        d.draw_line_ex(Vec2::new(r_dyn.x, r_dyn.y + r_dyn.h), Vec2::new(r_dyn.x + r_dyn.w, r_dyn.y + r_dyn.h), 1.0, hairline);
        let last_psr = self.slots.last().map(|s| s.psr_db).unwrap_or(f32::NAN);
        let (psr_badge, psr_quip, psr_col) = if last_psr.is_finite() {
            if last_psr < 6.0 {
                (
                    Some(format!("{last_psr:.1} dB")),
                    Some("Certified Sosig waveform! Back off the limiter so the snare survives.".to_owned()),
                    Color::RED,
                )
            } else if last_psr < 8.0 {
                (
                    Some(format!("{last_psr:.1} dB")),
                    Some("Heavy club density - loud, just don't fry everyone's ears.".to_owned()),
                    Color::AMBER,
                )
            } else {
                (
                    Some(format!("{last_psr:.1} dB")),
                    Some("Clean punch, actual transients! Rare bedroom producer W.".to_owned()),
                    Color::GREEN,
                )
            }
        } else {
            (None, None, Color::GREEN)
        };
        help.topic_live(r_dyn, HelpTopic::StoryPsrLane, psr_badge, psr_quip, psr_col);

        // --- 5. Timbre / Spectral Centroid curve (artistic brightness & warmth flow, using active palette) ---
        d.draw_rectangle_rec(r_tone, lane_bg);
        if vis_slots.len() >= 2 {
            self.pts_a.clear();
            let stride = (vis_slots.len() / 360).max(1);
            for (k, sl) in vis_slots.iter().enumerate().step_by(stride) {
                if !sl.is_silent && sl.centroid_hz > 20.0 {
                    let t = (slot_start + k) as f32 * 0.1;
                    let norm = ((sl.centroid_hz.ln() - 120.0_f32.ln())
                        / (8_000.0_f32.ln() - 120.0_f32.ln()))
                    .clamp(0.0, 1.0);
                    let py = r_tone.y + r_tone.h * (1.0 - norm);
                    self.pts_a.push(Vec2::new(time_to_x(t), py));
                }
            }
            if self.pts_a.len() >= 2 {
                let acc = palette.accent();
                d.draw_filled_curve(
                    &self.pts_a,
                    r_tone.y + r_tone.h - 1.0,
                    Color::rgba(acc.r, acc.g, acc.b, 64),
                    Color::rgba(12, 14, 19, 6),
                );
                d.draw_line_strip(&self.pts_a, 1.3, acc);
            }
        }
        d.draw_text("TIMBRE", r_tone.x + 4.0, r_tone.y + 3.0, 8.0, Color::MUTED);
        d.draw_line_ex(Vec2::new(r_tone.x, r_tone.y + r_tone.h), Vec2::new(r_tone.x + r_tone.w, r_tone.y + r_tone.h), 1.0, hairline);
        let last_cent = self.slots.last().map(|s| s.centroid_hz).unwrap_or(0.0);
        let cent_badge = if last_cent > 20.0 {
            Some(format!("{last_cent:.0} Hz"))
        } else {
            None
        };
        help.topic_live(r_tone, HelpTopic::StoryTimbreLane, cent_badge, None, palette.accent());

        // --- 6. Stereo lane (full-band + low-end <150 Hz correlation) ---
        d.draw_rectangle_rec(r_stereo, lane_bg);
        let corr_to_y = |c: f32| -> f32 {
            let n = ((c.clamp(-1.0, 1.0) + 1.0) * 0.5).clamp(0.0, 1.0);
            r_stereo.y + r_stereo.h * (1.0 - n)
        };
        let y0 = corr_to_y(0.0);
        d.draw_rectangle_rec(Rect::new(r_stereo.x, y0, r_stereo.w, (r_stereo.y + r_stereo.h - y0).max(0.0)), Color::rgba(240, 72, 72, 30));
        d.draw_line_ex(Vec2::new(r_stereo.x, y0), Vec2::new(r_stereo.x + r_stereo.w, y0), 1.0, Color::rgb(42, 46, 56));
        if vis_slots.len() >= 2 {
            self.pts_a.clear();
            self.pts_b.clear();
            let stride = (vis_slots.len() / 360).max(1);
            for (k, sl) in vis_slots.iter().enumerate().step_by(stride) {
                let t = (slot_start + k) as f32 * 0.1;
                let x = time_to_x(t);
                self.pts_a.push(Vec2::new(x, corr_to_y(sl.corr)));
                self.pts_b.push(Vec2::new(x, corr_to_y(sl.corr_low)));
            }
            if self.pts_a.len() >= 2 {
                d.draw_line_strip(&self.pts_a, 1.2, Color::GREEN);
            }
            if self.pts_b.len() >= 2 {
                d.draw_line_strip(&self.pts_b, 1.1, Color::AMBER);
            }
        }
        d.draw_text("CORR/LOW", r_stereo.x + 4.0, r_stereo.y + 3.0, 8.0, Color::MUTED);
        d.draw_line_ex(Vec2::new(r_stereo.x, r_stereo.y + r_stereo.h), Vec2::new(r_stereo.x + r_stereo.w, r_stereo.y + r_stereo.h), 1.0, hairline);
        let (st_badge, st_quip, st_col) = if let Some(sl) = self.slots.last() {
            if sl.corr < 0.0 || sl.corr_low < 0.2 {
                (
                    Some(format!("C{:+.2} L{:+.2}", sl.corr, sl.corr_low)),
                    Some("Phase crime! Mono club PA or JBL Flip is going to delete this.".to_owned()),
                    Color::RED,
                )
            } else {
                (
                    Some(format!("C{:+.2} L{:+.2}", sl.corr, sl.corr_low)),
                    None,
                    Color::GREEN,
                )
            }
        } else {
            (None, None, Color::GREEN)
        };
        help.topic_live(r_stereo, HelpTopic::StoryStereoLane, st_badge, st_quip, st_col);

        // Highlight span from hovered finding/story row across all lanes
        if let Some((ht0, ht1)) = self.highlight_span {
            if ht1 >= t_start && ht0 <= t_end {
                let hx0 = time_to_x(ht0.max(t_start));
                let hx1 = time_to_x(ht1.min(t_end)).max(hx0 + 3.0);
                d.draw_rectangle_rec(
                    Rect::new(hx0, lanes_rect.y, hx1 - hx0, lanes_rect.h),
                    Color::rgba(245, 190, 65, 36),
                );
                d.draw_line_ex(Vec2::new(hx0, lanes_rect.y), Vec2::new(hx0, lanes_rect.y + lanes_rect.h), 1.0, Color::AMBER);
            }
        }

        // Live right-edge playhead cursor
        if !paused && total_s > 0.0 {
            let px = time_to_x(total_s);
            d.draw_line_ex(
                Vec2::new(px, lanes_rect.y),
                Vec2::new(px, lanes_rect.y + lanes_rect.h),
                1.5,
                Color::rgba(56, 200, 235, 190),
            );
        }

        // Crosshair readout when hovering lanes
        if lanes_rect.contains(mouse) && !self.slots.is_empty() {
            let u = ((mouse.x - lanes_rect.x) / lanes_rect.w.max(1.0)).clamp(0.0, 1.0);
            let t_cur = (t_start + u * t_span).max(0.0);
            let s_idx = ((t_cur * 10.0).round() as usize).min(self.slots.len() - 1);
            let sl = &self.slots[s_idx];
            d.draw_line_ex(
                Vec2::new(mouse.x, lanes_rect.y),
                Vec2::new(mouse.x, lanes_rect.y + lanes_rect.h),
                1.0,
                Color::rgba(230, 236, 248, 120),
            );
            let readout = format!(
                "{} S{:+.1} TP{:+.1} PSR{:.1} C{:+.2}",
                fmt_time(t_cur),
                if sl.s_lufs.is_finite() { sl.s_lufs } else { -99.0 },
                if sl.tp_db.is_finite() { sl.tp_db } else { -99.0 },
                if sl.psr_db.is_finite() { sl.psr_db } else { 0.0 },
                sl.corr,
            );
            let rw = readout.len() as f32 * 6.0 + 10.0;
            let rx_box = (mouse.x + 8.0).min(lanes_rect.x + lanes_rect.w - rw - 4.0);
            let ry_box = r_wave.y + 4.0;
            let readout_box = Rect::new(rx_box, ry_box, rw, 15.0);
            d.draw_rectangle_rec(readout_box, Color::rgba(14, 16, 22, 230));
            d.draw_text(&readout, rx_box + 5.0, ry_box + 4.0, 8.0, palette.accent());
            help.avoid(readout_box);
        }

        // --- 7. Bottom Findings / Story list ---
        d.draw_rectangle_rec(r_list, d.theme.bg);
        help.topic(r_list, HelpTopic::StoryDrawerPanel, Color::CYAN);
        let hdr_y = r_list.y + 3.0;
        let (nf, nw, ni) = self.report.severity_counts();
        let f_lbl = format!("FINDINGS {}F {}W {}I", nf, nw, ni);
        let (f_tw, _) = d.measure_text(&f_lbl, 10.0);
        // Minimum width fits "FINDINGS 00F 00W 00I" comfortably so the tab never jitters.
        let f_w = (f_tw + 16.0).max(148.0);
        let f_tab = Rect::new(r_list.x + 6.0, hdr_y, f_w, 20.0);
        if d.tab(f_tab, &f_lbl, !self.show_story) {
            self.show_story = false;
            self.list_scroll = 0;
        }
        help.topic(f_tab, HelpTopic::StoryFindingsTab, Color::CYAN);
        let s_tab = Rect::new(r_list.x + 10.0 + f_w, hdr_y, 58.0, 20.0);
        if d.tab(s_tab, "STORY", self.show_story) {
            self.show_story = true;
            self.list_scroll = 0;
        }
        help.topic(s_tab, HelpTopic::StoryNarrativeTab, Color::CYAN);
        if show_keycaps {
            draw_keycap(d, f_tab, "N", Color::CYAN);
        }
        if let Some(path) = &self.last_export_path {
            let short = path.rsplit(['/', '\\']).next().unwrap_or(path);
            let msg = format!("SAVED: {short}");
            d.draw_text(&msg, r_list.x + r_list.w - msg.len() as f32 * 6.0 - 8.0, hdr_y + 6.0, 8.0, Color::GREEN);
        }

        let list_body = Rect::new(r_list.x, r_list.y + 26.0, r_list.w, (r_list.h - 26.0).max(16.0));
        let row_h = 14.0;
        let max_rows = (list_body.h / row_h).floor().max(1.0) as usize;

        if list_body.contains(mouse) && d.input.wheel != 0.0 {
            if d.input.wheel < 0.0 {
                self.list_scroll = self.list_scroll.saturating_add(1);
            } else {
                self.list_scroll = self.list_scroll.saturating_sub(1);
            }
        }

        self.highlight_span = self
            .selected_finding
            .and_then(|idx| self.report.findings.get(idx))
            .map(|f| (f.t0, f.t1));
        if !self.show_story {
            // Collapsible category-grouped findings list (keeps overview compact & scannable)
            enum ListRow<'a> {
                Cat(RuleCategory, usize, usize, usize), // (cat, fails, warns, infos)
                Item(&'a insigh_lint::Finding),
            }
            let mut rows: Vec<ListRow<'_>> = Vec::with_capacity(25);
            for cat in RuleCategory::ALL {
                let mut cf = 0;
                let mut cw = 0;
                let mut ci = 0;
                for f in &self.report.findings {
                    if f.rule.category() == cat {
                        match f.severity {
                            Severity::Fail => cf += 1,
                            Severity::Warn => cw += 1,
                            Severity::Info => ci += 1,
                        }
                    }
                }
                rows.push(ListRow::Cat(cat, cf, cw, ci));
                if self.cat_expanded[cat.index()] {
                    for f in &self.report.findings {
                        if f.rule.category() == cat {
                            rows.push(ListRow::Item(f));
                        }
                    }
                }
            }
            let total = rows.len();
            if self.list_scroll >= total {
                self.list_scroll = total.saturating_sub(1);
            }
            for (vi, row) in rows.iter().skip(self.list_scroll).take(max_rows).enumerate() {
                let ry = list_body.y + vi as f32 * row_h;
                let row_r = Rect::new(list_body.x + 4.0, ry, list_body.w - 8.0, row_h);
                match *row {
                    ListRow::Cat(cat, cf, cw, ci) => {
                        let hovered = row_r.contains(mouse);
                        d.draw_rectangle_rec(
                            row_r,
                            if hovered {
                                Color::rgb(26, 30, 40)
                            } else {
                                Color::rgb(17, 19, 26)
                            },
                        );
                        if hovered && d.input.left_pressed {
                            let idx = cat.index();
                            self.cat_expanded[idx] = !self.cat_expanded[idx];
                        }
                        let dot_c = if cf > 0 {
                            Color::RED
                        } else if cw > 0 {
                            Color::AMBER
                        } else if ci > 0 {
                            Color::CYAN
                        } else {
                            Color::GREEN
                        };
                        d.draw_rectangle_rec(Rect::new(row_r.x + 2.0, ry + 3.0, 6.0, 6.0), dot_c);
                        let arrow = if self.cat_expanded[cat.index()] { "V" } else { ">" };
                        let status = if cf == 0 && cw == 0 && ci == 0 {
                            "OK".to_owned()
                        } else {
                            format!("{cf}F {cw}W {ci}I")
                        };
                        let hdr = format!("[{arrow}] {}  ({status})", cat.label());
                        d.draw_text(&hdr, row_r.x + 12.0, ry + 3.0, 8.0, Color::TEXT);
                        help.topic_live(
                            row_r,
                            HelpTopic::StoryRuleCategory(cat),
                            Some(status),
                            None,
                            dot_c,
                        );
                    }
                    ListRow::Item(f) => {
                        if row_r.contains(mouse) {
                            d.draw_rectangle_rec(row_r, Color::rgba(255, 255, 255, 16));
                            self.highlight_span = Some((f.t0, f.t1));
                        }
                        let st = match f.severity {
                            Severity::Fail => CheckStatus::Fail,
                            Severity::Warn => CheckStatus::Warn,
                            Severity::Info => CheckStatus::Info,
                        };
                        help.rule(
                            row_r,
                            f.rule,
                            st,
                            Some(format!("At {}: {}", fmt_time(f.t0), f.msg)),
                        );
                        let dot_c = match f.severity {
                            Severity::Fail => Color::RED,
                            Severity::Warn => Color::AMBER,
                            Severity::Info => Color::CYAN,
                        };
                        d.draw_rectangle_rec(Rect::new(row_r.x + 12.0, ry + 3.0, 5.0, 5.0), dot_c);
                        let line = format!("{} {} {}", fmt_time(f.t0), f.rule.code(), f.msg);
                        let max_chars = ((row_r.w - 26.0) / 6.0).max(10.0) as usize;
                        let clipped = if line.len() > max_chars { &line[..max_chars] } else { &line };
                        d.draw_text(clipped, row_r.x + 21.0, ry + 3.0, 8.0, Color::TEXT);
                    }
                }
            }
        } else {
            let total = self.report.story.len();
            if self.list_scroll >= total {
                self.list_scroll = total.saturating_sub(1);
            }
            for (vi, line) in self.report.story.iter().skip(self.list_scroll).take(max_rows).enumerate() {
                let ry = list_body.y + vi as f32 * row_h;
                let row_r = Rect::new(list_body.x + 4.0, ry, list_body.w - 8.0, row_h);
                if row_r.contains(mouse) {
                    d.draw_rectangle_rec(row_r, Color::rgba(255, 255, 255, 16));
                    self.highlight_span = Some((line.t, (line.t + 4.0).min(total_s)));
                }
                let col = match line.severity {
                    Severity::Fail => Color::RED,
                    Severity::Warn => Color::AMBER,
                    Severity::Info => Color::CYAN,
                };
                d.draw_rectangle_rec(Rect::new(row_r.x + 2.0, ry + 3.0, 6.0, 6.0), col);
                let max_chars = ((row_r.w - 16.0) / 6.0).max(10.0) as usize;
                let clipped = if line.text.len() > max_chars { &line.text[..max_chars] } else { &line.text };
                d.draw_text(clipped, row_r.x + 12.0, ry + 3.0, 8.0, Color::TEXT);
            }
        }

        actions
    }

    /// Render the STORY right rail: loudness + normalization gain, 6-band tonal balance bars,
    /// compact vectorscope + full/low-end correlation, and 20-rule scorecard.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_rail(
        &self,
        d: &mut Draw,
        rx: f32,
        body_y: f32,
        rw: f32,
        w: f32,
        h: f32,
        hairline: Color,
        snapshot: &AnalysisSnapshot,
        vec_pts: &[Vec2],
        help: &mut HelpTracker,
    ) {
        let pad = 10.0;
        let sum = &self.report.summary;
        let deliv = self.profile.delivery;
        let mut y = body_y + 8.0;
        let loud_sec_y0 = body_y;

        // 1. Loudness + normalization readout
        let i_val = if sum.integrated_lufs.is_finite() {
            sum.integrated_lufs
        } else {
            snapshot.loudness.integrated_lufs
        };
        let i_str = if i_val.is_finite() {
            format!("I {i_val:+5.1}")
        } else {
            "I  -INF".to_owned()
        };
        d.draw_text(&i_str, rx + pad, y, 16.0, Color::CYAN);
        y += 20.0;

        if i_val.is_finite() {
            let norm = deliv.target_lufs() - i_val;
            let n_col = if norm.abs() < 1.0 { Color::GREEN } else { Color::AMBER };
            d.draw_text(
                &format!("{} {:+.1} DB", deliv.label(), norm),
                rx + pad,
                y,
                8.0,
                n_col,
            );
        } else {
            d.draw_text(deliv.label(), rx + pad, y, 8.0, Color::MUTED);
        }
        y += 12.0;

        let tp = if sum.max_true_peak_db.is_finite() {
            sum.max_true_peak_db
        } else {
            snapshot.levels.true_peak_max_db
        };
        let tp_ceil = deliv.true_peak_ceiling(i_val);
        let tp_col = if tp.is_finite() && tp > tp_ceil {
            Color::RED
        } else {
            Color::GREEN
        };
        let tp_s = if tp.is_finite() {
            format!("{tp:+5.1}")
        } else {
            " -INF".to_owned()
        };
        d.draw_text(
            &format!("TP{tp_s} DR{:2.0} LRA{:3.1}", sum.dr_score, sum.lra_lu),
            rx + pad,
            y,
            8.0,
            tp_col,
        );
        y += 14.0;
        let loud_panel = Rect::new(rx, loud_sec_y0, (w - rx).max(40.0), y - loud_sec_y0);
        let tp_quip = if tp.is_finite() && tp > tp_ceil {
            Some(format!(
                "It's clipping bro! TP {tp:+.1} > {tp_ceil:+.1} dBTP ceiling."
            ))
        } else {
            None
        };
        help.topic_live(
            loud_panel,
            HelpTopic::StoryRailLoudness,
            if i_val.is_finite() { Some(format!("{i_val:+.1} LUFS")) } else { None },
            tp_quip,
            tp_col,
        );
        d.draw_line_ex(Vec2::new(rx, y), Vec2::new(w, y), 1.0, hairline);
        let eq_sec_y0 = y;
        y += 8.0;

        // 2. Actionable EQ Move Guide (exact dB deltas for Pro-Q or Slave EQ Match; full overlay lives in SPEC)
        d.draw_text(
            &format!("EQ GUIDE  TILT {:.1}", sum.tilt_db_per_oct),
            rx + pad,
            y,
            8.0,
            Color::MUTED,
        );
        y += 12.0;
        let col_w = rw * 0.5;
        for row in 0..3 {
            for col in 0..2 {
                let b = row * 2 + col;
                let corr = (-sum.bands_dev_db[b]).clamp(-6.0, 6.0);
                let col_c = if corr.abs() > 3.0 {
                    Color::AMBER
                } else {
                    Color::CYAN
                };
                let txt = format!("{:<4} {:+4.1}", MACRO_LABELS[b], corr);
                d.draw_text(&txt, rx + pad + col as f32 * col_w, y, 8.0, col_c);
            }
            y += 11.0;
        }
        y += 4.0;
        let eq_panel = Rect::new(rx, eq_sec_y0, (w - rx).max(40.0), y - eq_sec_y0);
        help.topic_live(
            eq_panel,
            HelpTopic::StoryRailEqGuide,
            Some(format!("TILT {:.1}", sum.tilt_db_per_oct)),
            None,
            Color::CYAN,
        );
        d.draw_line_ex(Vec2::new(rx, y), Vec2::new(w, y), 1.0, hairline);
        let sc_sec_y0 = y;
        y += 8.0;

        // 3. 20-rule Lint Scorecard (2 rows x 10 dots)
        let (nf, nw, ni) = self.report.severity_counts();
        let sc_header_col = if nf > 0 { Color::RED } else if nw > 0 { Color::AMBER } else { Color::GREEN };
        let sc_panel_h = 12.0 + 2.0 * (10.0 + 4.0) + 2.0 + 12.0 + 8.0;
        help.topic_live(
            Rect::new(rx, sc_sec_y0, (w - rx).max(40.0), sc_panel_h),
            HelpTopic::StoryRailScorecard,
            Some(format!("{nf}F {nw}W {ni}I")),
            None,
            sc_header_col,
        );
        d.draw_text(
            &format!("LINT 20  {}F {}W {}I", nf, nw, ni),
            rx + pad,
            y,
            8.0,
            sc_header_col,
        );
        y += 12.0;
        let dot_cols = 10usize;
        let dot_w = ((rw - (dot_cols - 1) as f32 * 3.0) / dot_cols as f32).max(8.0);
        let dot_h = 10.0;
        let mouse = d.mouse();
        let mut hovered_rule: Option<&'static str> = None;
        for (idx, sc) in self.report.scorecard.iter().enumerate() {
            let col = idx % dot_cols;
            let row = idx / dot_cols;
            let dx = rx + pad + col as f32 * (dot_w + 3.0);
            let dy = y + row as f32 * (dot_h + 4.0);
            let dr = Rect::new(dx, dy, dot_w, dot_h);
            let c = match sc.status {
                CheckStatus::Pass => Color::GREEN,
                CheckStatus::Info => Color::CYAN,
                CheckStatus::Warn => Color::AMBER,
                CheckStatus::Fail => Color::RED,
            };
            d.draw_rectangle_rec(dr, c);
            help.rule(dr, sc.rule, sc.status, None);
            if dr.contains(mouse) {
                hovered_rule = Some(sc.rule.code());
                d.draw_rectangle_lines(dr, 1.0, Color::WHITE);
            }
        }
        y += 2.0 * (dot_h + 4.0) + 2.0;
        if let Some(code) = hovered_rule {
            d.draw_text(code, rx + pad, y, 8.0, Color::WHITE);
        }
        y += 12.0;
        d.draw_line_ex(Vec2::new(rx, y), Vec2::new(w, y), 1.0, hairline);
        y += 8.0;

        // 4. Compact Vectorscope + Full-band & Low-end correlation bars
        let scope_h = (h - y - 34.0).max(56.0);
        let scope = Rect::new(rx + pad, y, rw, scope_h);
        d.draw_rectangle_rec(scope, d.theme.lane_bg);
        d.draw_rectangle_lines(scope, 1.0, hairline);
        let scx = scope.x + scope.w * 0.5;
        let scy = scope.y + scope.h * 0.5;
        d.draw_line_ex(Vec2::new(scx, scope.y), Vec2::new(scx, scope.y + scope.h), 1.0, Color::rgb(26, 30, 38));
        d.draw_line_ex(Vec2::new(scope.x, scy), Vec2::new(scope.x + scope.w, scy), 1.0, Color::rgb(26, 30, 38));
        d.draw_vector_points(scope, vec_pts, Color::rgba(58, 224, 152, 215));
        help.topic(scope, HelpTopic::StoryRailVectorscope, Color::GREEN);

        let draw_corr = |d: &mut Draw, cy: f32, val: f32, tag: &str| -> (Rect, Color) {
            let bar = Rect::new(rx + pad, cy, rw, 6.0);
            d.draw_rectangle_rec(bar, Color::rgb(16, 18, 24));
            let mx = bar.x + bar.w * 0.5;
            let cx = mx + val.clamp(-1.0, 1.0) * (bar.w * 0.48);
            let col = if val < 0.0 { Color::RED } else if val < 0.5 { Color::AMBER } else { Color::GREEN };
            d.draw_rectangle_rec(Rect::new(cx.min(mx), bar.y + 1.0, (cx - mx).abs().max(2.0), bar.h - 2.0), col);
            d.draw_text(&format!("{tag}{val:+.2}"), bar.x, bar.y + 8.0, 8.0, Color::MUTED);
            (Rect::new(bar.x, bar.y - 1.0, bar.w, 16.0), col)
        };
        let last_low = self.slots.last().map(|s| s.corr_low).unwrap_or(1.0);
        let (c_r, c_col) = draw_corr(d, scope.y + scope.h + 4.0, snapshot.stereo.correlation, "C");
        help.topic_live(
            c_r,
            HelpTopic::StoryRailCorrFull,
            Some(format!("{:+.2}", snapshot.stereo.correlation)),
            if snapshot.stereo.correlation < 0.0 {
                Some("Out-of-phase! Mono fold-down is about to Thanos-snap this.".to_owned())
            } else {
                None
            },
            c_col,
        );
        let (l_r, l_col) = draw_corr(d, scope.y + scope.h + 19.0, last_low, "LOW");
        help.topic_live(
            l_r,
            HelpTopic::StoryRailCorrLow,
            Some(format!("{:+.2}", last_low)),
            if last_low < 0.35 {
                Some("Stereo sub alert! Mono your 808/bass below 120 Hz.".to_owned())
            } else {
                None
            },
            l_col,
        );
    }
}

impl Default for StoryViewState {
    fn default() -> Self {
        Self::new()
    }
}
