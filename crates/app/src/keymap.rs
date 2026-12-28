//! Centralized, DAW-safe keyboard shortcut registry and pro UI overlays.
//!
//! Single source of truth driving:
//! - Key-event dispatch inside [`crate::ui::AnalyzerView`]
//! - On-demand `Alt`-hold keycap badges on stage and CFG buttons
//! - Help Mode (`?`) shortcut hints
//! - Built-in `K` keyboard shortcut cheat-sheet overlay
//! - Transient HUD confirmation toast for modal-free shortcut feedback
//!
//! `Space` is never bound (it is omitted from [`insigh_gfx::Key`]) and is always
//! forwarded to the host DAW for transport Play/Stop.

use crate::ui::ViewTab;
use insigh_gfx::{Color, Draw, Key, Modifiers, Rect, Vec2};

/// Context in which a binding is active.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyContext {
    /// Active across every view tab.
    Global,
    /// Active only on the `STORY` tab.
    Story,
    /// Active only on the `3D` tab.
    View3D,
    /// Active only while the `CFG` popover is open.
    CfgOpen,
    /// Active only while the `K` shortcut cheat sheet is open.
    CheatSheet,
}

/// Logical action triggered by a keyboard shortcut.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    // --- Top Bar ---
    TabStory,
    TabSpec,
    Tab2D,
    TabBoth,
    Tab3D,
    CycleTab { rev: bool },
    CycleLinkRole { rev: bool },
    ToggleHelp,
    ToggleCfg,
    ToggleCheatSheet,
    DismissOverlay,

    // --- STORY Toolbar & Drawer ---
    StoryWin15s,
    StoryWin30s,
    StoryWin2m,
    StoryWinAll,
    ToggleStoryDrawer,
    ToggleStoryCategory(usize),
    StepFinding { rev: bool },
    StoryPan { delta_s: f32 },
    StoryZoom { factor: f32 },
    StoryJumpStart,
    StoryJumpLive,
    StoryScrollList { delta: i32 },

    // --- 3D Navigation ---
    CamIso,
    CamTop,
    CamFront,
    CamSide,
    Orbit3D { dyaw: f32, dpitch: f32 },
    Pan3D { dx: f32, dy: f32 },
    Zoom3D { factor: f32 },

    // --- Direct CFG / Stage Controls (Modal-Free) ---
    CycleCfgTab { rev: bool },
    CycleDelivery { rev: bool },
    CycleReference { rev: bool },
    ExportJson,
    ResetTake,
    ResetViewAndTake,
    ToggleSlaveMode,
    CycleMatchStrength { rev: bool },
    CycleMeterTarget { rev: bool },
    CycleTransformMode { rev: bool },
    CycleAnalysisMode { rev: bool },
    CycleFftSize { rev: bool },
    CycleWindowKind { rev: bool },
    ToggleFreqScale,
    CycleDecayRate { rev: bool },
    ToggleToneOverlay,
    CycleUiScale { rev: bool },
    CyclePalette { rev: bool },
    CycleChartSmooth { rev: bool },
    CycleMeshQuality { rev: bool },
    ToggleWireframe,
    ToggleGrid,
    Adjust3DGain { delta: f32 },
    TogglePause,
}

/// Metadata entry for one primary binding shown in the cheat sheet and Help Mode.
#[derive(Clone, Copy, Debug)]
pub struct BindingDoc {
    /// Section heading in the cheat sheet.
    pub group: &'static str,
    /// Human-readable key label (e.g. `"D / Shift+D"`).
    pub key_label: &'static str,
    /// Short control/action name.
    pub desc: &'static str,
    /// Primary key (for collision testing).
    pub key: Key,
    /// Context where the binding applies.
    pub ctx: KeyContext,
}

