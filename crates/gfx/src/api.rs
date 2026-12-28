//! Core raylib-style types and immediate-mode `Draw` command recorder.

/// RGBA8 color.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(C)]
pub struct Color {
    /// Red (0..=255).
    pub r: u8,
    /// Green (0..=255).
    pub g: u8,
    /// Blue (0..=255).
    pub b: u8,
    /// Alpha (0..=255).
    pub a: u8,
}

impl Color {
    /// Opaque RGB color.
    #[inline]
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    /// RGBA color.
    #[inline]
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// Multiply alpha by `factor` in `0.0..=1.0`.
    #[inline]
    pub fn with_alpha(self, alpha: u8) -> Self {
        Self { a: alpha, ..self }
    }

    /// Pure black.
    pub const BLACK: Self = Self::rgb(0, 0, 0);
    /// Dark studio background.
    pub const BG: Self = Self::rgb(14, 15, 19);
    /// Card/panel surface.
    pub const PANEL: Self = Self::rgb(22, 24, 30);
    /// Subtle border line.
    pub const BORDER: Self = Self::rgb(42, 46, 56);
    /// Primary text.
    pub const TEXT: Self = Self::rgb(230, 234, 242);
    /// Muted text.
    pub const MUTED: Self = Self::rgb(132, 140, 158);
    /// Accent cyan.
    pub const CYAN: Self = Self::rgb(56, 200, 235);
    /// Meter green.
    pub const GREEN: Self = Self::rgb(58, 210, 128);
    /// Meter yellow/amber.
    pub const AMBER: Self = Self::rgb(245, 190, 65);
    /// Meter red/clip.
    pub const RED: Self = Self::rgb(240, 72, 72);
    /// Pure white.
    pub const WHITE: Self = Self::rgb(255, 255, 255);
}

/// 2D point or vector in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Vec2 {
    /// X coordinate.
    pub x: f32,
    /// Y coordinate.
    pub y: f32,
}

impl Vec2 {
    /// Construct a new `Vec2`.
    #[inline]
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

/// Axis-aligned rectangle in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width.
    pub w: f32,
    /// Height.
    pub h: f32,
}

impl Rect {
    /// Construct a rectangle.
    #[inline]
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    /// Returns `true` if `p` is inside this rectangle.
    #[inline]
    pub fn contains(&self, p: Vec2) -> bool {
        p.x >= self.x && p.x <= self.x + self.w && p.y >= self.y && p.y <= self.y + self.h
    }

    /// Inset rectangle uniformly by `pad`.
    #[inline]
    pub fn inset(&self, pad: f32) -> Self {
        Self::new(
            self.x + pad,
            self.y + pad,
            (self.w - 2.0 * pad).max(0.0),
            (self.h - 2.0 * pad).max(0.0),
        )
    }
}

/// Mouse button identifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    /// Primary button.
    Left,
    /// Secondary button.
    Right,
    /// Middle button.
    Middle,
}

/// Per-frame input snapshot drained from the window message loop.
#[derive(Clone, Copy, Debug, Default)]
pub struct InputState {
    /// Current mouse position in logical pixels.
    pub mouse: Vec2,
    /// Previous frame mouse position (for drag deltas).
    pub prev_mouse: Vec2,
    /// Left button currently held.
    pub left_down: bool,
    /// Right button currently held (used for 3D camera pan).
    pub right_down: bool,
    /// Middle button currently held (used for 3D camera pan).
    pub middle_down: bool,
    /// Left button transitioned up -> down this frame.
    pub left_pressed: bool,
    /// Left button transitioned down -> up this frame.
    pub left_released: bool,
    /// Right button transitioned up -> down this frame.
    pub right_pressed: bool,
    /// Vertical scroll wheel delta.
    pub wheel: f32,
}

impl InputState {
    /// Mouse drag delta since last frame.
    #[inline]
    pub fn delta(&self) -> Vec2 {
        Vec2::new(self.mouse.x - self.prev_mouse.x, self.mouse.y - self.prev_mouse.y)
    }

    /// Clear edge-triggered flags after a frame.
    #[inline]
    pub fn end_frame(&mut self) {
        self.prev_mouse = self.mouse;
        self.left_pressed = false;
        self.left_released = false;
        self.right_pressed = false;
        self.wheel = 0.0;
    }
}

