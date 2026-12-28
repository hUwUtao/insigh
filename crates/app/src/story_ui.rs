//! STORY tab renderer: linear rolling timeline (waveform, M/S/I loudness, PSR dynamics,
//! 6-band tone ribbon, full/low-end stereo correlation, sections, event markers, findings/story
//! list) plus right-rail tonal-balance bars and 20-rule lint scorecard.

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
        self.list_scroll = 0;
        self.version = u64::MAX;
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
    ) -> StoryActions {
        let mut actions = StoryActions::default();
        let hairline = Color::rgb(30, 34, 44);
        let lane_bg = Color::rgb(12, 14, 19);

        // --- Compact STORY sub-toolbar (22 px) ---
        let bar_h = 22.0;
        let bar = Rect::new(plot.x, plot.y, plot.w, bar_h);
        d.draw_rectangle_rec(bar, Color::rgb(14, 16, 22));
        d.draw_line_ex(
            Vec2::new(bar.x, bar.y + bar_h),
            Vec2::new(bar.x + bar.w, bar.y + bar_h),
            1.0,
            hairline,
        );

        let mut bx = bar.x + 6.0;
        let by = bar.y + 3.0;
        let bh = 16.0;

        if d.tab(Rect::new(bx, by, 30.0, bh), "15S", self.window == TimeWindow::Sec15 && self.custom_window_s.is_none()) {
            self.window = TimeWindow::Sec15;
            self.custom_window_s = None;
            self.pan_offset_s = 0.0;
        }
        bx += 33.0;
        if d.tab(Rect::new(bx, by, 30.0, bh), "30S", self.window == TimeWindow::Sec30 && self.custom_window_s.is_none()) {
            self.window = TimeWindow::Sec30;
            self.custom_window_s = None;
            self.pan_offset_s = 0.0;
        }
        bx += 33.0;
        if d.tab(Rect::new(bx, by, 26.0, bh), "2M", self.window == TimeWindow::Min2 && self.custom_window_s.is_none()) {
            self.window = TimeWindow::Min2;
            self.custom_window_s = None;
            self.pan_offset_s = 0.0;
        }
        bx += 29.0;
        if d.tab(Rect::new(bx, by, 28.0, bh), "ALL", self.window == TimeWindow::All && self.custom_window_s.is_none()) {
            self.window = TimeWindow::All;
            self.custom_window_s = None;
            self.pan_offset_s = 0.0;
        }
        bx += 34.0;

        let deliv_lbl = format!("DLV:{}", self.profile.delivery.label());
        let deliv_w = (deliv_lbl.len() as f32 * 6.0 + 10.0).max(64.0);
        match d.cycle_button(Rect::new(bx, by, deliv_w, bh), &deliv_lbl) {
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
        bx += deliv_w + 4.0;

        let ref_lbl = format!("REF:{}", self.profile.reference.label());
        let ref_w = (ref_lbl.len() as f32 * 6.0 + 10.0).max(92.0);
        match d.cycle_button(Rect::new(bx, by, ref_w, bh), &ref_lbl) {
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

        // Right-aligned LIVE timer + EXPORT JSON + RESET buttons
        let reset_r = Rect::new(bar.x + bar.w - 42.0, by, 36.0, bh);
        let export_r = Rect::new(reset_r.x - 48.0, by, 44.0, bh);
        if d.button(export_r, "JSON") {
            actions.export_json = true;
        }
        if d.button(reset_r, "RST") {
            actions.reset_take = true;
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
            d.draw_text(
                &live_lbl,
                live_x,
                by + 4.0,
                8.0,
                if paused { Color::AMBER } else { Color::GREEN },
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
            d.draw_rectangle_rec(Rect::new(rx_box, ry_box, rw, 15.0), Color::rgba(14, 16, 22, 230));
            d.draw_text(&readout, rx_box + 5.0, ry_box + 4.0, 8.0, palette.accent());
        }

        // --- 7. Bottom Findings / Story list ---
        d.draw_rectangle_rec(r_list, Color::rgb(11, 13, 18));
        let hdr_y = r_list.y + 3.0;
        let (nf, nw, ni) = self.report.severity_counts();
        let f_lbl = format!("FINDINGS {}F {}W {}I", nf, nw, ni);
        let f_w = f_lbl.len() as f32 * 6.0 + 10.0;
        if d.tab(Rect::new(r_list.x + 6.0, hdr_y, f_w, 16.0), &f_lbl, !self.show_story) {
            self.show_story = false;
            self.list_scroll = 0;
        }
        if d.tab(Rect::new(r_list.x + 10.0 + f_w, hdr_y, 58.0, 16.0), "STORY", self.show_story) {
            self.show_story = true;
            self.list_scroll = 0;
        }
        if let Some(path) = &self.last_export_path {
            let short = path.rsplit(['/', '\\']).next().unwrap_or(path);
            let msg = format!("SAVED: {short}");
            d.draw_text(&msg, r_list.x + r_list.w - msg.len() as f32 * 6.0 - 8.0, hdr_y + 4.0, 8.0, Color::GREEN);
        }

        let list_body = Rect::new(r_list.x, r_list.y + 22.0, r_list.w, (r_list.h - 22.0).max(16.0));
        let row_h = 14.0;
        let max_rows = (list_body.h / row_h).floor().max(1.0) as usize;

        if list_body.contains(mouse) && d.input.wheel != 0.0 {
            if d.input.wheel < 0.0 {
                self.list_scroll = self.list_scroll.saturating_add(1);
            } else {
                self.list_scroll = self.list_scroll.saturating_sub(1);
            }
        }

        self.highlight_span = None;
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
                    }
                    ListRow::Item(f) => {
                        if row_r.contains(mouse) {
                            d.draw_rectangle_rec(row_r, Color::rgba(255, 255, 255, 16));
                            self.highlight_span = Some((f.t0, f.t1));
                        }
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
    ) {
        let pad = 10.0;
        let sum = &self.report.summary;
        let deliv = self.profile.delivery;
        let mut y = body_y + 8.0;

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
        d.draw_line_ex(Vec2::new(rx, y), Vec2::new(w, y), 1.0, hairline);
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
        d.draw_line_ex(Vec2::new(rx, y), Vec2::new(w, y), 1.0, hairline);
        y += 8.0;

        // 3. 20-rule Lint Scorecard (2 rows x 10 dots)
        let (nf, nw, ni) = self.report.severity_counts();
        d.draw_text(
            &format!("LINT 20  {}F {}W {}I", nf, nw, ni),
            rx + pad,
            y,
            8.0,
            if nf > 0 { Color::RED } else if nw > 0 { Color::AMBER } else { Color::GREEN },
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
            if dr.contains(mouse) {
                hovered_rule = Some(sc.rule.code());
                d.draw_rectangle_lines(dr, 1.0, Color::WHITE);
            }
        }
        y += 2.0 * (dot_h + 4.0) + 2.0;
        if let Some(code) = hovered_rule {
            d.draw_text(code, rx + pad, y, 8.0, Color::WHITE);
        } else {
            d.draw_text("HOVER DOT FOR RULE", rx + pad, y, 8.0, Color::MUTED);
        }
        y += 12.0;
        d.draw_line_ex(Vec2::new(rx, y), Vec2::new(w, y), 1.0, hairline);
        y += 8.0;

        // 4. Compact Vectorscope + Full-band & Low-end correlation bars
        let scope_h = (h - y - 34.0).max(56.0);
        let scope = Rect::new(rx + pad, y, rw, scope_h);
        d.draw_rectangle_rec(scope, Color::rgb(12, 14, 19));
        let scx = scope.x + scope.w * 0.5;
        let scy = scope.y + scope.h * 0.5;
        d.draw_line_ex(Vec2::new(scx, scope.y), Vec2::new(scx, scope.y + scope.h), 1.0, Color::rgb(26, 30, 38));
        d.draw_line_ex(Vec2::new(scope.x, scy), Vec2::new(scope.x + scope.w, scy), 1.0, Color::rgb(26, 30, 38));
        d.draw_vector_points(scope, vec_pts, Color::rgba(58, 224, 152, 215));

        let draw_corr = |d: &mut Draw, cy: f32, val: f32, tag: &str| {
            let bar = Rect::new(rx + pad, cy, rw, 6.0);
            d.draw_rectangle_rec(bar, Color::rgb(16, 18, 24));
            let mx = bar.x + bar.w * 0.5;
            let cx = mx + val.clamp(-1.0, 1.0) * (bar.w * 0.48);
            let col = if val < 0.0 { Color::RED } else if val < 0.5 { Color::AMBER } else { Color::GREEN };
            d.draw_rectangle_rec(Rect::new(cx.min(mx), bar.y + 1.0, (cx - mx).abs().max(2.0), bar.h - 2.0), col);
            d.draw_text(&format!("{tag}{val:+.2}"), bar.x, bar.y + 8.0, 8.0, Color::MUTED);
        };
        let last_low = self.slots.last().map(|s| s.corr_low).unwrap_or(1.0);
        draw_corr(d, scope.y + scope.h + 4.0, snapshot.stereo.correlation, "C");
        draw_corr(d, scope.y + scope.h + 19.0, last_low, "LOW");
    }
}

impl Default for StoryViewState {
    fn default() -> Self {
        Self::new()
    }
}