/// Canonical shortcut table used by the cheat sheet and collision tests.
pub const BINDINGS: &[BindingDoc] = &[
    // --- Top Bar ---
    BindingDoc { group: "VIEWS & OVERLAYS", key_label: "1", desc: "STORY timeline & linter", key: Key::Num1, ctx: KeyContext::Global },
    BindingDoc { group: "VIEWS & OVERLAYS", key_label: "2", desc: "SPEC spectrum analyzer", key: Key::Num2, ctx: KeyContext::Global },
    BindingDoc { group: "VIEWS & OVERLAYS", key_label: "3", desc: "2D scrolling spectrogram", key: Key::Num3, ctx: KeyContext::Global },
    BindingDoc { group: "VIEWS & OVERLAYS", key_label: "4", desc: "BOTH aligned spectrum + stream", key: Key::Num4, ctx: KeyContext::Global },
    BindingDoc { group: "VIEWS & OVERLAYS", key_label: "5", desc: "3D heightfield spectrogram", key: Key::Num5, ctx: KeyContext::Global },
    BindingDoc { group: "VIEWS & OVERLAYS", key_label: "TAB / S+TAB", desc: "Cycle view tabs (or CFG tabs)", key: Key::Tab, ctx: KeyContext::Global },
    BindingDoc { group: "VIEWS & OVERLAYS", key_label: "L / S+L", desc: "Cycle link role (SOLO/MAIN/SLV)", key: Key::L, ctx: KeyContext::Global },
    BindingDoc { group: "VIEWS & OVERLAYS", key_label: "F1 / ?", desc: "Toggle Help Mode wiki overlay", key: Key::F1, ctx: KeyContext::Global },
    BindingDoc { group: "VIEWS & OVERLAYS", key_label: "C / ,", desc: "Toggle CFG popover", key: Key::C, ctx: KeyContext::Global },
    BindingDoc { group: "VIEWS & OVERLAYS", key_label: "K", desc: "Toggle this cheat sheet", key: Key::K, ctx: KeyContext::Global },
    BindingDoc { group: "VIEWS & OVERLAYS", key_label: "ESC", desc: "Close top overlay", key: Key::Escape, ctx: KeyContext::Global },
    BindingDoc { group: "VIEWS & OVERLAYS", key_label: "P", desc: "Pause / resume (Space -> DAW)", key: Key::P, ctx: KeyContext::Global },

    // --- STORY ---
    BindingDoc { group: "STORY TIMELINE", key_label: "6", desc: "15S live window", key: Key::Num6, ctx: KeyContext::Story },
    BindingDoc { group: "STORY TIMELINE", key_label: "7", desc: "30S window", key: Key::Num7, ctx: KeyContext::Story },
    BindingDoc { group: "STORY TIMELINE", key_label: "8", desc: "2M window", key: Key::Num8, ctx: KeyContext::Story },
    BindingDoc { group: "STORY TIMELINE", key_label: "9", desc: "ALL entire take", key: Key::Num9, ctx: KeyContext::Story },
    BindingDoc { group: "STORY TIMELINE", key_label: "N", desc: "Toggle FINDINGS / STORY drawer", key: Key::N, ctx: KeyContext::Story },
    BindingDoc { group: "STORY TIMELINE", key_label: "J / S+J", desc: "Jump next / prev FAIL/WARN", key: Key::J, ctx: KeyContext::Story },
    BindingDoc { group: "STORY TIMELINE", key_label: "ALT+1..5", desc: "Toggle rule category 1..5", key: Key::Num1, ctx: KeyContext::Story },
    BindingDoc { group: "STORY TIMELINE", key_label: "LEFT/RIGHT", desc: "Pan timeline (when paused)", key: Key::Left, ctx: KeyContext::Story },
    BindingDoc { group: "STORY TIMELINE", key_label: "UP / DOWN", desc: "Scroll Findings / Story list", key: Key::Up, ctx: KeyContext::Story },
    BindingDoc { group: "STORY TIMELINE", key_label: "- / =", desc: "Zoom timeline out / in", key: Key::Minus, ctx: KeyContext::Story },
    BindingDoc { group: "STORY TIMELINE", key_label: "HOME / END", desc: "Jump to start / live edge", key: Key::Home, ctx: KeyContext::Story },

    // --- 3D NAV ---
    BindingDoc { group: "3D NAVIGATION", key_label: "6", desc: "ISO camera preset", key: Key::Num6, ctx: KeyContext::View3D },
    BindingDoc { group: "3D NAVIGATION", key_label: "7", desc: "TOP camera preset", key: Key::Num7, ctx: KeyContext::View3D },
    BindingDoc { group: "3D NAVIGATION", key_label: "8", desc: "FRNT camera preset", key: Key::Num8, ctx: KeyContext::View3D },
    BindingDoc { group: "3D NAVIGATION", key_label: "9", desc: "SIDE camera preset", key: Key::Num9, ctx: KeyContext::View3D },
    BindingDoc { group: "3D NAVIGATION", key_label: "ARROWS", desc: "Orbit 3D (Shift: Pan)", key: Key::Left, ctx: KeyContext::View3D },
    BindingDoc { group: "3D NAVIGATION", key_label: "PGUP/PGDN", desc: "Zoom 3D in / out", key: Key::PageUp, ctx: KeyContext::View3D },

    // --- LINT & LINK (Global) ---
    BindingDoc { group: "LINT & LINK", key_label: "D / S+D", desc: "Cycle Delivery profile", key: Key::D, ctx: KeyContext::Global },
    BindingDoc { group: "LINT & LINK", key_label: "T / S+T", desc: "Cycle Reference curve", key: Key::T, ctx: KeyContext::Global },
    BindingDoc { group: "LINT & LINK", key_label: "E", desc: "Export JSON report", key: Key::E, ctx: KeyContext::Global },
    BindingDoc { group: "LINT & LINK", key_label: "R / S+R", desc: "Reset take (Shift: +3D view)", key: Key::R, ctx: KeyContext::Global },
    BindingDoc { group: "LINT & LINK", key_label: "U", desc: "Toggle Slave EQ MATCH / TAP", key: Key::U, ctx: KeyContext::Global },
    BindingDoc { group: "LINT & LINK", key_label: "I / S+I", desc: "Cycle Match strength %", key: Key::I, ctx: KeyContext::Global },
    BindingDoc { group: "LINT & LINK", key_label: "Y / S+Y", desc: "Cycle Meter target", key: Key::Y, ctx: KeyContext::Global },

    // --- SPEC & VIEW (Global) ---
    BindingDoc { group: "SPEC & VIEW", key_label: "M / S+M", desc: "Cycle Transform mode", key: Key::M, ctx: KeyContext::Global },
    BindingDoc { group: "SPEC & VIEW", key_label: "X / S+X", desc: "Cycle Mix (MONO/MID/SIDE/PK)", key: Key::X, ctx: KeyContext::Global },
    BindingDoc { group: "SPEC & VIEW", key_label: "F / S+F", desc: "Cycle FFT size", key: Key::F, ctx: KeyContext::Global },
    BindingDoc { group: "SPEC & VIEW", key_label: "W / S+W", desc: "Cycle FFT window", key: Key::W, ctx: KeyContext::Global },
    BindingDoc { group: "SPEC & VIEW", key_label: "S", desc: "Toggle LOG / LIN scale", key: Key::S, ctx: KeyContext::Global },
    BindingDoc { group: "SPEC & VIEW", key_label: "A / S+A", desc: "Cycle Decay rate", key: Key::A, ctx: KeyContext::Global },
    BindingDoc { group: "SPEC & VIEW", key_label: "O", desc: "Toggle Tone overlay", key: Key::O, ctx: KeyContext::Global },
    BindingDoc { group: "SPEC & VIEW", key_label: "Z / S+Z", desc: "Cycle UI scale", key: Key::Z, ctx: KeyContext::Global },
    BindingDoc { group: "SPEC & VIEW", key_label: "G / S+G", desc: "Cycle Color palette", key: Key::G, ctx: KeyContext::Global },
    BindingDoc { group: "SPEC & VIEW", key_label: "H / S+H", desc: "Cycle Curve smoothing", key: Key::H, ctx: KeyContext::Global },
    BindingDoc { group: "SPEC & VIEW", key_label: "Q / S+Q", desc: "Cycle 3D mesh quality", key: Key::Q, ctx: KeyContext::Global },
    BindingDoc { group: "SPEC & VIEW", key_label: "V", desc: "Toggle 3D ridge wireframe", key: Key::V, ctx: KeyContext::Global },
    BindingDoc { group: "SPEC & VIEW", key_label: "B", desc: "Toggle 3D floor grid", key: Key::B, ctx: KeyContext::Global },
    BindingDoc { group: "SPEC & VIEW", key_label: "[ / ]", desc: "3D height gain - / +", key: Key::BracketLeft, ctx: KeyContext::Global },
];