/// Simple orbit/pan/zoom camera for the 3D spectrogram heightfield.
#[derive(Clone, Debug)]
pub struct Camera3D {
    /// Azimuth angle in radians.
    pub yaw: f32,
    /// Elevation angle in radians.
    pub pitch: f32,
    /// Distance from target.
    pub distance: f32,
    /// Horizontal pan offset in world units.
    pub pan_x: f32,
    /// Vertical pan offset in world units.
    pub pan_y: f32,
    /// Vertical scale multiplier for spectrogram height.
    pub height_scale: f32,
    /// Optional mesh quality override (grid_x, grid_z). When `None`, uses heightfield descriptor.
    pub mesh_res: Option<(usize, usize)>,
    /// Draw crisp ridge contour lines on top of the shaded surface.
    pub show_wireframe: bool,
    /// Draw subtle floor reference grid beneath the heightfield.
    pub show_grid: bool,
    /// Color palette for the heightfield surface and contour lines.
    pub palette: crate::colormap::Palette,
    /// Optional `(u_norm, label)` frequency ticks projected along the front 3D edge.
    pub freq_labels: Vec<(f32, &'static str)>,
}

impl Default for Camera3D {
    fn default() -> Self {
        Self {
            yaw: -0.55,
            pitch: 0.48,
            distance: 1.72,
            pan_x: 0.0,
            pan_y: 0.0,
            height_scale: 0.58,
            mesh_res: None,
            show_wireframe: false,
            show_grid: true,
            palette: crate::colormap::Palette::Inferno,
            freq_labels: Vec::new(),
        }
    }
}

impl Camera3D {
    /// Isometric 3/4 view preset.
    pub fn preset_iso(&mut self) {
        self.yaw = -0.55;
        self.pitch = 0.48;
        self.distance = 1.72;
        self.pan_x = 0.0;
        self.pan_y = 0.0;
    }

    /// Top-down frequency/time map preset.
    pub fn preset_top(&mut self) {
        self.yaw = 0.0;
        self.pitch = 1.38;
        self.distance = 1.85;
        self.pan_x = 0.0;
        self.pan_y = 0.0;
    }

    /// Front-facing spectrum perspective preset.
    pub fn preset_front(&mut self) {
        self.yaw = 0.0;
        self.pitch = 0.16;
        self.distance = 1.68;
        self.pan_x = 0.0;
        self.pan_y = -0.05;
    }

    /// Side time-profile preset.
    pub fn preset_side(&mut self) {
        self.yaw = -1.42;
        self.pitch = 0.28;
        self.distance = 1.80;
        self.pan_x = 0.0;
        self.pan_y = 0.0;
    }
}

/// Pixel format for a dynamic ring texture ("dyntex").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RingTexFormat {
    /// 16-bit unsigned normalized scalar (`R16_UNORM` on D3D11).
    R16Unorm,
}

/// Handle to a dynamic circular ring texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RingTexId(pub usize);

/// Handle to a GPU-generated heightfield mesh backed by a ring texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct HeightfieldId(pub usize);

/// Descriptor for a ring texture.
#[derive(Clone, Copy, Debug)]
pub struct RingTexDesc {
    /// Width in texels (e.g., 1024 frequency bins).
    pub width: usize,
    /// Height in rows (time history depth, e.g., 256 or 512).
    pub height: usize,
    /// Format.
    pub format: RingTexFormat,
}

/// Descriptor for a heightfield mesh generated from vertex indices.
#[derive(Clone, Copy, Debug)]
pub struct HeightfieldDesc {
    /// Backing ring texture.
    pub texture: RingTexId,
    /// Grid columns (X).
    pub grid_x: usize,
    /// Grid rows (Z / time).
    pub grid_z: usize,
}

/// Resource manager passed to [`App::init`].
pub struct Gpu {
    /// Registered ring textures.
    pub ring_textures: Vec<RingTexDesc>,
    /// Registered heightfields.
    pub heightfields: Vec<HeightfieldDesc>,
    /// Pending row uploads queued for the backend.
    pub pending_rows: Vec<(RingTexId, Vec<u16>)>,
}

