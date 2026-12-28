//! Software RGBA8 backend implementing the full `insigh-gfx` command set
//! with bilinear ring-texture sampling, anti-aliased lines, smooth gradient curves,
//! and a solid, directional-shaded, z-buffered 3D heightfield mesh.

use crate::api::{
    Camera3D, Color, Draw, DrawCmd, Gpu, HeightfieldDesc, Rect, RingTexId, Vec2,
};
use crate::colormap::Palette;
use crate::font::{Mip, lookup, pixel_lit};

struct RingTex {
    width: usize,
    height: usize,
    data: Vec<u16>,
    head: usize,
}

impl RingTex {
    fn new(width: usize, height: usize) -> Self {
        Self {
            width: width.max(1),
            height: height.max(1),
            data: vec![0; width.max(1) * height.max(1)],
            head: 0,
        }
    }

    fn push_row(&mut self, row: &[u16]) {
        let dst_start = self.head * self.width;
        let copy_len = row.len().min(self.width);
        self.data[dst_start..dst_start + copy_len].copy_from_slice(&row[..copy_len]);
        self.head = (self.head + 1) % self.height;
    }

    #[inline]
    fn texel(&self, x: usize, row_offset: usize) -> f32 {
        let cx = x.min(self.width - 1);
        let ro = row_offset.min(self.height - 1);
        let y = (self.head + self.height - 1 - ro) % self.height;
        (self.data[y * self.width + cx] as f32) / 65535.0
    }

    /// Bilinearly filtered sample from the circular ring texture.
    #[inline]
    fn sample(&self, u: f32, v: f32) -> f32 {
        let fx = (u.clamp(0.0, 1.0) * (self.width - 1) as f32).max(0.0);
        let fy = (v.clamp(0.0, 1.0) * (self.height - 1) as f32).max(0.0);
        let x0 = fx.floor() as usize;
        let y0 = fy.floor() as usize;
        let x1 = (x0 + 1).min(self.width - 1);
        let y1 = (y0 + 1).min(self.height - 1);
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;
        let a = self.texel(x0, y0);
        let b = self.texel(x1, y0);
        let c = self.texel(x0, y1);
        let d = self.texel(x1, y1);
        let top = a + (b - a) * tx;
        let bot = c + (d - c) * tx;
        top + (bot - top) * ty
    }
}

#[derive(Clone, Copy)]
struct ProjectedVert {
    sx: f32,
    sy: f32,
    depth: f32,
    h: f32,
    v: f32,
}

/// CPU/software renderer backing `insigh-gfx` for headless and Linux testing.
pub struct SoftwareBackend {
    /// Target width in pixels.
    pub width: u32,
    /// Target height in pixels.
    pub height: u32,
    /// RGBA8 pixel buffer (`width * height * 4`).
    pub pixels: Vec<u8>,
    zbuf: Vec<f32>,
    ring_textures: Vec<RingTex>,
    heightfields: Vec<HeightfieldDesc>,
}

impl SoftwareBackend {
    /// Create a new software backend and initialize resources registered in `gpu`.
    pub fn new(width: u32, height: u32, gpu: &Gpu) -> Self {
        let ring_textures = gpu
            .ring_textures
            .iter()
            .map(|d| RingTex::new(d.width, d.height))
            .collect();
        let n = (width * height) as usize;
        let mut backend = Self {
            width,
            height,
            pixels: vec![0; n * 4],
            zbuf: vec![f32::INFINITY; n],
            ring_textures,
            heightfields: gpu.heightfields.clone(),
        };
        for (id, row) in &gpu.pending_rows {
            backend.push_row(*id, row);
        }
        backend
    }

    /// Resize the framebuffer if needed.
    pub fn resize(&mut self, width: u32, height: u32) {
        if self.width != width || self.height != height {
            self.width = width;
            self.height = height;
            let n = (width * height) as usize;
            self.pixels.resize(n * 4, 0);
            self.zbuf.resize(n, f32::INFINITY);
        }
    }