/// Resolve a pressed `(Key, Modifiers)` into an [`Action`] for the current UI state.
pub fn resolve_key(
    key: Key,
    mods: Modifiers,
    tab: ViewTab,
    config_open: bool,
    cheat_sheet_open: bool,
) -> Option<Action> {
    let shift = mods.shift;
    let ctrl = mods.ctrl;
    let alt = mods.alt;

    // Escape dismisses the topmost overlay regardless of other state.
    if key == Key::Escape {
        return Some(Action::DismissOverlay);
    }

    // Cheat sheet open: allow K/Esc to close it; ignore unrelated keys so browsing is safe.
    if cheat_sheet_open {
        return match key {
            Key::K if !ctrl && !alt => Some(Action::ToggleCheatSheet),
            _ => None,
        };
    }

    // Alt+1..5 toggles the 5 lint rule categories inside STORY.
    if alt && !ctrl && !shift && tab == ViewTab::Story {
        let cat = match key {
            Key::Num1 => Some(0),
            Key::Num2 => Some(1),
            Key::Num3 => Some(2),
            Key::Num4 => Some(3),
            Key::Num5 => Some(4),
            _ => None,
        };
        if let Some(idx) = cat {
            return Some(Action::ToggleStoryCategory(idx));
        }
    }

    // Ctrl shortcuts for UI scaling (familiar DAW/browser muscle memory).
    if ctrl && !alt {
        return match key {
            Key::Equal => Some(Action::CycleUiScale { rev: false }),
            Key::Minus => Some(Action::CycleUiScale { rev: true }),
            Key::Num0 => Some(Action::CycleUiScale { rev: false }),
            _ => None,
        };
    }

    if alt {
        return None;
    }

    // Tab cycles CFG tabs when CFG popover is open; otherwise cycles main view tabs.
    if key == Key::Tab {
        return if config_open {
            Some(Action::CycleCfgTab { rev: shift })
        } else {
            Some(Action::CycleTab { rev: shift })
        };
    }

    // Context-specific keys for STORY tab.
    if tab == ViewTab::Story {
        match key {
            Key::Num6 if !shift => return Some(Action::StoryWin15s),
            Key::Num7 if !shift => return Some(Action::StoryWin30s),
            Key::Num8 if !shift => return Some(Action::StoryWin2m),
            Key::Num9 if !shift => return Some(Action::StoryWinAll),
            Key::N if !shift => return Some(Action::ToggleStoryDrawer),
            Key::J => return Some(Action::StepFinding { rev: shift }),
            Key::Left => return Some(Action::StoryPan { delta_s: if shift { 10.0 } else { 2.0 } }),
            Key::Right => return Some(Action::StoryPan { delta_s: if shift { -10.0 } else { -2.0 } }),
            Key::Up => return Some(Action::StoryScrollList { delta: if shift { -5 } else { -1 } }),
            Key::Down => return Some(Action::StoryScrollList { delta: if shift { 5 } else { 1 } }),
            Key::PageUp => return Some(Action::StoryScrollList { delta: -8 }),
            Key::PageDown => return Some(Action::StoryScrollList { delta: 8 }),
            Key::Minus => return Some(Action::StoryZoom { factor: 1.25 }),
            Key::Equal => return Some(Action::StoryZoom { factor: 0.8 }),
            Key::Home => return Some(Action::StoryJumpStart),
            Key::End => return Some(Action::StoryJumpLive),
            _ => {}
        }
    }

    // Context-specific keys for 3D tab.
    if tab == ViewTab::Spectrogram3D {
        match key {
            Key::Num6 if !shift => return Some(Action::CamIso),
            Key::Num7 if !shift => return Some(Action::CamTop),
            Key::Num8 if !shift => return Some(Action::CamFront),
            Key::Num9 if !shift => return Some(Action::CamSide),
            Key::Left => {
                return Some(if shift {
                    Action::Pan3D { dx: -0.12, dy: 0.0 }
                } else {
                    Action::Orbit3D { dyaw: -0.12, dpitch: 0.0 }
                });
            }
            Key::Right => {
                return Some(if shift {
                    Action::Pan3D { dx: 0.12, dy: 0.0 }
                } else {
                    Action::Orbit3D { dyaw: 0.12, dpitch: 0.0 }
                });
            }
            Key::Up => {
                return Some(if shift {
                    Action::Pan3D { dx: 0.0, dy: -0.12 }
                } else {
                    Action::Orbit3D { dyaw: 0.0, dpitch: 0.08 }
                });
            }
            Key::Down => {
                return Some(if shift {
                    Action::Pan3D { dx: 0.0, dy: 0.12 }
                } else {
                    Action::Orbit3D { dyaw: 0.0, dpitch: -0.08 }
                });
            }
            Key::PageUp => return Some(Action::Zoom3D { factor: 0.85 }),
            Key::PageDown => return Some(Action::Zoom3D { factor: 1.18 }),
            Key::Minus => return Some(Action::Adjust3DGain { delta: -0.10 }),
            Key::Equal => return Some(Action::Adjust3DGain { delta: 0.10 }),
            _ => {}
        }
    }

    // Global stage & CFG bindings (modal-free).
    match key {
        Key::Num1 if !shift => Some(Action::TabStory),
        Key::Num2 if !shift => Some(Action::TabSpec),
        Key::Num3 if !shift => Some(Action::Tab2D),
        Key::Num4 if !shift => Some(Action::TabBoth),
        Key::Num5 if !shift => Some(Action::Tab3D),
        Key::L => Some(Action::CycleLinkRole { rev: shift }),
        Key::F1 => Some(Action::ToggleHelp),
        Key::Slash if shift => Some(Action::ToggleHelp), // `?`
        Key::C | Key::Comma => Some(Action::ToggleCfg),
        Key::K if !shift => Some(Action::ToggleCheatSheet),
        Key::P if !shift => Some(Action::TogglePause),

        // LINT & LINK
        Key::D => Some(Action::CycleDelivery { rev: shift }),
        Key::T => Some(Action::CycleReference { rev: shift }),
        Key::E if !shift => Some(Action::ExportJson),
        Key::R if shift => Some(Action::ResetViewAndTake),
        Key::R => Some(Action::ResetTake),
        Key::U if !shift => Some(Action::ToggleSlaveMode),
        Key::I => Some(Action::CycleMatchStrength { rev: shift }),
        Key::Y => Some(Action::CycleMeterTarget { rev: shift }),

        // SPEC
        Key::M => Some(Action::CycleTransformMode { rev: shift }),
        Key::X => Some(Action::CycleAnalysisMode { rev: shift }),
        Key::F => Some(Action::CycleFftSize { rev: shift }),
        Key::W => Some(Action::CycleWindowKind { rev: shift }),
        Key::S if !shift => Some(Action::ToggleFreqScale),
        Key::A => Some(Action::CycleDecayRate { rev: shift }),
        Key::O if !shift => Some(Action::ToggleToneOverlay),

        // VIEW
        Key::Z => Some(Action::CycleUiScale { rev: shift }),
        Key::G => Some(Action::CyclePalette { rev: shift }),
        Key::H => Some(Action::CycleChartSmooth { rev: shift }),
        Key::Q => Some(Action::CycleMeshQuality { rev: shift }),
        Key::V if !shift => Some(Action::ToggleWireframe),
        Key::B if !shift => Some(Action::ToggleGrid),
        Key::BracketLeft => Some(Action::Adjust3DGain { delta: -0.10 }),
        Key::BracketRight => Some(Action::Adjust3DGain { delta: 0.10 }),

        _ => None,
    }
}