impl Gpu {
    /// Create an empty GPU resource registry.
    pub fn new() -> Self {
        Self {
            ring_textures: Vec::new(),
            heightfields: Vec::new(),
            pending_rows: Vec::new(),
        }
    }

    /// Allocate a circular ring texture (`dyntex`).
    pub fn ring_texture(&mut self, width: usize, height: usize, format: RingTexFormat) -> RingTexId {
        let id = RingTexId(self.ring_textures.len());
        self.ring_textures.push(RingTexDesc {
            width,
            height,
            format,
        });
        id
    }

    /// Create a heightfield mesh descriptor referencing `texture`.
    pub fn heightfield(&mut self, texture: RingTexId, grid_x: usize, grid_z: usize) -> HeightfieldId {
        let id = HeightfieldId(self.heightfields.len());
        self.heightfields.push(HeightfieldDesc {
            texture,
            grid_x,
            grid_z,
        });
        id
    }

    /// Queue a single row (`u16` slice of length `width`) for upload into a ring texture.
    pub fn push_row(&mut self, tex: RingTexId, row: &[u16]) {
        self.pending_rows.push((tex, row.to_vec()));
    }
}

impl Default for Gpu {
    fn default() -> Self {
        Self::new()
    }
}

/// Recorded draw command emitted by [`Draw`].
#[derive(Clone, Debug)]
pub enum DrawCmd {
    /// Clear the entire target.
    Clear(Color),
    /// Solid filled rectangle.
    FillRect {
        /// Bounds.
        rect: Rect,
        /// Fill color.
        color: Color,
    },
    /// Rectangle outline.
    StrokeRect {
        /// Bounds.
        rect: Rect,
        /// Border thickness.
        thickness: f32,
        /// Line color.
        color: Color,
    },
    /// Line segment.
    Line {
        /// Start point.
        a: Vec2,
        /// End point.
        b: Vec2,
        /// Thickness in pixels.
        thickness: f32,
        /// Line color.
        color: Color,
    },
    /// Polyline strip (e.g., spectrum curve or loudness history).
    LineStrip {
        /// Points.
        points: Vec<Vec2>,
        /// Thickness in pixels.
        thickness: f32,
        /// Color.
        color: Color,
    },
    /// Filled polygon under a curve down to `baseline_y`.
    FilledCurve {
        /// Curve vertices.
        points: Vec<Vec2>,
        /// Bottom Y coordinate.
        baseline_y: f32,
        /// Top fill color.
        top_color: Color,
        /// Bottom fill color.
        bottom_color: Color,
    },
    /// Filled polygon under a curve colored by amplitude through `palette`.
    PaletteCurve {
        /// Curve vertices.
        points: Vec<Vec2>,
        /// Normalized amplitude `[0.0, 1.0]` corresponding to each vertex.
        values: Vec<f32>,
        /// Bottom Y coordinate.
        baseline_y: f32,
        /// Active color palette.
        palette: crate::colormap::Palette,
    },
    /// Monospace text string.
    Text {
        /// UTF-8/ASCII text.
        text: String,
        /// Left coordinate.
        x: f32,
        /// Top coordinate.
        y: f32,
        /// Approximate pixel height (rounded to crisp integer scale internally).
        size: f32,
        /// Text color.
        color: Color,
    },
    /// 2D ring-texture spectrogram blit mapped through the active palette.
    Spectrogram2D {
        /// Ring texture handle.
        tex: RingTexId,
        /// Destination rectangle.
        rect: Rect,
        /// Active color palette.
        palette: crate::colormap::Palette,
    },
    /// 3D GPU-generated heightfield mesh sampling the ring texture.
    Heightfield3D {
        /// Heightfield handle.
        hf: HeightfieldId,
        /// Viewport rectangle.
        rect: Rect,
        /// Camera parameters.
        camera: Camera3D,
    },
    /// Additive phosphor dot cloud for vectorscope.
    VectorPoints {
        /// Viewport rectangle (square recommended).
        rect: Rect,
        /// Points in `[-1, 1] x [-1, 1]`.
        points: Vec<Vec2>,
        /// Point color.
        color: Color,
    },
}

