//! Dedicated-thread native X11 + OpenGL 3.3 (GLX) embedded editor for Linux CLAP/VST3 hosts.
//!
//! Creates a child X11 window inside the host-provided `RawWindowHandle::X11(parent)`
//! with a hardware-accelerated OpenGL 3.3 Core context (`insigh_gfx::GlBackend`),
//! automatically falling back to `SoftwareBackend` (`XPutImage`) if GLX is unavailable.

use crate::ui::AnalyzerView;
use crate::{SharedHub, WorkerCmd};
use insigh_gfx::{App, Draw, GlBackend, Gpu, Key, Modifiers, SoftwareBackend, Vec2};
use std::ffi::{CString, c_char, c_int, c_uint, c_ulong, c_void};
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use truce::core::editor::{Editor, RawWindowHandle};
use truce::prelude::PluginContext;

type Display = c_void;
type Window = c_ulong;
type Drawable = c_ulong;
type Colormap = c_ulong;
type GC = *mut c_void;
type Visual = c_void;
type GLXFBConfig = *mut c_void;
type GLXContext = *mut c_void;

const Z_PIXMAP: c_int = 2;
const INPUT_OUTPUT: c_uint = 1;
const ALLOC_NONE: c_int = 0;

const CW_BACK_PIXEL: c_ulong = 1 << 1;
const CW_BORDER_PIXEL: c_ulong = 1 << 3;
const CW_EVENT_MASK: c_ulong = 1 << 11;
const CW_COLORMAP: c_ulong = 1 << 13;

const KEY_PRESS_MASK: i64 = 1 << 0;
const KEY_RELEASE_MASK: i64 = 1 << 1;
const EXPOSURE_MASK: i64 = 1 << 15;
const BUTTON_PRESS_MASK: i64 = 1 << 2;
const BUTTON_RELEASE_MASK: i64 = 1 << 3;
const POINTER_MOTION_MASK: i64 = 1 << 6;
const STRUCTURE_NOTIFY_MASK: i64 = 1 << 17;
const FOCUS_CHANGE_MASK: i64 = 1 << 21;

const KEY_PRESS: c_int = 2;
const KEY_RELEASE: c_int = 3;
const BUTTON_PRESS: c_int = 4;
const BUTTON_RELEASE: c_int = 5;
const MOTION_NOTIFY: c_int = 6;
const FOCUS_IN: c_int = 9;
const FOCUS_OUT: c_int = 10;
const EXPOSE: c_int = 12;
const CONFIGURE_NOTIFY: c_int = 22;

const SHIFT_MASK: c_uint = 1 << 0;
const CONTROL_MASK: c_uint = 1 << 2;
const MOD1_MASK: c_uint = 1 << 3;
const REVERT_TO_PARENT: c_int = 2;
const CURRENT_TIME: c_ulong = 0;

type KeySym = c_ulong;

const GLX_X_RENDERABLE: c_int = 0x8012;
const GLX_DRAWABLE_TYPE: c_int = 0x8010;
const GLX_RENDER_TYPE: c_int = 0x8011;
const GLX_X_VISUAL_TYPE: c_int = 0x22;
const GLX_RED_SIZE: c_int = 8;
const GLX_GREEN_SIZE: c_int = 9;
const GLX_BLUE_SIZE: c_int = 10;
const GLX_ALPHA_SIZE: c_int = 11;
const GLX_DEPTH_SIZE: c_int = 12;
const GLX_DOUBLEBUFFER: c_int = 5;
const GLX_WINDOW_BIT: c_int = 0x0001;
const GLX_RGBA_BIT: c_int = 0x0001;
const GLX_TRUE_COLOR: c_int = 0x8002;
const GLX_RGBA_TYPE: c_int = 0x8014;
const GLX_CONTEXT_MAJOR_VERSION_ARB: c_int = 0x2091;
const GLX_CONTEXT_MINOR_VERSION_ARB: c_int = 0x2092;
const GLX_CONTEXT_PROFILE_MASK_ARB: c_int = 0x9126;
const GLX_CONTEXT_CORE_PROFILE_BIT_ARB: c_int = 0x0001;

#[repr(C)]
struct XVisualInfo {
    visual: *mut Visual,
    visualid: c_ulong,
    screen: c_int,
    depth: c_int,
    class: c_int,
    red_mask: c_ulong,
    green_mask: c_ulong,
    blue_mask: c_ulong,
    colormap_size: c_int,
    bits_per_rgb: c_int,
}

#[repr(C)]
struct XSetWindowAttributes {
    background_pixmap: c_ulong,
    background_pixel: c_ulong,
    border_pixmap: c_ulong,
    border_pixel: c_ulong,
    bit_gravity: c_int,
    win_gravity: c_int,
    backing_store: c_int,
    backing_planes: c_ulong,
    backing_pixel: c_ulong,
    save_under: c_int,
    event_mask: i64,
    do_not_propagate_mask: i64,
    override_redirect: c_int,
    colormap: Colormap,
    cursor: c_ulong,
}

#[repr(C)]
struct XEvent {
    type_: c_int,
    pad: [i64; 24],
}

#[repr(C)]
struct XKeyEvent {
    type_: c_int,
    serial: c_ulong,
    send_event: c_int,
    display: *mut Display,
    window: Window,
    root: Window,
    subwindow: Window,
    time: c_ulong,
    x: c_int,
    y: c_int,
    x_root: c_int,
    y_root: c_int,
    state: c_uint,
    keycode: c_uint,
    same_screen: c_int,
}