    /// Upload a row to a ring texture.
    pub fn push_row(&mut self, id: RingTexId, row: &[u16]) {
        if let Some(tex) = self.ring_textures.get_mut(id.0) {
            tex.push_row(row);
        }
    }

    /// Execute all queued uploads and draw commands from `draw`.
    pub fn render(&mut self, draw: &Draw) {
        let sx = self.width as f32 / draw.width.max(1.0);
        let sy = self.height as f32 / draw.height.max(1.0);
        let s = draw.ui_scale.max(0.5);
        let scale_rect = |r: Rect| Rect::new(r.x * sx, r.y * sy, r.w * sx, r.h * sy);
        let scale_pt = |p: Vec2| Vec2::new(p.x * sx, p.y * sy);
        for (id, row) in &draw.row_uploads {
            self.push_row(*id, row);
        }
        for cmd in &draw.cmds {
            match cmd {
                DrawCmd::Clear(c) => self.clear(*c),
                DrawCmd::FillRect { rect, color } => self.fill_rect(scale_rect(*rect), *color),
                DrawCmd::StrokeRect {
                    rect,
                    thickness,
                    color,
                } => self.stroke_rect(scale_rect(*rect), (*thickness * s).max(1.0), *color),
                DrawCmd::Line {
                    a,
                    b,
                    thickness,
                    color,
                } => self.draw_line_aa(scale_pt(*a), scale_pt(*b), (*thickness * s).max(1.0), *color),
                DrawCmd::LineStrip {
                    points,
                    thickness,
                    color,
                } => {
                    let th = (*thickness * s).max(1.0);
                    for w in points.windows(2) {
                        self.draw_line_aa(scale_pt(w[0]), scale_pt(w[1]), th, *color);
                    }
                }
                DrawCmd::FilledCurve {
                    points,
                    baseline_y,
                    top_color,
                    bottom_color,
                } => {
                    let pts: Vec<Vec2> = points.iter().copied().map(scale_pt).collect();
                    self.draw_filled_curve(&pts, *baseline_y * sy, *top_color, *bottom_color);
                }
                DrawCmd::PaletteCurve {
                    points,
                    values,
                    baseline_y,
                    palette,
                } => {
                    let pts: Vec<Vec2> = points.iter().copied().map(scale_pt).collect();
                    self.draw_palette_curve(&pts, values, *baseline_y * sy, *palette);
                }
                DrawCmd::Text {
                    text,
                    x,
                    y,
                    size,
                    color,
                } => self.draw_text(text, *x * sx, *y * sy, *size * s, *color),
                DrawCmd::Spectrogram2D { tex, rect, palette } => {
                    self.draw_spectrogram_2d(*tex, scale_rect(*rect), *palette)
                }
                DrawCmd::Heightfield3D { hf, rect, camera } => {
                    self.draw_heightfield_3d(hf.0, scale_rect(*rect), camera)
                }
                DrawCmd::VectorPoints {
                    rect,
                    points,
                    color,
                } => self.draw_vector_points(scale_rect(*rect), points, *color),
            }
        }
    }

