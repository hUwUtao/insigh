//! Compact multi-mip embedded monospace bitmap font store (37.9 KB, zero dependencies)
//! with GPU-ready single-texture `R8` atlas unpacking.
//!
//! Glyph bitmaps are sourced from <https://github.com/fcambus/spleen> (BSD-2-Clause,
//! Copyright (c) 2018-2026 Frederic Cambus), packed into `assets/spleen.bin` across
//! 6 exact pixel sizes (`5x8`, `6x12`, `8x16`, `12x24`, `16x32`, `32x64`).
//!
//! Each mip stores 96 contiguous glyphs:
//! - Indices `0..95`: printable ASCII `0x20` (`' '`) through `0x7E` (`'~'`).
//! - Index `95`: solid-white fallback block (all active pixels set), also used as
//!   `SOLID_UV` so untextured 2D geometry shares the same GPU batch draw call as text.
//!
//! Each glyph row is packed MSB-first into `row_bytes = (width + 7) / 8` bytes
//! (`bit 7` of byte 0 = column 0). Fixed-width cells ensure numeric readouts never jitter.

/// Number of glyph columns per mip inside the GPU atlas (`16 * 6 = 96` glyphs).
pub const ATLAS_COLS: usize = 16;

/// Number of glyph rows per mip inside the GPU atlas (`16 * 6 = 96` glyphs).
pub const ATLAS_ROWS: usize = 6;

/// Width in texels of the stacked `R8` GPU font atlas (`512`, matches `16 * 32`).
pub const ATLAS_WIDTH: usize = 512;

/// Height in texels of the stacked `R8` GPU font atlas (`48+72+96+144+192+384 = 936`).
pub const ATLAS_HEIGHT: usize = 936;

const FIRST_ASCII: u8 = 0x20;
const LAST_ASCII: u8 = 0x7E;
const FALLBACK_INDEX: usize = (LAST_ASCII - FIRST_ASCII) as usize + 1;
const GLYPH_COUNT: usize = FALLBACK_INDEX + 1;

const TOTAL_BIN_BYTES: usize = 38_784;

static FONT_BIN: &[u8; TOTAL_BIN_BYTES] = include_bytes!("../assets/spleen.bin");

/// Available Spleen bitmap mip levels (exact pixel dimensions).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mip {
    /// 5x8 pixels (8 bytes/glyph).
    S5x8 = 0,
    /// 6x12 pixels (12 bytes/glyph).
    S6x12 = 1,
    /// 8x16 pixels (16 bytes/glyph).
    S8x16 = 2,
    /// 12x24 pixels (48 bytes/glyph).
    S12x24 = 3,
    /// 16x32 pixels (64 bytes/glyph).
    S16x32 = 4,
    /// 32x64 pixels (256 bytes/glyph).
    S32x64 = 5,
}

/// All 6 Spleen mip levels in ascending size order.
pub const ALL_MIPS: [Mip; 6] = [
    Mip::S5x8,
    Mip::S6x12,
    Mip::S8x16,
    Mip::S12x24,
    Mip::S16x32,
    Mip::S32x64,
];

/// Metadata for one mip level inside `FONT_BIN` and the stacked GPU atlas.
#[derive(Clone, Copy, Debug)]
pub struct MipMeta {
    /// Glyph cell width in pixels (includes built-in inter-character spacing).
    pub width: usize,
    /// Glyph cell height in pixels.
    pub height: usize,
    /// Bytes per bitmap row (`(width + 7) / 8`, MSB-first).
    pub row_bytes: usize,
    /// Bytes per glyph (`row_bytes * height`).
    pub glyph_bytes: usize,
    /// Byte offset of this mip's 96-glyph table in `FONT_BIN`.
    pub bin_offset: usize,
    /// Top Y offset in texels inside the stacked `ATLAS_WIDTH x ATLAS_HEIGHT` atlas.
    pub atlas_y: usize,
}