#[repr(C)]
struct XButtonEvent {
    type_: c_int,
    serial: c_ulong,
    send_event: c_int,
    display: *mut Display,
    window: Window,
    root: Window,
    subwindow: Window,
    time: c_ulong,
    x: c_int,
    y: c_int,
    x_root: c_int,
    y_root: c_int,
    state: c_uint,
    button: c_uint,
    same_screen: c_int,
}

#[repr(C)]
struct XMotionEvent {
    type_: c_int,
    serial: c_ulong,
    send_event: c_int,
    display: *mut Display,
    window: Window,
    root: Window,
    subwindow: Window,
    time: c_ulong,
    x: c_int,
    y: c_int,
    x_root: c_int,
    y_root: c_int,
    state: c_uint,
    is_hint: c_char,
    same_screen: c_int,
}

#[repr(C)]
struct XConfigureEvent {
    type_: c_int,
    serial: c_ulong,
    send_event: c_int,
    display: *mut Display,
    event: Window,
    window: Window,
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
    border_width: c_int,
    above: Window,
    override_redirect: c_int,
}

#[repr(C)]
struct XImage {
    _opaque: [u8; 0],
}

#[link(name = "X11")]
unsafe extern "C" {
    fn XInitThreads() -> c_int;
    fn XOpenDisplay(display_name: *const c_char) -> *mut Display;
    fn XCloseDisplay(display: *mut Display) -> c_int;
    fn XDefaultScreen(display: *mut Display) -> c_int;
    fn XRootWindow(display: *mut Display, screen_number: c_int) -> Window;
    fn XDefaultVisual(display: *mut Display, screen_number: c_int) -> *mut Visual;
    fn XDefaultDepth(display: *mut Display, screen_number: c_int) -> c_int;
    fn XCreateColormap(
        display: *mut Display,
        w: Window,
        visual: *mut Visual,
        alloc: c_int,
    ) -> Colormap;
    fn XFreeColormap(display: *mut Display, colormap: Colormap) -> c_int;
    fn XCreateWindow(
        display: *mut Display,
        parent: Window,
        x: c_int,
        y: c_int,
        width: c_uint,
        height: c_uint,
        border_width: c_uint,
        depth: c_int,
        class: c_uint,
        visual: *mut Visual,
        valuemask: c_ulong,
        attributes: *mut XSetWindowAttributes,
    ) -> Window;
    fn XCreateSimpleWindow(
        display: *mut Display,
        parent: Window,
        x: c_int,
        y: c_int,
        width: c_uint,
        height: c_uint,
        border_width: c_uint,
        border: c_ulong,
        background: c_ulong,
    ) -> Window;
    fn XDestroyWindow(display: *mut Display, w: Window) -> c_int;
    fn XSelectInput(display: *mut Display, w: Window, event_mask: i64) -> c_int;
    fn XMapWindow(display: *mut Display, w: Window) -> c_int;
    fn XResizeWindow(display: *mut Display, w: Window, width: c_uint, height: c_uint) -> c_int;
    fn XGetGeometry(
        display: *mut Display,
        d: Drawable,
        root_return: *mut Window,
        x_return: *mut c_int,
        y_return: *mut c_int,
        width_return: *mut c_uint,
        height_return: *mut c_uint,
        border_width_return: *mut c_uint,
        depth_return: *mut c_uint,
    ) -> c_int;
    fn XCreateGC(
        display: *mut Display,
        d: Drawable,
        valuemask: c_ulong,
        values: *mut c_void,
    ) -> GC;
    fn XFreeGC(display: *mut Display, gc: GC) -> c_int;
    fn XPending(display: *mut Display) -> c_int;
    fn XNextEvent(display: *mut Display, event_return: *mut XEvent) -> c_int;
    fn XCreateImage(
        display: *mut Display,
        visual: *mut Visual,
        depth: c_uint,
        format: c_int,
        offset: c_int,
        data: *mut c_char,
        width: c_uint,
        height: c_uint,
        bitmap_pad: c_int,
        bytes_per_line: c_int,
    ) -> *mut XImage;
    fn XPutImage(
        display: *mut Display,
        d: Drawable,
        gc: GC,
        image: *mut XImage,
        src_x: c_int,
        src_y: c_int,
        dest_x: c_int,
        dest_y: c_int,
        width: c_uint,
        height: c_uint,
    ) -> c_int;
    fn XFlush(display: *mut Display) -> c_int;
    fn XFree(data: *mut c_void) -> c_int;
    fn XLookupKeysym(key_event: *mut XKeyEvent, index: c_int) -> KeySym;
    fn XSetInputFocus(
        display: *mut Display,
        focus: Window,
        revert_to: c_int,
        time: c_ulong,
    ) -> c_int;
    fn XSendEvent(
        display: *mut Display,
        w: Window,
        propagate: c_int,
        event_mask: i64,
        event_send: *mut XEvent,
    ) -> c_int;
}