/// Transient bottom-center HUD pill confirming a keyboard shortcut action.
#[derive(Clone, Debug)]
pub struct HudToast {
    /// Short status message (e.g. `"MIX: SIDE"`).
    pub text: String,
    /// Key hint displayed on the right (e.g. `"X / S+X"`).
    pub hint: &'static str,
    /// Remaining frames to stay visible (~72 frames = 1.2s at 60 FPS).
    pub frames_left: u16,
    /// Initial frame count for gentle fade-out.
    pub total_frames: u16,
}

impl HudToast {
    /// Create a toast visible for roughly 1.2 seconds at 60 FPS.
    pub fn new(text: impl Into<String>, hint: &'static str) -> Self {
        Self {
            text: text.into(),
            hint,
            frames_left: 72,
            total_frames: 72,
        }
    }

    /// Advance one frame; returns `false` when expired.
    pub fn tick(&mut self) -> bool {
        if self.frames_left == 0 {
            return false;
        }
        self.frames_left -= 1;
        self.frames_left > 0
    }

    /// Render the pill centered near the bottom of the viewport.
    pub fn draw(&self, d: &mut Draw, accent: Color) {
        let fade = (self.frames_left as f32 / 18.0).clamp(0.0, 1.0);
        let alpha_bg = (242.0 * fade) as u8;
        let alpha_fg = (255.0 * fade) as u8;
        let full = if self.hint.is_empty() {
            self.text.clone()
        } else {
            format!("{}  [{}]", self.text, self.hint)
        };
        let pw = (full.len() as f32 * 6.0 + 18.0).min(d.width - 16.0);
        let ph = 20.0;
        let px = ((d.width - pw) * 0.5).max(8.0);
        let py = (d.height - ph - 12.0).max(32.0);
        let rect = Rect::new(px, py, pw, ph);
        d.draw_rectangle_rec(rect, d.theme.panel_bg.with_alpha(alpha_bg));
        d.draw_rectangle_lines(rect, 1.0, accent.with_alpha(alpha_bg));
        d.draw_text(
            &self.text,
            rect.x + 9.0,
            rect.y + 6.0,
            8.0,
            d.theme.text.with_alpha(alpha_fg),
        );
        if !self.hint.is_empty() {
            let hx = rect.x + 9.0 + (self.text.len() + 2) as f32 * 6.0;
            d.draw_text(
                &format!("[{}]", self.hint),
                hx,
                rect.y + 6.0,
                8.0,
                accent.with_alpha(alpha_fg),
            );
        }
    }
}