    #[inline]
    fn blend_px(&mut self, x: i32, y: i32, c: Color) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let idx = ((y as u32 * self.width + x as u32) * 4) as usize;
        if c.a == 255 {
            self.pixels[idx] = c.r;
            self.pixels[idx + 1] = c.g;
            self.pixels[idx + 2] = c.b;
            self.pixels[idx + 3] = 255;
        } else if c.a > 0 {
            let a = c.a as u32;
            let inv = 255 - a;
            self.pixels[idx] = ((c.r as u32 * a + self.pixels[idx] as u32 * inv) / 255) as u8;
            self.pixels[idx + 1] =
                ((c.g as u32 * a + self.pixels[idx + 1] as u32 * inv) / 255) as u8;
            self.pixels[idx + 2] =
                ((c.b as u32 * a + self.pixels[idx + 2] as u32 * inv) / 255) as u8;
            self.pixels[idx + 3] = 255;
        }
    }

    #[inline]
    fn blend_px_alpha(&mut self, x: i32, y: i32, c: Color, coverage: f32) {
        let a = (c.a as f32 * coverage.clamp(0.0, 1.0)).round() as u8;
        if a > 0 {
            self.blend_px(x, y, Color::rgba(c.r, c.g, c.b, a));
        }
    }

    #[inline]
    fn blend_px_clipped(&mut self, x: i32, y: i32, r: Rect, c: Color, coverage: f32) {
        if x < r.x as i32
            || y < r.y as i32
            || x >= (r.x + r.w) as i32
            || y >= (r.y + r.h) as i32
        {
            return;
        }
        self.blend_px_alpha(x, y, c, coverage);
    }

    fn clear(&mut self, c: Color) {
        for px in self.pixels.chunks_exact_mut(4) {
            px[0] = c.r;
            px[1] = c.g;
            px[2] = c.b;
            px[3] = 255;
        }
    }

    fn fill_rect(&mut self, r: Rect, c: Color) {
        let x0 = (r.x.max(0.0) as i32).min(self.width as i32);
        let y0 = (r.y.max(0.0) as i32).min(self.height as i32);
        let x1 = ((r.x + r.w).max(0.0) as i32).min(self.width as i32);
        let y1 = ((r.y + r.h).max(0.0) as i32).min(self.height as i32);
        for y in y0..y1 {
            for x in x0..x1 {
                self.blend_px(x, y, c);
            }
        }
    }

    fn stroke_rect(&mut self, r: Rect, thickness: f32, c: Color) {
        let t = thickness.max(1.0);
        self.fill_rect(Rect::new(r.x, r.y, r.w, t), c);
        self.fill_rect(Rect::new(r.x, r.y + r.h - t, r.w, t), c);
        self.fill_rect(Rect::new(r.x, r.y, t, r.h), c);
        self.fill_rect(Rect::new(r.x + r.w - t, r.y, t, r.h), c);
    }

    /// Xiaolin Wu anti-aliased line segment with crisp sub-pixel coverage.
    fn draw_line_aa(&mut self, a: Vec2, b: Vec2, thickness: f32, c: Color) {
        let mut x0 = a.x;
        let mut y0 = a.y;
        let mut x1 = b.x;
        let mut y1 = b.y;
        let steep = (y1 - y0).abs() > (x1 - x0).abs();
        if steep {
            std::mem::swap(&mut x0, &mut y0);
            std::mem::swap(&mut x1, &mut y1);
        }
        if x0 > x1 {
            std::mem::swap(&mut x0, &mut x1);
            std::mem::swap(&mut y0, &mut y1);
        }
        let dx = x1 - x0;
        let dy = y1 - y0;
        if dx.abs() < 1e-4 {
            self.blend_px(
                if steep { y0.round() as i32 } else { x0.round() as i32 },
                if steep { x0.round() as i32 } else { y0.round() as i32 },
                c,
            );
            return;
        }
        let grad = dy / dx;
        let extra = (thickness - 1.0).max(0.0).min(1.5);
        let mut inter_y = y0;
        let start_x = x0.floor() as i32;
        let end_x = x1.ceil() as i32;
        inter_y += grad * (start_x as f32 - x0);

        for x in start_x..=end_x {
            let iy = inter_y.floor() as i32;
            let frac = inter_y - iy as f32;
            let c0 = 1.0 - frac;
            let c1 = frac;
            if steep {
                self.blend_px_alpha(iy, x, c, c0);
                self.blend_px_alpha(iy + 1, x, c, c1);
                if extra > 0.2 {
                    self.blend_px_alpha(iy - 1, x, c, extra * 0.35 * c0);
                    self.blend_px_alpha(iy + 2, x, c, extra * 0.35 * c1);
                }
            } else {
                self.blend_px_alpha(x, iy, c, c0);
                self.blend_px_alpha(x, iy + 1, c, c1);
                if extra > 0.2 {
                    self.blend_px_alpha(x, iy - 1, c, extra * 0.35 * c0);
                    self.blend_px_alpha(x, iy + 2, c, extra * 0.35 * c1);
                }
            }
            inter_y += grad;
        }
    }

    fn draw_line_aa_clipped(&mut self, a: Vec2, b: Vec2, clip: Rect, c: Color) {
        let mut x0 = a.x;
        let mut y0 = a.y;
        let mut x1 = b.x;
        let mut y1 = b.y;
        let steep = (y1 - y0).abs() > (x1 - x0).abs();
        if steep {
            std::mem::swap(&mut x0, &mut y0);
            std::mem::swap(&mut x1, &mut y1);
        }
        if x0 > x1 {
            std::mem::swap(&mut x0, &mut x1);
            std::mem::swap(&mut y0, &mut y1);
        }
        let dx = x1 - x0;
        if dx.abs() < 1e-4 {
            return;
        }
        let grad = (y1 - y0) / dx;
        let start_x = x0.floor() as i32;
        let end_x = x1.ceil() as i32;
        let mut inter_y = y0 + grad * (start_x as f32 - x0);
        for x in start_x..=end_x {
            let iy = inter_y.floor() as i32;
            let frac = inter_y - iy as f32;
            if steep {
                self.blend_px_clipped(iy, x, clip, c, 1.0 - frac);
                self.blend_px_clipped(iy + 1, x, clip, c, frac);
            } else {
                self.blend_px_clipped(x, iy, clip, c, 1.0 - frac);
                self.blend_px_clipped(x, iy + 1, clip, c, frac);
            }
            inter_y += grad;
        }
    }

    fn draw_filled_curve(&mut self, points: &[Vec2], baseline_y: f32, top: Color, bot: Color) {
        let by = baseline_y.round() as i32;
        for w in points.windows(2) {
            let x0 = w[0].x.floor() as i32;
            let x1 = w[1].x.floor() as i32;
            let span = (w[1].x - w[0].x).max(0.001);
            for x in x0..=x1 {
                if x < 0 || x >= self.width as i32 {
                    continue;
                }
                let t = ((x as f32 - w[0].x) / span).clamp(0.0, 1.0);
                let top_yf = w[0].y + (w[1].y - w[0].y) * t;
                let top_y = top_yf.floor() as i32;
                let edge_cov = 1.0 - (top_yf - top_y as f32);
                let col_h = (by - top_y).max(1) as f32;
                if top_y <= by {
                    self.blend_px_alpha(x, top_y, top, edge_cov);
                }
                for y in (top_y + 1)..=by {
                    let v = ((y - top_y) as f32 / col_h).clamp(0.0, 1.0);
                    let vv = v.powf(0.85);
                    let c = Color::rgba(
                        (top.r as f32 + (bot.r as f32 - top.r as f32) * vv) as u8,
                        (top.g as f32 + (bot.g as f32 - top.g as f32) * vv) as u8,
                        (top.b as f32 + (bot.b as f32 - top.b as f32) * vv) as u8,
                        (top.a as f32 + (bot.a as f32 - top.a as f32) * vv) as u8,
                    );
                    self.blend_px(x, y, c);
                }
            }
        }
    }

    /// Draw a spectrum curve whose fill and crest color follow the active palette by amplitude.
    fn draw_palette_curve(
        &mut self,
        points: &[Vec2],
        values: &[f32],
        baseline_y: f32,
        palette: Palette,
    ) {
        let by = baseline_y.round() as i32;
        for w in 0..(points.len() - 1) {
            let p0 = points[w];
            let p1 = points[w + 1];
            let v0 = values[w].clamp(0.0, 1.0);
            let v1 = values[w + 1].clamp(0.0, 1.0);
            let x0 = p0.x.floor() as i32;
            let x1 = p1.x.floor() as i32;
            let span = (p1.x - p0.x).max(0.001);
            for x in x0..=x1 {
                if x < 0 || x >= self.width as i32 {
                    continue;
                }
                let t = ((x as f32 - p0.x) / span).clamp(0.0, 1.0);
                let top_yf = p0.y + (p1.y - p0.y) * t;
                let amp = (v0 + (v1 - v0) * t).clamp(0.0, 1.0);
                let top_y = top_yf.floor() as i32;
                let edge_cov = 1.0 - (top_yf - top_y as f32);
                let col_h = (by - top_y).max(1) as f32;

                // Bright amplitude-mapped crest color
                let crest = palette.sample((amp * 1.08).clamp(0.08, 1.0));
                if top_y <= by {
                    self.blend_px_alpha(x, top_y, crest, edge_cov);
                }
                // Fill vertically from crest amplitude down to 0 through the palette
                for y in (top_y + 1)..=by {
                    let frac = 1.0 - ((y - top_y) as f32 / col_h).clamp(0.0, 1.0);
                    let level = amp * frac.powf(0.75);
                    let c = palette.sample(level);
                    let alpha = (42.0 + 170.0 * frac.powf(0.9)) as u8;
                    self.blend_px(x, y, Color::rgba(c.r, c.g, c.b, alpha));
                }
            }
            // Crisp AA stroke along top contour colored by segment peak amplitude
            let seg_amp = (v0.max(v1) * 1.1).clamp(0.15, 1.0);
            let line_col = palette.sample(seg_amp);
            self.draw_line_aa(p0, p1, 1.6, line_col);
        }
    }

    fn draw_text(&mut self, text: &str, x: f32, y: f32, size: f32, color: Color) {
        let mip = Mip::choose(size);
        let m = mip.meta();
        let mul = (size / m.height as f32).floor().max(1.0) as i32;
        let mut cx = x.round() as i32;
        let cy = y.round() as i32;
        for ch in text.chars() {
            if ch != ' ' {
                let glyph = lookup(mip, ch);
                for ry in 0..m.height {
                    for rx in 0..m.width {
                        if pixel_lit(glyph, m.row_bytes, rx, ry) {
                            for sy in 0..mul {
                                for sx in 0..mul {
                                    self.blend_px(
                                        cx + rx as i32 * mul + sx,
                                        cy + ry as i32 * mul + sy,
                                        color,
                                    );
                                }
                            }
                        }
                    }
                }
            }
            cx += m.width as i32 * mul;
        }
    }

    fn draw_spectrogram_2d(&mut self, id: RingTexId, r: Rect, palette: Palette) {
        let Some(tex) = self.ring_textures.get(id.0) else {
            return;
        };
        let x0 = (r.x.max(0.0) as i32).min(self.width as i32);
        let y0 = (r.y.max(0.0) as i32).min(self.height as i32);
        let x1 = ((r.x + r.w).max(0.0) as i32).min(self.width as i32);
        let y1 = ((r.y + r.h).max(0.0) as i32).min(self.height as i32);
        let w = r.w.max(1.0);
        let h = r.h.max(1.0);
        for y in y0..y1 {
            let v = ((y as f32) - r.y) / h;
            for x in x0..x1 {
                let u = ((x as f32) - r.x) / w;
                let s = tex.sample(u, v);
                let c = palette.sample(s);
                let idx = ((y as u32 * self.width + x as u32) * 4) as usize;
                self.pixels[idx] = c.r;
                self.pixels[idx + 1] = c.g;
                self.pixels[idx + 2] = c.b;
                self.pixels[idx + 3] = 255;
            }
        }
    }

    /// Solid, directional-shaded, z-buffered 3D heightfield mesh rasterizer.
    fn draw_heightfield_3d(&mut self, hf_idx: usize, r: Rect, cam: &Camera3D) {
        let Some(desc) = self.heightfields.get(hf_idx).copied() else {
            return;
        };
        if self.ring_textures.get(desc.texture.0).is_none() {
            return;
        }
        let (gx_raw, gz_raw) = cam.mesh_res.unwrap_or((desc.grid_x, desc.grid_z));
        let gx = gx_raw.clamp(24, 224);
        let gz = gz_raw.clamp(16, 128);

        // Pre-sample height grid with light separable smoothing for silky ridges
        let mut heights = vec![0.0f32; gx * gz];
        {
            let tex = &self.ring_textures[desc.texture.0];
            for iz in 0..gz {
                let v = iz as f32 / (gz - 1) as f32;
                for ix in 0..gx {
                    let u = ix as f32 / (gx - 1) as f32;
                    heights[iz * gx + ix] = tex.sample(u, v);
                }
            }
        }

        // Subtle dark gradient backdrop inside the 3D viewport
        let x0 = (r.x.max(0.0) as i32).min(self.width as i32);
        let y0 = (r.y.max(0.0) as i32).min(self.height as i32);
        let x1 = ((r.x + r.w).max(0.0) as i32).min(self.width as i32);
        let y1 = ((r.y + r.h).max(0.0) as i32).min(self.height as i32);
        let rh = r.h.max(1.0);
        for y in y0..y1 {
            let t = ((y as f32) - r.y) / rh;
            let bg = Color::rgb(
                (8.0 + t * 5.0) as u8,
                (9.0 + t * 6.0) as u8,
                (14.0 + t * 8.0) as u8,
            );
            for x in x0..x1 {
                let idx = (y as u32 * self.width + x as u32) as usize;
                self.zbuf[idx] = f32::INFINITY;
                let p = idx * 4;
                self.pixels[p] = bg.r;
                self.pixels[p + 1] = bg.g;
                self.pixels[p + 2] = bg.b;
                self.pixels[p + 3] = 255;
            }
        }

        let cy = cam.yaw.cos();
        let sy = cam.yaw.sin();
        let cp = cam.pitch.cos();
        let sp = cam.pitch.sin();
        let cx = r.x + r.w * 0.5 + cam.pan_x * r.w * 0.35;
        let cy_scr = r.y + r.h * 0.58 + cam.pan_y * r.h * 0.35;
        let focal = r.h.min(r.w) * 1.05;

        let project = |px: f32, py: f32, pz: f32| -> Option<(f32, f32, f32)> {
            let rx = px * cy - pz * sy;
            let rz = px * sy + pz * cy;
            let ry = py * cp - rz * sp;
            let dz = py * sp + rz * cp + cam.distance;
            if dz <= 0.15 {
                return None;
            }
            let inv = focal / dz;
            Some((cx + rx * inv, cy_scr - ry * inv, dz))
        };

        // Optional floor reference grid
        if cam.show_grid {
            let grid_col = Color::rgba(46, 54, 72, 110);
            for i in 0..=8 {
                let u = i as f32 / 8.0;
                let gx_w = (u - 0.5) * 1.6;
                if let (Some(a), Some(b)) = (project(gx_w, -0.005, -0.62), project(gx_w, -0.005, 0.62))
                {
                    self.draw_line_aa_clipped(Vec2::new(a.0, a.1), Vec2::new(b.0, b.1), r, grid_col);
                }
            }
            for i in 0..=6 {
                let v = i as f32 / 6.0;
                let gz_w = (v - 0.5) * 1.24;
                if let (Some(a), Some(b)) = (project(-0.8, -0.005, gz_w), project(0.8, -0.005, gz_w))
                {
                    self.draw_line_aa_clipped(Vec2::new(a.0, a.1), Vec2::new(b.0, b.1), r, grid_col);
                }
            }
        }

        // Project all mesh vertices with Z oriented so v=0 (newest live slice) is at the FRONT (+z)
        // and scrolls smoothly toward the BACK (-z).
        let mut verts = vec![
            ProjectedVert {
                sx: 0.0,
                sy: 0.0,
                depth: -1.0,
                h: 0.0,
                v: 0.0,
            };
            gx * gz
        ];
        for iz in 0..gz {
            let v = iz as f32 / (gz - 1) as f32;
            let z = (0.5 - v) * 1.24;
            for ix in 0..gx {
                let u = ix as f32 / (gx - 1) as f32;
                let h = heights[iz * gx + ix];
                let x = (u - 0.5) * 1.6;
                let y = h * cam.height_scale;
                if let Some((sx, sy, depth)) = project(x, y, z) {
                    verts[iz * gx + ix] = ProjectedVert { sx, sy, depth, h, v };
                }
            }
        }

        // Pre-normalized directional light vector
        let lx = -0.35f32;
        let ly = 0.85f32;
        let lz = -0.39f32;
        let dx_world = 1.6 / (gx - 1) as f32;
        let dz_world = 1.24 / (gz - 1) as f32;

        // Rasterize solid shaded quads (2 triangles per cell) with z-buffer
        let clip_x0 = x0;
        let clip_y0 = y0;
        let clip_x1 = x1;
        let clip_y1 = y1;
        let fb_w = self.width as i32;

        for iz in 0..(gz - 1) {
            for ix in 0..(gx - 1) {
                let v00 = verts[iz * gx + ix];
                let v10 = verts[iz * gx + ix + 1];
                let v01 = verts[(iz + 1) * gx + ix];
                let v11 = verts[(iz + 1) * gx + ix + 1];
                if v00.depth <= 0.0 || v10.depth <= 0.0 || v01.depth <= 0.0 || v11.depth <= 0.0 {
                    continue;
                }

                // Approximate surface normal from finite height differences
                let dhx = (v10.h - v00.h) * cam.height_scale / dx_world;
                let dhz = (v01.h - v00.h) * cam.height_scale / dz_world;
                let nx = -dhx;
                let ny = 1.0f32;
                let nz = -dhz;
                let nlen = (nx * nx + ny * ny + nz * nz).sqrt().max(1e-5);
                let ndotl = ((nx * lx + ny * ly + nz * lz) / nlen).clamp(0.0, 1.0);
                let shade = 0.34 + 0.66 * ndotl;

                let h_avg = (v00.h + v10.h + v01.h + v11.h) * 0.25;
                let v_avg = (v00.v + v10.v + v01.v + v11.v) * 0.25;
                let fog = 1.0 - v_avg * 0.62;
                let base_col = cam.palette.sample((h_avg * 1.15).clamp(0.03, 1.0));
                let cr = ((base_col.r as f32 * shade + (h_avg * 22.0) * ndotl) * fog).clamp(6.0, 255.0) as u8;
                let cg = ((base_col.g as f32 * shade + (h_avg * 16.0) * ndotl) * fog).clamp(5.0, 255.0) as u8;
                let cb = ((base_col.b as f32 * shade + (h_avg * 10.0) * ndotl) * fog).clamp(10.0, 255.0) as u8;

                // Two triangles forming the quad
                for tri in [[v00, v10, v11], [v00, v11, v01]] {
                    let a = tri[0];
                    let b = tri[1];
                    let c = tri[2];
                    let denom = (b.sy - c.sy) * (a.sx - c.sx) + (c.sx - b.sx) * (a.sy - c.sy);
                    if denom.abs() < 1e-4 {
                        continue;
                    }
                    let inv_denom = 1.0 / denom;
                    let min_x = a.sx.min(b.sx).min(c.sx).floor().max(clip_x0 as f32) as i32;
                    let max_x = a.sx.max(b.sx).max(c.sx).ceil().min((clip_x1 - 1) as f32) as i32;
                    let min_y = a.sy.min(b.sy).min(c.sy).floor().max(clip_y0 as f32) as i32;
                    let max_y = a.sy.max(b.sy).max(c.sy).ceil().min((clip_y1 - 1) as f32) as i32;

                    for py in min_y..=max_y {
                        let pf_y = py as f32 + 0.5;
                        for px in min_x..=max_x {
                            let pf_x = px as f32 + 0.5;
                            let w0 = ((b.sy - c.sy) * (pf_x - c.sx) + (c.sx - b.sx) * (pf_y - c.sy)) * inv_denom;
                            let w1 = ((c.sy - a.sy) * (pf_x - c.sx) + (a.sx - c.sx) * (pf_y - c.sy)) * inv_denom;
                            let w2 = 1.0 - w0 - w1;
                            if w0 >= -0.002 && w1 >= -0.002 && w2 >= -0.002 {
                                let depth = w0 * a.depth + w1 * b.depth + w2 * c.depth;
                                let idx = (py * fb_w + px) as usize;
                                if depth < self.zbuf[idx] {
                                    self.zbuf[idx] = depth;
                                    let p = idx * 4;
                                    self.pixels[p] = cr;
                                    self.pixels[p + 1] = cg;
                                    self.pixels[p + 2] = cb;
                                    self.pixels[p + 3] = 255;
                                }
                            }
                        }
                    }
                }
            }
        }

        // Optional crisp contour ridge lines drawn on top of the solid surface (front-weighted)
        if cam.show_wireframe {
            let step_z = (gz / 22).max(1);
            for iz in (0..gz).step_by(step_z) {
                let v = iz as f32 / (gz - 1) as f32;
                let fade = (1.0 - v * 0.72).max(0.12);
                for ix in 0..(gx - 1) {
                    let a = verts[iz * gx + ix];
                    let b = verts[iz * gx + ix + 1];
                    if a.depth <= 0.0 || b.depth <= 0.0 {
                        continue;
                    }
                    // Z-test contour line subtly against the surface
                    let mx = ((a.sx + b.sx) * 0.5) as i32;
                    let my = ((a.sy + b.sy) * 0.5) as i32;
                    if mx >= clip_x0 && mx < clip_x1 && my >= clip_y0 && my < clip_y1 {
                        let md = (a.depth + b.depth) * 0.5;
                        let z = self.zbuf[(my * fb_w + mx) as usize];
                        if md > z + 0.025 {
                            continue;
                        }
                    }
                    let h_mid = (a.h + b.h) * 0.5;
                    let base = cam.palette.sample((h_mid * 1.25).clamp(0.18, 1.0));
                    let col = Color::rgba(
                        base.r.saturating_add(28),
                        base.g.saturating_add(24),
                        base.b.saturating_add(20),
                        (125.0 * fade) as u8,
                    );
                    self.draw_line_aa_clipped(Vec2::new(a.sx, a.sy), Vec2::new(b.sx, b.sy), r, col);
                }
            }
        }

        // Front-edge 3D projected frequency labels (always drawn over the grid edge)
        if !cam.freq_labels.is_empty() {
            let lbl_col = Color::rgba(200, 210, 228, 220);
            for (u, label) in &cam.freq_labels {
                let xw = (u.clamp(0.0, 1.0) - 0.5) * 1.6;
                if let Some((sx, sy, _)) = project(xw, -0.02, 0.70) {
                    let tx = sx - (label.len() as f32 * 3.0);
                    let ty = sy + 2.0;
                    if tx >= r.x + 2.0
                        && tx + (label.len() as f32 * 6.0) <= r.x + r.w - 2.0
                        && ty >= r.y + 2.0
                        && ty + 8.0 <= r.y + r.h - 2.0
                    {
                        self.draw_text(label, tx, ty, 8.0, lbl_col);
                    }
                }
            }
        }
    }

    fn draw_vector_points(&mut self, r: Rect, points: &[Vec2], c: Color) {
        let cx = r.x + r.w * 0.5;
        let cy = r.y + r.h * 0.5;
        let rad = r.w.min(r.h) * 0.44;
        for &p in points {
            let sx = (cx + p.x * rad) as i32;
            let sy = (cy - p.y * rad) as i32;
            if sx >= r.x as i32
                && sx < (r.x + r.w) as i32
                && sy >= r.y as i32
                && sy < (r.y + r.h) as i32
            {
                self.blend_px(sx, sy, c);
            }
        }
    }
}