/// Map an X11 `KeySym` to an [`insigh_gfx::Key`].
/// `XK_space` (`0x20`) intentionally returns `None` so Space always passes through to the DAW.
fn map_x11_keysym(sym: KeySym) -> Option<Key> {
    match sym {
        0x61 | 0x41 => Some(Key::A),
        0x62 | 0x42 => Some(Key::B),
        0x63 | 0x43 => Some(Key::C),
        0x64 | 0x44 => Some(Key::D),
        0x65 | 0x45 => Some(Key::E),
        0x66 | 0x46 => Some(Key::F),
        0x67 | 0x47 => Some(Key::G),
        0x68 | 0x48 => Some(Key::H),
        0x69 | 0x49 => Some(Key::I),
        0x6A | 0x4A => Some(Key::J),
        0x6B | 0x4B => Some(Key::K),
        0x6C | 0x4C => Some(Key::L),
        0x6D | 0x4D => Some(Key::M),
        0x6E | 0x4E => Some(Key::N),
        0x6F | 0x4F => Some(Key::O),
        0x70 | 0x50 => Some(Key::P),
        0x71 | 0x51 => Some(Key::Q),
        0x72 | 0x52 => Some(Key::R),
        0x73 | 0x53 => Some(Key::S),
        0x74 | 0x54 => Some(Key::T),
        0x75 | 0x55 => Some(Key::U),
        0x76 | 0x56 => Some(Key::V),
        0x77 | 0x57 => Some(Key::W),
        0x78 | 0x58 => Some(Key::X),
        0x79 | 0x59 => Some(Key::Y),
        0x7A | 0x5A => Some(Key::Z),
        0x30 => Some(Key::Num0),
        0x31 => Some(Key::Num1),
        0x32 => Some(Key::Num2),
        0x33 => Some(Key::Num3),
        0x34 => Some(Key::Num4),
        0x35 => Some(Key::Num5),
        0x36 => Some(Key::Num6),
        0x37 => Some(Key::Num7),
        0x38 => Some(Key::Num8),
        0x39 => Some(Key::Num9),
        0xFFBE => Some(Key::F1),
        0xFFBF => Some(Key::F2),
        0xFFC0 => Some(Key::F3),
        0xFFC1 => Some(Key::F4),
        0xFFC2 => Some(Key::F5),
        0xFFC3 => Some(Key::F6),
        0xFFC4 => Some(Key::F7),
        0xFFC5 => Some(Key::F8),
        0xFFC6 => Some(Key::F9),
        0xFFC7 => Some(Key::F10),
        0xFFC8 => Some(Key::F11),
        0xFFC9 => Some(Key::F12),
        0xFF1B => Some(Key::Escape),
        0xFF09 | 0xFE20 => Some(Key::Tab),
        0xFF0D => Some(Key::Enter),
        0x2D => Some(Key::Minus),
        0x3D | 0x2B => Some(Key::Equal),
        0x5B => Some(Key::BracketLeft),
        0x5D => Some(Key::BracketRight),
        0x2C => Some(Key::Comma),
        0x2F | 0x3F => Some(Key::Slash),
        0xFF51 => Some(Key::Left),
        0xFF52 => Some(Key::Up),
        0xFF53 => Some(Key::Right),
        0xFF54 => Some(Key::Down),
        0xFF50 => Some(Key::Home),
        0xFF57 => Some(Key::End),
        0xFF55 => Some(Key::PageUp),
        0xFF56 => Some(Key::PageDown),
        _ => None,
    }
}

#[inline]
fn x11_mods(state: c_uint) -> Modifiers {
    Modifiers {
        shift: (state & SHIFT_MASK) != 0,
        ctrl: (state & CONTROL_MASK) != 0,
        alt: (state & MOD1_MASK) != 0,
    }
}

#[inline]
fn is_x11_alt_sym(sym: KeySym) -> bool {
    matches!(sym, 0xFFE9 | 0xFFEA) // Alt_L / Alt_R
}

#[inline]
fn is_x11_shift_sym(sym: KeySym) -> bool {
    matches!(sym, 0xFFE1 | 0xFFE2) // Shift_L / Shift_R
}

#[inline]
fn is_x11_ctrl_sym(sym: KeySym) -> bool {
    matches!(sym, 0xFFE3 | 0xFFE4) // Control_L / Control_R
}

#[link(name = "GL")]
unsafe extern "C" {
    fn glXChooseFBConfig(
        dpy: *mut Display,
        screen: c_int,
        attrib_list: *const c_int,
        nelements: *mut c_int,
    ) -> *mut GLXFBConfig;
    fn glXGetVisualFromFBConfig(dpy: *mut Display, config: GLXFBConfig) -> *mut XVisualInfo;
    fn glXCreateNewContext(
        dpy: *mut Display,
        config: GLXFBConfig,
        render_type: c_int,
        share_list: GLXContext,
        direct: c_int,
    ) -> GLXContext;
    fn glXMakeCurrent(dpy: *mut Display, drawable: Drawable, ctx: GLXContext) -> c_int;
    fn glXSwapBuffers(dpy: *mut Display, drawable: Drawable);
    fn glXDestroyContext(dpy: *mut Display, ctx: GLXContext);
    fn glXGetProcAddressARB(proc_name: *const u8) -> *const c_void;
}

type GlxCreateContextAttribsFn = unsafe extern "C" fn(
    *mut Display,
    GLXFBConfig,
    GLXContext,
    c_int,
    *const c_int,
) -> GLXContext;
type GlxSwapIntervalExtFn = unsafe extern "C" fn(*mut Display, Drawable, c_int);
type GlxSwapIntervalMesaSgiFn = unsafe extern "C" fn(c_int) -> c_int;

/// Embedded X11 editor that drives its own 60 FPS GPU (GLX 3.3) or CPU fallback render thread.
pub struct X11Editor {
    logical_w: u32,
    logical_h: u32,
    scale: f64,
    host_scale_bits: Arc<AtomicU32>,
    width: Arc<AtomicU32>,
    height: Arc<AtomicU32>,
    resize_dirty: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    hub: Option<Arc<SharedHub>>,
}