/// Draw a crisp micro-keycap badge anchored at the top-right corner of `rect`.
/// Used while holding `Alt` so the default studio UI stays spotless.
pub fn draw_keycap(d: &mut Draw, rect: Rect, label: &str, accent: Color) {
    let w = (label.len() as f32 * 6.0 + 6.0).max(12.0);
    let h = 11.0;
    let x = (rect.x + rect.w - w + 2.0).clamp(1.0, (d.width - w - 1.0).max(1.0));
    let y = (rect.y - 4.0).clamp(1.0, (d.height - h - 1.0).max(1.0));
    let cap = Rect::new(x, y, w, h);
    d.draw_rectangle_rec(cap, d.theme.bg.with_alpha(246));
    d.draw_rectangle_lines(cap, 1.0, accent.with_alpha(240));
    d.draw_text(label, cap.x + 3.0, cap.y + 2.0, 8.0, d.theme.text);
}

/// Render the centered keyboard shortcut cheat sheet overlay (`K` or `Esc` to close).
pub fn draw_cheat_sheet(d: &mut Draw, accent: Color) {
    // Dim backdrop
    d.draw_rectangle_rec(
        Rect::new(0.0, 0.0, d.width, d.height),
        Color::rgba(4, 6, 10, 175),
    );

    let cw = (d.width - 40.0).clamp(420.0, 780.0);
    let ch = (d.height - 48.0).clamp(260.0, 440.0);
    let card = Rect::new((d.width - cw) * 0.5, (d.height - ch) * 0.5, cw, ch);
    d.draw_rectangle_rec(card, d.theme.panel_bg);
    d.draw_rectangle_lines(card, 1.0, accent);
    d.draw_line_ex(
        Vec2::new(card.x + 1.0, card.y + 1.0),
        Vec2::new(card.x + card.w - 1.0, card.y + 1.0),
        1.0,
        d.theme.bevel_hi,
    );

    // Header
    let hdr_h = 26.0;
    d.draw_rectangle_rec(
        Rect::new(card.x + 1.0, card.y + 1.0, card.w - 2.0, hdr_h),
        accent.with_alpha(32),
    );
    d.draw_line_ex(
        Vec2::new(card.x, card.y + hdr_h),
        Vec2::new(card.x + card.w, card.y + hdr_h),
        1.0,
        accent.with_alpha(120),
    );
    d.draw_text(
        "KEYBOARD SHORTCUTS  (HOLD ALT FOR KEYCAPS | SPACE -> DAW)",
        card.x + 12.0,
        card.y + 9.0,
        8.0,
        Color::WHITE,
    );
    let close_msg = "K / ESC: CLOSE";
    d.draw_text(
        close_msg,
        card.x + card.w - close_msg.len() as f32 * 6.0 - 12.0,
        card.y + 9.0,
        8.0,
        accent,
    );

    // Two-column layout
    let left_groups = ["VIEWS & OVERLAYS", "STORY TIMELINE", "3D NAVIGATION"];
    let right_groups = ["LINT & LINK", "SPEC & VIEW"];
    let col_w = (card.w - 36.0) * 0.5;
    let start_y = card.y + hdr_h + 10.0;

    let draw_groups = |d: &mut Draw, x: f32, groups: &[&str]| {
        let mut y = start_y;
        let max_y = card.y + card.h - 22.0;
        for grp in groups {
            if y + 14.0 > max_y {
                break;
            }
            d.draw_text(grp, x, y, 8.0, accent);
            y += 11.0;
            d.draw_line_ex(
                Vec2::new(x, y),
                Vec2::new(x + col_w, y),
                1.0,
                Color::rgb(34, 38, 50),
            );
            y += 4.0;
            for b in BINDINGS.iter().filter(|b| b.group == *grp) {
                if y + 11.0 > max_y {
                    break;
                }
                d.draw_text(b.key_label, x, y, 8.0, Color::AMBER);
                let dx = x + 76.0;
                let max_chars = ((col_w - 78.0) / 6.0).max(10.0) as usize;
                let clipped = if b.desc.len() > max_chars {
                    &b.desc[..max_chars]
                } else {
                    b.desc
                };
                d.draw_text(clipped, dx, y, 8.0, Color::TEXT);
                y += 11.0;
            }
            y += 6.0;
        }
    };

    draw_groups(d, card.x + 12.0, &left_groups);
    draw_groups(d, card.x + 24.0 + col_w, &right_groups);

    let foot = "SHIFT + KEY REVERSES ANY CYCLE CONTROL   |   UNBOUND KEYS PASS THROUGH TO HOST DAW";
    let fx = card.x + ((card.w - foot.len() as f32 * 6.0) * 0.5).max(8.0);
    d.draw_text(foot, fx, card.y + card.h - 14.0, 8.0, Color::MUTED);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn no_key_collisions_within_any_context() {
        // Global bindings must have unique keys.
        let mut global = HashSet::new();
        for b in BINDINGS.iter().filter(|b| b.ctx == KeyContext::Global) {
            assert!(
                global.insert(b.key),
                "duplicate global key {:?} in '{}'",
                b.key,
                b.desc
            );
        }

        // Story and 3D context keys must not collide with Global keys (except Alt+1..5).
        for ctx in [KeyContext::Story, KeyContext::View3D] {
            let mut local = HashSet::new();
            for b in BINDINGS
                .iter()
                .filter(|b| b.ctx == ctx && !b.key_label.starts_with("ALT+"))
            {
                assert!(
                    !global.contains(&b.key),
                    "context {:?} key {:?} ('{}') collides with Global",
                    ctx,
                    b.key,
                    b.desc
                );
                assert!(
                    local.insert(b.key),
                    "duplicate key {:?} inside context {:?}",
                    b.key,
                    ctx
                );
            }
        }
    }

    #[test]
    fn resolve_key_shift_reverses_and_tab_switches_context() {
        assert_eq!(
            resolve_key(Key::D, Modifiers::NONE, ViewTab::Story, false, false),
            Some(Action::CycleDelivery { rev: false })
        );
        assert_eq!(
            resolve_key(
                Key::D,
                Modifiers { shift: true, ..Modifiers::NONE },
                ViewTab::Story,
                false,
                false
            ),
            Some(Action::CycleDelivery { rev: true })
        );
        assert_eq!(
            resolve_key(Key::Tab, Modifiers::NONE, ViewTab::Story, false, false),
            Some(Action::CycleTab { rev: false })
        );
        assert_eq!(
            resolve_key(Key::Tab, Modifiers::NONE, ViewTab::Story, true, false),
            Some(Action::CycleCfgTab { rev: false })
        );
        assert_eq!(
            resolve_key(Key::P, Modifiers::NONE, ViewTab::Spectrum, false, false),
            Some(Action::TogglePause)
        );
        assert_eq!(
            resolve_key(Key::R, Modifiers { shift: true, ..Modifiers::NONE }, ViewTab::Spectrum, false, false),
            Some(Action::ResetViewAndTake)
        );
    }

    #[test]
    fn resolve_key_context_presets_and_cheat_sheet_isolation() {
        assert_eq!(
            resolve_key(Key::Num6, Modifiers::NONE, ViewTab::Story, false, false),
            Some(Action::StoryWin15s)
        );
        assert_eq!(
            resolve_key(Key::Num6, Modifiers::NONE, ViewTab::Spectrogram3D, false, false),
            Some(Action::CamIso)
        );
        assert_eq!(
            resolve_key(Key::Num1, Modifiers { alt: true, ..Modifiers::NONE }, ViewTab::Story, false, false),
            Some(Action::ToggleStoryCategory(0))
        );
        // When cheat sheet is open, only K and Esc are handled.
        assert_eq!(
            resolve_key(Key::P, Modifiers::NONE, ViewTab::Story, false, true),
            None
        );
        assert_eq!(
            resolve_key(Key::K, Modifiers::NONE, ViewTab::Story, false, true),
            Some(Action::ToggleCheatSheet)
        );
        assert_eq!(
            resolve_key(Key::Escape, Modifiers::NONE, ViewTab::Story, false, true),
            Some(Action::DismissOverlay)
        );
    }
}
