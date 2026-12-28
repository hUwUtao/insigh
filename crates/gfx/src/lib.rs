//! Simple raylib-style immediate-mode graphics API for Insigh.
//!
//! Public surface is intentionally small: `App`, `Gpu`, `Draw`, `Color`, `Rect`,
//! `Vec2`, `Camera3D`, ring textures (`R16Unorm`), GPU heightfields, and minimal
//! UI widgets (`button`, `tab`).
//!
//! The backend trait isolates platform rendering:
//! - Software/CPU rasterizer backend (default on Linux/headless for fast tests and PNG output)
//! - Native GPU backends (D3D11 on Windows, Metal on macOS, GL 3.3 on Linux) via `Backend`

#![warn(missing_docs)]

pub mod api;
pub mod colormap;
pub mod font;
pub mod gl;
pub mod png;
pub mod software;

pub use api::{
    App, Camera3D, Color, Draw, DrawCmd, Gpu, HeightfieldDesc, HeightfieldId, InputState, Key,
    Modifiers, MouseButton, Rect, RingTexDesc, RingTexFormat, RingTexId, Vec2,
};
pub use colormap::{Palette, Theme};
pub use gl::GlBackend;
pub use software::SoftwareBackend;