// SAFETY: Only atomic handles and a JoinHandle are stored here.
unsafe impl Send for X11Editor {}

impl X11Editor {
    /// Create a new X11 editor attached to an optional live `SharedHub`.
    pub fn new(hub: Option<Arc<SharedHub>>) -> Self {
        Self {
            logical_w: 920,
            logical_h: 520,
            scale: 1.0,
            host_scale_bits: Arc::new(AtomicU32::new(1.0f32.to_bits())),
            width: Arc::new(AtomicU32::new(920)),
            height: Arc::new(AtomicU32::new(520)),
            resize_dirty: Arc::new(AtomicBool::new(false)),
            stop: Arc::new(AtomicBool::new(false)),
            thread: None,
            hub,
        }
    }
}

impl Drop for X11Editor {
    fn drop(&mut self) {
        self.close();
    }
}

impl Editor for X11Editor {
    fn size(&self) -> (u32, u32) {
        (self.logical_w, self.logical_h)
    }

    fn min_size(&self) -> (u32, u32) {
        (480, 320)
    }

    fn can_resize(&self) -> bool {
        true
    }

    fn set_scale_factor(&mut self, factor: f64) {
        if factor.is_finite() && factor > 0.0 {
            self.scale = factor.clamp(0.5, 4.0);
            self.host_scale_bits
                .store((self.scale as f32).to_bits(), Ordering::Relaxed);
            let pw = ((self.logical_w as f64) * self.scale).round().max(1.0) as u32;
            let ph = ((self.logical_h as f64) * self.scale).round().max(1.0) as u32;
            self.width.store(pw, Ordering::Relaxed);
            self.height.store(ph, Ordering::Relaxed);
            self.resize_dirty.store(true, Ordering::Release);
        }
    }

    fn set_size(&mut self, width: u32, height: u32) -> bool {
        self.logical_w = width.max(480);
        self.logical_h = height.max(320);
        let pw = ((self.logical_w as f64) * self.scale).round().max(1.0) as u32;
        let ph = ((self.logical_h as f64) * self.scale).round().max(1.0) as u32;
        self.width.store(pw, Ordering::Relaxed);
        self.height.store(ph, Ordering::Relaxed);
        self.resize_dirty.store(true, Ordering::Release);
        true
    }

    fn open(&mut self, parent: RawWindowHandle, _context: PluginContext) {
        let parent_win = match parent {
            RawWindowHandle::X11(id) => id as Window,
            _ => return,
        };
        if parent_win == 0 {
            return;
        }
        self.close();

        unsafe {
            XInitThreads();
        }

        let stop = Arc::new(AtomicBool::new(false));
        let stop_t = Arc::clone(&stop);
        let width_t = Arc::clone(&self.width);
        let height_t = Arc::clone(&self.height);
        let scale_t = Arc::clone(&self.host_scale_bits);
        let resize_t = Arc::clone(&self.resize_dirty);
        let hub = self.hub.clone();

        self.stop = stop;
        self.thread = thread::Builder::new()
            .name("insigh-x11-gl".into())
            .spawn(move || {
                run_x11_loop(parent_win, width_t, height_t, scale_t, resize_t, stop_t, hub);
            })
            .ok();
    }

    fn idle(&mut self) {}

    fn close(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
    }
}

enum RenderBackend {
    Gl {
        backend: GlBackend,
        ctx: GLXContext,
        colormap: Colormap,
        vsync: bool,
    },
    Soft {
        backend: SoftwareBackend,
        gc: GC,
        depth: c_int,
        visual: *mut Visual,
        bgrx_buf: Vec<u8>,
    },
}