/// Immediate-mode raylib-style drawing context passed to [`App::frame`].
pub struct Draw {
    /// Logical width in pixels.
    pub width: f32,
    /// Logical height in pixels.
    pub height: f32,
    /// Current frame input state.
    pub input: InputState,
    /// Recorded draw commands for the backend to execute.
    pub cmds: Vec<DrawCmd>,
    /// Queue of ring-texture row uploads submitted during this frame.
    pub row_uploads: Vec<(RingTexId, Vec<u16>)>,
}

impl Draw {
    /// Create a new drawing context sized `(width, height)`.
    pub fn new(width: f32, height: f32) -> Self {
        Self {
            width,
            height,
            input: InputState::default(),
            cmds: Vec::with_capacity(256),
            row_uploads: Vec::new(),
        }
    }

    /// Prepare the context for a new frame without freeing command buffers.
    pub fn begin_frame(&mut self, width: f32, height: f32) {
        self.width = width;
        self.height = height;
        self.cmds.clear();
        self.row_uploads.clear();
    }

    /// Upload a new spectrogram row (`u16`) to a ring texture.
    #[inline]
    pub fn push_ring_row(&mut self, tex: RingTexId, row: &[u16]) {
        self.row_uploads.push((tex, row.to_vec()));
    }

    /// Clear background color.
    #[inline]
    pub fn clear_background(&mut self, color: Color) {
        self.cmds.push(DrawCmd::Clear(color));
    }

    /// Fill a rectangle.
    #[inline]
    pub fn draw_rectangle_rec(&mut self, rect: Rect, color: Color) {
        self.cmds.push(DrawCmd::FillRect { rect, color });
    }

    /// Draw a rectangle border.
    #[inline]
    pub fn draw_rectangle_lines(&mut self, rect: Rect, thickness: f32, color: Color) {
        self.cmds.push(DrawCmd::StrokeRect {
            rect,
            thickness,
            color,
        });
    }

    /// Draw a line segment.
    #[inline]
    pub fn draw_line_ex(&mut self, a: Vec2, b: Vec2, thickness: f32, color: Color) {
        self.cmds.push(DrawCmd::Line {
            a,
            b,
            thickness,
            color,
        });
    }

    /// Draw a connected polyline strip.
    #[inline]
    pub fn draw_line_strip(&mut self, points: &[Vec2], thickness: f32, color: Color) {
        if points.len() >= 2 {
            self.cmds.push(DrawCmd::LineStrip {
                points: points.to_vec(),
                thickness,
                color,
            });
        }
    }

    /// Draw a vertical gradient fill under a polyline down to `baseline_y`.
    #[inline]
    pub fn draw_filled_curve(
        &mut self,
        points: &[Vec2],
        baseline_y: f32,
        top_color: Color,
        bottom_color: Color,
    ) {
        if points.len() >= 2 {
            self.cmds.push(DrawCmd::FilledCurve {
                points: points.to_vec(),
                baseline_y,
                top_color,
                bottom_color,
            });
        }
    }

    /// Draw a curve filled and stroked using `palette` mapped to each vertex's amplitude.
    #[inline]
    pub fn draw_palette_curve(
        &mut self,
        points: &[Vec2],
        values: &[f32],
        baseline_y: f32,
        palette: crate::colormap::Palette,
    ) {
        if points.len() >= 2 && values.len() == points.len() {
            self.cmds.push(DrawCmd::PaletteCurve {
                points: points.to_vec(),
                values: values.to_vec(),
                baseline_y,
                palette,
            });
        }
    }

    /// Draw monospace text.
    #[inline]
    pub fn draw_text(&mut self, text: &str, x: f32, y: f32, size: f32, color: Color) {
        self.cmds.push(DrawCmd::Text {
            text: text.to_owned(),
            x,
            y,
            size,
            color,
        });
    }

    /// Draw a 2D scrolling spectrogram backed by a circular ring texture.
    #[inline]
    pub fn draw_spectrogram_2d(
        &mut self,
        tex: RingTexId,
        rect: Rect,
        palette: crate::colormap::Palette,
    ) {
        self.cmds.push(DrawCmd::Spectrogram2D { tex, rect, palette });
    }

    /// Draw a 3D GPU-generated heightfield mesh backed by a circular ring texture.
    #[inline]
    pub fn draw_heightfield_3d(&mut self, hf: HeightfieldId, rect: Rect, camera: &Camera3D) {
        self.cmds.push(DrawCmd::Heightfield3D {
            hf,
            rect,
            camera: camera.clone(),
        });
    }