const MIP_TABLE: [MipMeta; 6] = [
    MipMeta { width: 5,  height: 8,  row_bytes: 1, glyph_bytes: 8,   bin_offset: 0,      atlas_y: 0   },
    MipMeta { width: 6,  height: 12, row_bytes: 1, glyph_bytes: 12,  bin_offset: 768,    atlas_y: 48  },
    MipMeta { width: 8,  height: 16, row_bytes: 1, glyph_bytes: 16,  bin_offset: 1_920,  atlas_y: 120 },
    MipMeta { width: 12, height: 24, row_bytes: 2, glyph_bytes: 48,  bin_offset: 3_456,  atlas_y: 216 },
    MipMeta { width: 16, height: 32, row_bytes: 2, glyph_bytes: 64,  bin_offset: 8_064,  atlas_y: 360 },
    MipMeta { width: 32, height: 64, row_bytes: 4, glyph_bytes: 256, bin_offset: 14_208, atlas_y: 552 },
];

impl Mip {
    /// Return layout metadata for this mip level.
    #[inline]
    pub const fn meta(self) -> MipMeta {
        MIP_TABLE[self as usize]
    }

    /// Select the smallest Spleen mip whose native height is `>= target_px_height`
    /// (in physical screen pixels) so text never overscales and only underscales.
    #[inline]
    pub fn choose(target_px_height: f32) -> Self {
        if target_px_height <= 8.0 {
            Self::S5x8
        } else if target_px_height <= 12.0 {
            Self::S6x12
        } else if target_px_height <= 16.0 {
            Self::S8x16
        } else if target_px_height <= 24.0 {
            Self::S12x24
        } else if target_px_height <= 32.0 {
            Self::S16x32
        } else {
            Self::S32x64
        }
    }
}

/// Normalized UV coordinate pointing to the center of the solid-white fallback glyph
/// in `S5x8` (`0xFF` coverage), allowing untextured 2D geometry to share the same
/// GPU batch shader and draw call as atlas-textured text.
pub const SOLID_UV: [f32; 2] = [
    (((FALLBACK_INDEX % ATLAS_COLS) * 5) as f32 + 2.5) / ATLAS_WIDTH as f32,
    (((FALLBACK_INDEX / ATLAS_COLS) * 8) as f32 + 4.0) / ATLAS_HEIGHT as f32,
];

#[inline]
const fn glyph_index(ch: char) -> usize {
    if ch.is_ascii() {
        let b = ch as u8;
        if b >= FIRST_ASCII && b <= LAST_ASCII {
            (b - FIRST_ASCII) as usize
        } else {
            FALLBACK_INDEX
        }
    } else {
        FALLBACK_INDEX
    }
}

/// Look up the packed glyph bitmap for `(mip, ch)` directly from the embedded binary store.
///
/// Returns a `&'static [u8]` slice of length `mip.meta().glyph_bytes` (`row_bytes * height`),
/// stored row-major top-to-bottom, MSB-first per row (`(row[x / 8] >> (7 - (x % 8))) & 1`).
#[inline]
pub fn lookup(mip: Mip, ch: char) -> &'static [u8] {
    let m = mip.meta();
    let start = m.bin_offset + glyph_index(ch) * m.glyph_bytes;
    &FONT_BIN[start..start + m.glyph_bytes]
}

/// Test whether pixel `(x, y)` is lit in a packed glyph slice returned by [`lookup`].
#[inline]
pub fn pixel_lit(data: &[u8], row_bytes: usize, x: usize, y: usize) -> bool {
    (data[y * row_bytes + (x >> 3)] & (0x80 >> (x & 7))) != 0
}

/// Return normalized `[u0, v0, u1, v1]` texture coordinates for `(mip, ch)` inside [`atlas_r8`].
#[inline]
pub fn glyph_uv(mip: Mip, ch: char) -> [f32; 4] {
    let m = mip.meta();
    let idx = glyph_index(ch);
    let col = idx % ATLAS_COLS;
    let row = idx / ATLAS_COLS;
    let u0 = (col * m.width) as f32 / ATLAS_WIDTH as f32;
    let v0 = (m.atlas_y + row * m.height) as f32 / ATLAS_HEIGHT as f32;
    let u1 = ((col + 1) * m.width) as f32 / ATLAS_WIDTH as f32;
    let v1 = (m.atlas_y + (row + 1) * m.height) as f32 / ATLAS_HEIGHT as f32;
    [u0, v0, u1, v1]
}