unsafe fn try_init_glx(
    display: *mut Display,
    screen: c_int,
    parent_win: Window,
    w: u32,
    h: u32,
    gpu: &Gpu,
) -> Option<(Window, RenderBackend)> {
    let fb_attribs: [c_int; 21] = [
        GLX_X_RENDERABLE,
        1,
        GLX_DRAWABLE_TYPE,
        GLX_WINDOW_BIT,
        GLX_RENDER_TYPE,
        GLX_RGBA_BIT,
        GLX_X_VISUAL_TYPE,
        GLX_TRUE_COLOR,
        GLX_RED_SIZE,
        8,
        GLX_GREEN_SIZE,
        8,
        GLX_BLUE_SIZE,
        8,
        GLX_ALPHA_SIZE,
        8,
        GLX_DEPTH_SIZE,
        24,
        GLX_DOUBLEBUFFER,
        1,
        0,
    ];
    let mut count: c_int = 0;
    let configs = unsafe { glXChooseFBConfig(display, screen, fb_attribs.as_ptr(), &mut count) };
    if configs.is_null() || count <= 0 {
        return None;
    }
    let fb_config = unsafe { *configs };
    unsafe { XFree(configs as *mut c_void) };

    let vi = unsafe { glXGetVisualFromFBConfig(display, fb_config) };
    if vi.is_null() {
        return None;
    }
    let (visual, depth) = unsafe { ((*vi).visual, (*vi).depth) };
    unsafe { XFree(vi as *mut c_void) };

    let root = unsafe { XRootWindow(display, screen) };
    let colormap = unsafe { XCreateColormap(display, root, visual, ALLOC_NONE) };
    let mut swa = XSetWindowAttributes {
        background_pixmap: 0,
        background_pixel: 0x0A0B0F,
        border_pixmap: 0,
        border_pixel: 0,
        bit_gravity: 0,
        win_gravity: 0,
        backing_store: 0,
        backing_planes: 0,
        backing_pixel: 0,
        save_under: 0,
        event_mask: KEY_PRESS_MASK
            | KEY_RELEASE_MASK
            | EXPOSURE_MASK
            | BUTTON_PRESS_MASK
            | BUTTON_RELEASE_MASK
            | POINTER_MOTION_MASK
            | STRUCTURE_NOTIFY_MASK
            | FOCUS_CHANGE_MASK,
        do_not_propagate_mask: 0,
        override_redirect: 0,
        colormap,
        cursor: 0,
    };

    let win = unsafe {
        XCreateWindow(
            display,
            parent_win,
            0,
            0,
            w,
            h,
            0,
            depth,
            INPUT_OUTPUT,
            visual,
            CW_BACK_PIXEL | CW_BORDER_PIXEL | CW_EVENT_MASK | CW_COLORMAP,
            &mut swa,
        )
    };
    if win == 0 {
        unsafe { XFreeColormap(display, colormap) };
        return None;
    }
    unsafe {
        XMapWindow(display, win);
        XFlush(display);
    }

    // Request OpenGL 3.3 Core Profile via glXCreateContextAttribsARB
    let proc_name = b"glXCreateContextAttribsARB\0";
    let create_attribs_ptr = unsafe { glXGetProcAddressARB(proc_name.as_ptr()) };
    let ctx = if !create_attribs_ptr.is_null() {
        let create_attribs: GlxCreateContextAttribsFn =
            unsafe { std::mem::transmute(create_attribs_ptr) };
        let ctx_attribs: [c_int; 7] = [
            GLX_CONTEXT_MAJOR_VERSION_ARB,
            3,
            GLX_CONTEXT_MINOR_VERSION_ARB,
            3,
            GLX_CONTEXT_PROFILE_MASK_ARB,
            GLX_CONTEXT_CORE_PROFILE_BIT_ARB,
            0,
        ];
        unsafe { create_attribs(display, fb_config, ptr::null_mut(), 1, ctx_attribs.as_ptr()) }
    } else {
        unsafe { glXCreateNewContext(display, fb_config, GLX_RGBA_TYPE, ptr::null_mut(), 1) }
    };

    if ctx.is_null() || unsafe { glXMakeCurrent(display, win, ctx) } == 0 {
        unsafe {
            if !ctx.is_null() {
                glXDestroyContext(display, ctx);
            }
            XDestroyWindow(display, win);
            XFreeColormap(display, colormap);
        }
        return None;
    }

    let gl_backend = unsafe {
        GlBackend::new(w, h, gpu, |name| {
            let Ok(c) = CString::new(name) else {
                return ptr::null();
            };
            glXGetProcAddressARB(c.as_bytes_with_nul().as_ptr())
        })
    };

    // Enable true monitor VSync via glXSwapIntervalEXT / MESA / SGI
    let vsync = unsafe {
        let p_ext = glXGetProcAddressARB(b"glXSwapIntervalEXT\0".as_ptr());
        if !p_ext.is_null() {
            let f: GlxSwapIntervalExtFn = std::mem::transmute(p_ext);
            f(display, win, 1);
            true
        } else {
            let p_mesa = glXGetProcAddressARB(b"glXSwapIntervalMESA\0".as_ptr());
            if !p_mesa.is_null() {
                let f: GlxSwapIntervalMesaSgiFn = std::mem::transmute(p_mesa);
                f(1) == 0
            } else {
                let p_sgi = glXGetProcAddressARB(b"glXSwapIntervalSGI\0".as_ptr());
                if !p_sgi.is_null() {
                    let f: GlxSwapIntervalMesaSgiFn = std::mem::transmute(p_sgi);
                    f(1) == 0
                } else {
                    false
                }
            }
        }
    };

    match gl_backend {
        Some(backend) => Some((
            win,
            RenderBackend::Gl {
                backend,
                ctx,
                colormap,
                vsync,
            },
        )),
        None => {
            unsafe {
                glXMakeCurrent(display, 0, ptr::null_mut());
                glXDestroyContext(display, ctx);
                XDestroyWindow(display, win);
                XFreeColormap(display, colormap);
            }
            None
        }
    }
}