    /// Draw vectorscope points in `[-1, 1] x [-1, 1]`.
    #[inline]
    pub fn draw_vector_points(&mut self, rect: Rect, points: &[Vec2], color: Color) {
        if !points.is_empty() {
            self.cmds.push(DrawCmd::VectorPoints {
                rect,
                points: points.to_vec(),
                color,
            });
        }
    }

    /// Current mouse position.
    #[inline]
    pub fn mouse(&self) -> Vec2 {
        self.input.mouse
    }

    /// Returns `true` if `button` is currently held down.
    #[inline]
    pub fn is_mouse_down(&self, button: MouseButton) -> bool {
        match button {
            MouseButton::Left => self.input.left_down,
            MouseButton::Right => self.input.right_down,
            MouseButton::Middle => self.input.middle_down,
        }
    }

    /// Simple immediate-mode button. Returns `true` when clicked this frame.
    pub fn button(&mut self, rect: Rect, label: &str) -> bool {
        let hovered = rect.contains(self.input.mouse);
        let clicked = hovered && self.input.left_pressed;
        let bg = if hovered {
            Color::rgb(46, 52, 66)
        } else {
            Color::rgb(30, 34, 44)
        };
        let border = if hovered { Color::CYAN } else { Color::BORDER };
        self.draw_rectangle_rec(rect, bg);
        self.draw_rectangle_lines(rect, 1.0, border);
        let text_w = (label.len() as f32) * 6.0;
        let tx = rect.x + (rect.w - text_w).max(4.0) * 0.5;
        let ty = rect.y + (rect.h - 8.0).max(2.0) * 0.5;
        self.draw_text(label, tx, ty, 10.0, Color::TEXT);
        clicked
    }

    /// Immediate-mode selector button: returns `+1` on left-click (next), `-1` on right-click (prev), `0` otherwise.
    pub fn cycle_button(&mut self, rect: Rect, label: &str) -> i8 {
        let hovered = rect.contains(self.input.mouse);
        let dir = if hovered && self.input.left_pressed {
            1
        } else if hovered && self.input.right_pressed {
            -1
        } else {
            0
        };
        let bg = if hovered {
            Color::rgb(46, 52, 66)
        } else {
            Color::rgb(30, 34, 44)
        };
        let border = if hovered { Color::CYAN } else { Color::BORDER };
        self.draw_rectangle_rec(rect, bg);
        self.draw_rectangle_lines(rect, 1.0, border);
        let text_w = (label.len() as f32) * 6.0;
        let tx = rect.x + (rect.w - text_w).max(4.0) * 0.5;
        let ty = rect.y + (rect.h - 8.0).max(2.0) * 0.5;
        self.draw_text(label, tx, ty, 10.0, Color::TEXT);
        dir
    }

    /// Simple immediate-mode tab button. Returns `true` when clicked this frame.
    pub fn tab(&mut self, rect: Rect, label: &str, active: bool) -> bool {
        let hovered = rect.contains(self.input.mouse);
        let clicked = hovered && self.input.left_pressed;
        let bg = if active {
            Color::rgb(36, 52, 66)
        } else if hovered {
            Color::rgb(32, 36, 46)
        } else {
            Color::rgb(20, 22, 28)
        };
        let border = if active { Color::CYAN } else { Color::BORDER };
        let fg = if active { Color::CYAN } else { Color::MUTED };
        self.draw_rectangle_rec(rect, bg);
        self.draw_rectangle_lines(rect, 1.0, border);
        let text_w = (label.len() as f32) * 6.0;
        let tx = rect.x + (rect.w - text_w).max(4.0) * 0.5;
        let ty = rect.y + (rect.h - 8.0).max(2.0) * 0.5;
        self.draw_text(label, tx, ty, 10.0, fg);
        clicked
    }
}

/// Trait implemented by plugin UIs built on `insigh-gfx`.
pub trait App: Send + 'static {
    /// Allocate ring textures, heightfields, and one-time resources.
    fn init(&mut self, _gpu: &mut Gpu) {}

    /// Record draw commands for the current frame.
    fn frame(&mut self, d: &mut Draw);
}