/// Unpack all 6 mips from the compact embedded store into a single GPU-ready
/// `ATLAS_WIDTH x ATLAS_HEIGHT` (`512 x 936`) `R8` (`0x00` / `0xFF`) texture atlas.
pub fn atlas_r8() -> Vec<u8> {
    let mut pixels = vec![0u8; ATLAS_WIDTH * ATLAS_HEIGHT];
    for mip in ALL_MIPS {
        let m = mip.meta();
        for idx in 0..GLYPH_COUNT {
            let col = idx % ATLAS_COLS;
            let row = idx / ATLAS_COLS;
            let base_x = col * m.width;
            let base_y = m.atlas_y + row * m.height;
            let start = m.bin_offset + idx * m.glyph_bytes;
            let glyph = &FONT_BIN[start..start + m.glyph_bytes];
            for ry in 0..m.height {
                let dst_row = (base_y + ry) * ATLAS_WIDTH + base_x;
                for rx in 0..m.width {
                    if pixel_lit(glyph, m.row_bytes, rx, ry) {
                        pixels[dst_row + rx] = 0xFF;
                    }
                }
            }
        }
    }
    pixels
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_store_layout_and_slices() {
        assert_eq!(FONT_BIN.len(), TOTAL_BIN_BYTES);
        let base = FONT_BIN.as_ptr() as usize;
        let end = base + FONT_BIN.len();

        for mip in ALL_MIPS {
            let m = mip.meta();
            for code in FIRST_ASCII..=LAST_ASCII {
                let data = lookup(mip, code as char);
                assert_eq!(data.len(), m.glyph_bytes);
                let ptr = data.as_ptr() as usize;
                assert!(ptr >= base && ptr + data.len() <= end);
            }
            // Space is blank, fallback is lit
            assert!(lookup(mip, ' ').iter().all(|&b| b == 0));
            assert!(lookup(mip, '\0').iter().any(|&b| b != 0));
            assert_eq!(lookup(mip, 'é'), lookup(mip, '\0'));
        }
    }

    #[test]
    fn mip_selection_covers_ui_scales() {
        assert_eq!(Mip::choose(8.0), Mip::S5x8);
        assert_eq!(Mip::choose(10.0), Mip::S6x12);
        assert_eq!(Mip::choose(12.0), Mip::S6x12);
        assert_eq!(Mip::choose(14.0), Mip::S8x16);
        assert_eq!(Mip::choose(16.0), Mip::S8x16);
        assert_eq!(Mip::choose(20.0), Mip::S12x24);
        assert_eq!(Mip::choose(24.0), Mip::S12x24);
        assert_eq!(Mip::choose(28.0), Mip::S16x32);
        assert_eq!(Mip::choose(32.0), Mip::S16x32);
        assert_eq!(Mip::choose(48.0), Mip::S32x64);
        assert_eq!(Mip::choose(64.0), Mip::S32x64);
    }

    #[test]
    fn atlas_unpacks_all_mips_and_solid_uv() {
        let atlas = atlas_r8();
        assert_eq!(atlas.len(), ATLAS_WIDTH * ATLAS_HEIGHT);

        let sx = (SOLID_UV[0] * ATLAS_WIDTH as f32) as usize;
        let sy = (SOLID_UV[1] * ATLAS_HEIGHT as f32) as usize;
        assert_eq!(atlas[sy * ATLAS_WIDTH + sx], 0xFF);

        for mip in ALL_MIPS {
            let m = mip.meta();
            for ch in [' ', 'A', 'I', 'i', '0', '[', ']', '~'] {
                let [u0, v0, u1, v1] = glyph_uv(mip, ch);
                let x0 = (u0 * ATLAS_WIDTH as f32).round() as usize;
                let y0 = (v0 * ATLAS_HEIGHT as f32).round() as usize;
                let x1 = (u1 * ATLAS_WIDTH as f32).round() as usize;
                let y1 = (v1 * ATLAS_HEIGHT as f32).round() as usize;
                assert_eq!(x1 - x0, m.width);
                assert_eq!(y1 - y0, m.height);

                let glyph = lookup(mip, ch);
                for ry in 0..m.height {
                    for rx in 0..m.width {
                        let expected = if pixel_lit(glyph, m.row_bytes, rx, ry) {
                            0xFF
                        } else {
                            0x00
                        };
                        assert_eq!(atlas[(y0 + ry) * ATLAS_WIDTH + (x0 + rx)], expected);
                    }
                }
            }
        }
    }
}