fn run_x11_loop(
    parent_win: Window,
    shared_w: Arc<AtomicU32>,
    shared_h: Arc<AtomicU32>,
    host_scale_bits: Arc<AtomicU32>,
    resize_dirty: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    hub: Option<Arc<SharedHub>>,
) {
    let mut w = shared_w.load(Ordering::Relaxed).max(480);
    let mut h = shared_h.load(Ordering::Relaxed).max(320);

    let display = unsafe { XOpenDisplay(ptr::null()) };
    if display.is_null() {
        return;
    }
    let screen = unsafe { XDefaultScreen(display) };

    // Query actual attached parent window geometry so child fills 100% (no HiDPI / host-scale margin).
    {
        let (mut root, mut gx, mut gy, mut gw, mut gh, mut bw, mut dp) = (0, 0, 0, 0, 0, 0, 0);
        if unsafe { XGetGeometry(display, parent_win, &mut root, &mut gx, &mut gy, &mut gw, &mut gh, &mut bw, &mut dp) } != 0
            && gw > 0
            && gh > 0
        {
            w = gw;
            h = gh;
            shared_w.store(w, Ordering::Relaxed);
            shared_h.store(h, Ordering::Relaxed);
        }
    }

    let mut view = AnalyzerView::new();
    let user_prefs = view.export_user_prefs();
    if let Some(hub) = &hub {
        if let Ok(st) = hub.ui_state.lock() {
            view.apply_state(*st);
        }
    }
    // Global VIEW-tab user preferences always override per-session DAW state.
    view.apply_user_prefs(user_prefs);
    let mut gpu = Gpu::new();
    view.init(&mut gpu);

    // Prefer OpenGL 3.3 Core (GLX) hardware acceleration; fall back seamlessly to SoftwareBackend.
    let (window, mut renderer) = match unsafe { try_init_glx(display, screen, parent_win, w, h, &gpu) }
    {
        Some(pair) => pair,
        None => {
            let (win, gc, depth, visual) = unsafe {
                let visual = XDefaultVisual(display, screen);
                let depth = XDefaultDepth(display, screen);
                let win = XCreateSimpleWindow(display, parent_win, 0, 0, w, h, 0, 0, 0x0A0B0F);
                XSelectInput(
                    display,
                    win,
                    KEY_PRESS_MASK
                        | KEY_RELEASE_MASK
                        | EXPOSURE_MASK
                        | BUTTON_PRESS_MASK
                        | BUTTON_RELEASE_MASK
                        | POINTER_MOTION_MASK
                        | STRUCTURE_NOTIFY_MASK
                        | FOCUS_CHANGE_MASK,
                );
                XMapWindow(display, win);
                let gc = XCreateGC(display, win, 0, ptr::null_mut());
                XFlush(display);
                (win, gc, depth, visual)
            };
            (
                win,
                RenderBackend::Soft {
                    backend: SoftwareBackend::new(w, h, &gpu),
                    gc,
                    depth,
                    visual,
                    bgrx_buf: vec![0u8; (w * h * 4) as usize],
                },
            )
        }
    };

    let mut draw = Draw::new(w as f32, h as f32);
    let mut phys_mouse = Vec2::new(0.0, 0.0);
    let mut last_history_len = 0usize;
    let mut last_take_epoch = hub
        .as_ref()
        .map(|h| h.take_epoch.load(Ordering::Acquire))
        .unwrap_or(0);
    let frame_budget = Duration::from_millis(16);

    while !stop.load(Ordering::Acquire) {
        let frame_start = Instant::now();

        // 1. Keep child window locked 1:1 to parent geometry + handle host-requested resize
        {
            let (mut root, mut gx, mut gy, mut gw, mut gh, mut bw, mut dp) = (0, 0, 0, 0, 0, 0, 0);
            if unsafe { XGetGeometry(display, parent_win, &mut root, &mut gx, &mut gy, &mut gw, &mut gh, &mut bw, &mut dp) } != 0
                && gw > 0
                && gh > 0
                && (gw != w || gh != h)
            {
                w = gw;
                h = gh;
                shared_w.store(w, Ordering::Relaxed);
                shared_h.store(h, Ordering::Relaxed);
                match &mut renderer {
                    RenderBackend::Gl { backend, .. } => backend.resize(w, h),
                    RenderBackend::Soft {
                        backend, bgrx_buf, ..
                    } => {
                        backend.resize(w, h);
                        bgrx_buf.resize((w * h * 4) as usize, 0);
                    }
                }
                unsafe {
                    XResizeWindow(display, window, w, h);
                }
            }
        }
        if resize_dirty.swap(false, Ordering::AcqRel) {
            let nw = shared_w.load(Ordering::Relaxed).max(1);
            let nh = shared_h.load(Ordering::Relaxed).max(1);
            if nw != w || nh != h {
                w = nw;
                h = nh;
                match &mut renderer {
                    RenderBackend::Gl { backend, .. } => backend.resize(w, h),
                    RenderBackend::Soft {
                        backend, bgrx_buf, ..
                    } => {
                        backend.resize(w, h);
                        bgrx_buf.resize((w * h * 4) as usize, 0);
                    }
                }
                unsafe {
                    XResizeWindow(display, window, w, h);
                }
            }
        }

        // 2. Drain all pending X11 input/window events
        unsafe {
            while XPending(display) > 0 {
                let mut ev = XEvent {
                    type_: 0,
                    pad: [0; 24],
                };
                XNextEvent(display, &mut ev);
                match ev.type_ {
                    MOTION_NOTIFY => {
                        let m = &*(&ev as *const XEvent as *const XMotionEvent);
                        phys_mouse = Vec2::new(m.x as f32, m.y as f32);
                    }
                    FOCUS_IN => {
                        draw.input.window_focused = true;
                    }
                    FOCUS_OUT => {
                        draw.input.window_focused = false;
                        draw.input.modifiers = Modifiers::NONE;
                    }
                    KEY_PRESS => {
                        let k = &mut *(&mut ev as *mut XEvent as *mut XKeyEvent);
                        let sym = XLookupKeysym(k, 0);
                        let mut mods = x11_mods(k.state);
                        if is_x11_alt_sym(sym) {
                            mods.alt = true;
                        }
                        if is_x11_shift_sym(sym) {
                            mods.shift = true;
                        }
                        if is_x11_ctrl_sym(sym) {
                            mods.ctrl = true;
                        }
                        draw.input.modifiers = mods;
                        if let Some(key) = map_x11_keysym(sym) {
                            draw.input.push_key(key, mods);
                        } else if !is_x11_alt_sym(sym)
                            && !is_x11_shift_sym(sym)
                            && !is_x11_ctrl_sym(sym)
                        {
                            // Forward unbound keys (especially Spacebar) to host DAW window.
                            k.window = parent_win;
                            XSendEvent(display, parent_win, 1, KEY_PRESS_MASK, &mut ev);
                            XFlush(display);
                        }
                    }
                    KEY_RELEASE => {
                        let k = &mut *(&mut ev as *mut XEvent as *mut XKeyEvent);
                        let sym = XLookupKeysym(k, 0);
                        let mut mods = x11_mods(k.state);
                        if is_x11_alt_sym(sym) {
                            mods.alt = false;
                        }
                        if is_x11_shift_sym(sym) {
                            mods.shift = false;
                        }
                        if is_x11_ctrl_sym(sym) {
                            mods.ctrl = false;
                        }
                        draw.input.modifiers = mods;
                        if map_x11_keysym(sym).is_none()
                            && !is_x11_alt_sym(sym)
                            && !is_x11_shift_sym(sym)
                            && !is_x11_ctrl_sym(sym)
                        {
                            k.window = parent_win;
                            XSendEvent(display, parent_win, 1, KEY_RELEASE_MASK, &mut ev);
                            XFlush(display);
                        }
                    }
                    BUTTON_PRESS => {
                        let b = &*(&ev as *const XEvent as *const XButtonEvent);
                        phys_mouse = Vec2::new(b.x as f32, b.y as f32);
                        XSetInputFocus(display, window, REVERT_TO_PARENT, CURRENT_TIME);
                        draw.input.window_focused = true;
                        match b.button {
                            1 => {
                                draw.input.left_down = true;
                                draw.input.left_pressed = true;
                            }
                            2 => draw.input.middle_down = true,
                            3 => {
                                draw.input.right_down = true;
                                draw.input.right_pressed = true;
                            }
                            4 => draw.input.wheel += 1.0,
                            5 => draw.input.wheel -= 1.0,
                            _ => {}
                        }
                    }
                    BUTTON_RELEASE => {
                        let b = &*(&ev as *const XEvent as *const XButtonEvent);
                        phys_mouse = Vec2::new(b.x as f32, b.y as f32);
                        match b.button {
                            1 => {
                                draw.input.left_down = false;
                                draw.input.left_released = true;
                            }
                            2 => draw.input.middle_down = false,
                            3 => draw.input.right_down = false,
                            _ => {}
                        }
                    }
                    CONFIGURE_NOTIFY => {
                        let c = &*(&ev as *const XEvent as *const XConfigureEvent);
                        if c.width > 0 && c.height > 0 {
                            let nw = c.width as u32;
                            let nh = c.height as u32;
                            if nw != w || nh != h {
                                w = nw;
                                h = nh;
                                shared_w.store(w, Ordering::Relaxed);
                                shared_h.store(h, Ordering::Relaxed);
                                match &mut renderer {
                                    RenderBackend::Gl { backend, .. } => backend.resize(w, h),
                                    RenderBackend::Soft {
                                        backend, bgrx_buf, ..
                                    } => {
                                        backend.resize(w, h);
                                        bgrx_buf.resize((w * h * 4) as usize, 0);
                                    }
                                }
                            }
                        }
                    }
                    EXPOSE => {}
                    _ => {}
                }
            }
        }

        // 3. Pull live analysis data from SharedHub
        if let Some(hub) = &hub {
            let epoch = hub.take_epoch.load(Ordering::Acquire);
            if epoch != last_take_epoch {
                last_take_epoch = epoch;
                view.clear_history();
                view.story_view.reset_live();
                last_history_len = 0;
            }
            if let Ok(mut rx) = hub.snapshot_rx.try_lock() {
                if rx.update() {
                    view.update_snapshot(*rx.output());
                }
            }
            if let Ok(mut rx) = hub.spectrum_rx.try_lock() {
                if rx.update() {
                    let s = rx.output();
                    if view.spectrum.bins.len() != s.bins.len() {
                        view.spectrum.bins.resize(s.bins.len(), 0.0);
                        view.spectrum.hold.resize(s.hold.len(), 0.0);
                    }
                    view.spectrum.bins.copy_from_slice(&s.bins);
                    view.spectrum.hold.copy_from_slice(&s.hold);
                    view.spectrum.sample_rate = s.sample_rate;
                    view.spectrum.min_freq = s.min_freq;
                    view.spectrum.max_freq = s.max_freq;
                    view.spectrum.seq = s.seq;
                }
            }
            if let Ok(mut rx) = hub.row_rx.try_lock() {
                let mut count = 0;
                while count < 16 {
                    if let Some(row) = rx.pop() {
                        view.pending_rows.push(row);
                        count += 1;
                    } else {
                        break;
                    }
                }
            }
            if let Ok(mut rx) = hub.vec_rx.try_lock() {
                if rx.update() {
                    let pts = rx.output();
                    view.vectorscope.clear();
                    view.vectorscope.extend_from_slice(pts);
                }
            }
            if let Ok(st) = hub.story.try_lock() {
                view.story_view.sync_from(&st);
            }
            // Push link role/mode/strength lock-free to audio/worker threads & read Slave ghost curve if MAIN
            hub.link_role.store(view.link_role.to_u8(), Ordering::Release);
            hub.slave_mode.store(view.slave_mode.to_u8(), Ordering::Release);
            hub.match_strength_pct
                .store(view.match_strength_pct, Ordering::Release);
            if view.link_role == crate::link::LinkRole::Main {
                crate::link::global_link_bus().read_slave_spectrum(&mut view.slave_spectrum);
            } else {
                view.slave_spectrum.clear();
            }
            view.dropped_samples = hub.dropped_samples.load(Ordering::Relaxed);

            if (view.loudness_history.is_empty() && last_history_len > 0) || view.pending_reset {
                view.pending_reset = false;
                if let Ok(mut tx) = hub.cmd_tx.try_lock() {
                    let _ = tx.push(WorkerCmd::ResetIntegrated);
                }
            }
            if let Some(p) = view.pending_lint_profile.take() {
                if let Ok(mut tx) = hub.cmd_tx.try_lock() {
                    let _ = tx.push(WorkerCmd::SetLintProfile(p));
                }
            }
            if view.pending_export {
                view.pending_export = false;
                if let Ok(mut tx) = hub.cmd_tx.try_lock() {
                    let _ = tx.push(WorkerCmd::ExportReport);
                }
            }
            if let Some(scale) = view.pending_freq_scale.take() {
                if let Ok(mut tx) = hub.cmd_tx.try_lock() {
                    let _ = tx.push(WorkerCmd::SetFreqScale(scale));
                }
            }
            if let Some(rate) = view.pending_decay_rate.take() {
                if let Ok(mut tx) = hub.cmd_tx.try_lock() {
                    let _ = tx.push(WorkerCmd::SetDecayRate(rate));
                }
            }
            if let Some((sz, win)) = view.pending_fft_config.take() {
                if let Ok(mut tx) = hub.cmd_tx.try_lock() {
                    let _ = tx.push(WorkerCmd::SetFftConfig(sz, win));
                }
            }
            if let Some(mode) = view.pending_analysis_mode.take() {
                if let Ok(mut tx) = hub.cmd_tx.try_lock() {
                    let _ = tx.push(WorkerCmd::SetAnalysisMode(mode));
                }
            }
            if let Some(tmode) = view.pending_transform_mode.take() {
                if let Ok(mut tx) = hub.cmd_tx.try_lock() {
                    let _ = tx.push(WorkerCmd::SetTransformMode(tmode));
                }
            }
            last_history_len = view.loudness_history.len();
        }

        // 4. Record frame & render on GPU (OpenGL 3.3) or fallback CPU
        let host_scale = f32::from_bits(host_scale_bits.load(Ordering::Relaxed)).clamp(0.5, 4.0);
        let eff_scale = view.effective_ui_scale(w, h, host_scale);
        draw.input.mouse = Vec2::new(phys_mouse.x / eff_scale, phys_mouse.y / eff_scale);
        draw.begin_frame_scaled(w, h, eff_scale);
        view.frame(&mut draw);
        draw.input.end_frame();
        if let Some(hub) = &hub {
            if let Ok(mut slot) = hub.ui_state.try_lock() {
                *slot = view.export_state();
            }
        }

        match &mut renderer {
            RenderBackend::Gl { backend, .. } => {
                backend.render(&draw);
                unsafe { glXSwapBuffers(display, window) };
            }
            RenderBackend::Soft {
                backend,
                gc,
                depth,
                visual,
                bgrx_buf,
            } => {
                backend.render(&draw);
                let needed = (w * h * 4) as usize;
                if backend.pixels.len() >= needed && bgrx_buf.len() >= needed {
                    for (src, dst) in backend.pixels[..needed]
                        .chunks_exact(4)
                        .zip(bgrx_buf[..needed].chunks_exact_mut(4))
                    {
                        dst[0] = src[2];
                        dst[1] = src[1];
                        dst[2] = src[0];
                        dst[3] = 255;
                    }
                    unsafe {
                        let img = XCreateImage(
                            display,
                            *visual,
                            *depth as c_uint,
                            Z_PIXMAP,
                            0,
                            bgrx_buf.as_mut_ptr() as *mut c_char,
                            w,
                            h,
                            32,
                            (w * 4) as c_int,
                        );
                        if !img.is_null() {
                            XPutImage(display, window, *gc, img, 0, 0, 0, 0, w, h);
                            XFree(img as *mut c_void);
                            XFlush(display);
                        }
                    }
                }
            }
        }

        let elapsed = frame_start.elapsed();
        match &renderer {
            RenderBackend::Gl { vsync: true, .. } => {
                // glXSwapBuffers paces to the actual monitor refresh rate (60/120/144/240Hz).
                // Guard only against drivers with VSync forced globally OFF spinning >500 FPS.
                if elapsed < Duration::from_millis(2) {
                    thread::sleep(Duration::from_millis(2));
                }
            }
            _ => {
                if elapsed < frame_budget {
                    thread::sleep(frame_budget - elapsed);
                }
            }
        }
    }

    // Clean shutdown
    match renderer {
        RenderBackend::Gl {
            backend,
            ctx,
            colormap,
            ..
        } => {
            drop(backend);
            unsafe {
                glXMakeCurrent(display, 0, ptr::null_mut());
                glXDestroyContext(display, ctx);
                if window != 0 {
                    XDestroyWindow(display, window);
                }
                XFreeColormap(display, colormap);
                XCloseDisplay(display);
            }
        }
        RenderBackend::Soft { gc, .. } => unsafe {
            if !gc.is_null() {
                XFreeGC(display, gc);
            }
            if window != 0 {
                XDestroyWindow(display, window);
            }
            XCloseDisplay(display);
        },
    }
}
