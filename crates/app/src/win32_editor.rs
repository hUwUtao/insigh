//! Native Win32 + OpenGL 3.3 Core (WGL) embedded editor for Windows CLAP/VST3 hosts.
//!
//! Architecture (zero extra crates, zero host-thread stalls):
//! - Child `HWND` (`CS_OWNDC | WS_CHILD | WS_VISIBLE`) is created on the host UI thread
//!   in `open()` so Win32 parent/child input queues stay clean.
//! - `WndProc` pushes mouse/wheel/resize events into a lock-free `insigh_rt` SPSC queue.
//! - A dedicated 60 FPS render thread (`insigh-win32-gl`) owns the WGL OpenGL 3.3 Core
//!   context (`wglCreateContextAttribsARB` + `GlBackend` + `SwapBuffers`), falling back
//!   automatically to GDI `StretchDIBits` (`SoftwareBackend`) if WGL 3.3 is unavailable.

use crate::ui::AnalyzerView;
use crate::{SharedHub, WorkerCmd};
use insigh_gfx::{App, Draw, GlBackend, Gpu, Key, Modifiers, SoftwareBackend, Vec2};
use insigh_rt::{Consumer, Producer, ring};
use std::ffi::{CString, c_char, c_int, c_uint, c_void};
use std::mem::size_of;
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use truce::core::editor::{Editor, RawWindowHandle};
use truce::prelude::PluginContext;

type HWND = *mut c_void;
type HDC = *mut c_void;
type HGLRC = *mut c_void;
type HINSTANCE = *mut c_void;
type HMODULE = *mut c_void;
type HCURSOR = *mut c_void;
type HBRUSH = *mut c_void;
type HICON = *mut c_void;
type HMENU = *mut c_void;
type WPARAM = usize;
type LPARAM = isize;
type LRESULT = isize;
type BOOL = c_int;
type UINT = c_uint;
type DWORD = u32;
type WORD = u16;
type BYTE = u8;
type LONG = i32;
type ATOM = u16;

const CS_OWNDC: UINT = 0x0020;
const WS_CHILD: DWORD = 0x4000_0000;
const WS_VISIBLE: DWORD = 0x1000_0000;
const WS_CLIPSIBLINGS: DWORD = 0x0400_0000;
const WS_CLIPCHILDREN: DWORD = 0x0200_0000;
const GWLP_USERDATA: c_int = -21;

const WM_SIZE: UINT = 0x0005;
const WM_SETFOCUS: UINT = 0x0007;
const WM_KILLFOCUS: UINT = 0x0008;
const WM_ERASEBKGND: UINT = 0x0014;
const WM_KEYDOWN: UINT = 0x0100;
const WM_KEYUP: UINT = 0x0101;
const WM_CHAR: UINT = 0x0102;
const WM_DEADCHAR: UINT = 0x0103;
const WM_SYSKEYDOWN: UINT = 0x0104;
const WM_SYSKEYUP: UINT = 0x0105;
const WM_SYSCHAR: UINT = 0x0106;
const WM_SYSDEADCHAR: UINT = 0x0107;
const WM_SYSCOMMAND: UINT = 0x0112;
const SC_KEYMENU: WPARAM = 0xF100;
const WM_MOUSEMOVE: UINT = 0x0200;

const VK_SHIFT: c_int = 0x10;
const VK_CONTROL: c_int = 0x11;
const VK_MENU: c_int = 0x12;
const WM_LBUTTONDOWN: UINT = 0x0201;
const WM_LBUTTONUP: UINT = 0x0202;
const WM_RBUTTONDOWN: UINT = 0x0204;
const WM_RBUTTONUP: UINT = 0x0205;
const WM_MBUTTONDOWN: UINT = 0x0207;
const WM_MBUTTONUP: UINT = 0x0208;
const WM_MOUSEWHEEL: UINT = 0x020A;

const IDC_ARROW: *const u16 = 32512 as *const u16;

const PFD_DRAW_TO_WINDOW: DWORD = 0x0000_0004;
const PFD_SUPPORT_OPENGL: DWORD = 0x0000_0020;
const PFD_DOUBLEBUFFER: DWORD = 0x0000_0001;
const PFD_TYPE_RGBA: BYTE = 0;
const PFD_MAIN_PLANE: BYTE = 0;

const WGL_CONTEXT_MAJOR_VERSION_ARB: c_int = 0x2091;
const WGL_CONTEXT_MINOR_VERSION_ARB: c_int = 0x2092;
const WGL_CONTEXT_PROFILE_MASK_ARB: c_int = 0x9126;
const WGL_CONTEXT_CORE_PROFILE_BIT_ARB: c_int = 0x0001;

const BI_RGB: DWORD = 0;
const DIB_RGB_COLORS: UINT = 0;
const SRCCOPY: DWORD = 0x00CC_0020;

#[repr(C)]
struct WNDCLASSEXW {
    cb_size: UINT,
    style: UINT,
    lpfn_wnd_proc: Option<unsafe extern "system" fn(HWND, UINT, WPARAM, LPARAM) -> LRESULT>,
    cb_cls_extra: c_int,
    cb_wnd_extra: c_int,
    h_instance: HINSTANCE,
    h_icon: HICON,
    h_cursor: HCURSOR,
    hbr_background: HBRUSH,
    lpsz_menu_name: *const u16,
    lpsz_class_name: *const u16,
    h_icon_sm: HICON,
}

#[repr(C)]
struct PIXELFORMATDESCRIPTOR {
    n_size: WORD,
    n_version: WORD,
    dw_flags: DWORD,
    i_pixel_type: BYTE,
    c_color_bits: BYTE,
    c_red_bits: BYTE,
    c_red_shift: BYTE,
    c_green_bits: BYTE,
    c_green_shift: BYTE,
    c_blue_bits: BYTE,
    c_blue_shift: BYTE,
    c_alpha_bits: BYTE,
    c_alpha_shift: BYTE,
    c_accum_bits: BYTE,
    c_accum_red_bits: BYTE,
    c_accum_green_bits: BYTE,
    c_accum_blue_bits: BYTE,
    c_accum_alpha_bits: BYTE,
    c_depth_bits: BYTE,
    c_stencil_bits: BYTE,
    c_aux_buffers: BYTE,
    i_layer_type: BYTE,
    b_reserved: BYTE,
    dw_layer_mask: DWORD,
    dw_visible_mask: DWORD,
    dw_damage_mask: DWORD,
}

#[repr(C)]
struct BITMAPINFOHEADER {
    bi_size: DWORD,
    bi_width: LONG,
    bi_height: LONG,
    bi_planes: WORD,
    bi_bit_count: WORD,
    bi_compression: DWORD,
    bi_size_image: DWORD,
    bi_x_pels_per_meter: LONG,
    bi_y_pels_per_meter: LONG,
    bi_clr_used: DWORD,
    bi_clr_important: DWORD,
}

#[repr(C)]
struct BITMAPINFO {
    bmi_header: BITMAPINFOHEADER,
    bmi_colors: [u32; 1],
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(lp_module_name: *const u16) -> HMODULE;
    fn LoadLibraryA(lp_lib_file_name: *const c_char) -> HMODULE;
    fn GetProcAddress(h_module: HMODULE, lp_proc_name: *const c_char) -> *const c_void;
}

#[repr(C)]
#[derive(Default)]
struct RECT {
    left: LONG,
    top: LONG,
    right: LONG,
    bottom: LONG,
}

const SWP_NOZORDER: UINT = 0x0004;
const SWP_NOACTIVATE: UINT = 0x0010;
const SWP_ASYNCWINDOWPOS: UINT = 0x4000;

#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClassExW(lpwcx: *const WNDCLASSEXW) -> ATOM;
    fn UnregisterClassW(lp_class_name: *const u16, h_instance: HINSTANCE) -> BOOL;
    fn CreateWindowExW(
        dw_ex_style: DWORD,
        lp_class_name: *const u16,
        lp_window_name: *const u16,
        dw_style: DWORD,
        x: c_int,
        y: c_int,
        n_width: c_int,
        n_height: c_int,
        h_wnd_parent: HWND,
        h_menu: HMENU,
        h_instance: HINSTANCE,
        lp_param: *mut c_void,
    ) -> HWND;
    fn DestroyWindow(h_wnd: HWND) -> BOOL;
    fn GetClientRect(h_wnd: HWND, lp_rect: *mut RECT) -> BOOL;
    fn MoveWindow(
        h_wnd: HWND,
        x: c_int,
        y: c_int,
        n_width: c_int,
        n_height: c_int,
        b_repaint: BOOL,
    ) -> BOOL;
    fn SetWindowPos(
        h_wnd: HWND,
        h_wnd_insert_after: HWND,
        x: c_int,
        y: c_int,
        cx: c_int,
        cy: c_int,
        u_flags: UINT,
    ) -> BOOL;
    fn DefWindowProcW(h_wnd: HWND, msg: UINT, w_param: WPARAM, l_param: LPARAM) -> LRESULT;
    fn SetWindowLongPtrW(h_wnd: HWND, n_index: c_int, dw_new_long: isize) -> isize;
    fn GetWindowLongPtrW(h_wnd: HWND, n_index: c_int) -> isize;
    fn LoadCursorW(h_instance: HINSTANCE, lp_cursor_name: *const u16) -> HCURSOR;
    fn SetCapture(h_wnd: HWND) -> HWND;
    fn ReleaseCapture() -> BOOL;
    fn SetFocus(h_wnd: HWND) -> HWND;
    fn GetParent(h_wnd: HWND) -> HWND;
    fn PostMessageW(h_wnd: HWND, msg: UINT, w_param: WPARAM, l_param: LPARAM) -> BOOL;
    fn GetKeyState(n_virt_key: c_int) -> i16;
    fn GetDC(h_wnd: HWND) -> HDC;
    fn ReleaseDC(h_wnd: HWND, h_dc: HDC) -> c_int;
}

/// Map a Win32 virtual-key code (`VK_*`) to an [`insigh_gfx::Key`].
/// `VK_SPACE` (`0x20`) intentionally returns `None` so Space always passes through to the DAW.
fn map_vk(vk: usize) -> Option<Key> {
    match vk {
        0x41 => Some(Key::A),
        0x42 => Some(Key::B),
        0x43 => Some(Key::C),
        0x44 => Some(Key::D),
        0x45 => Some(Key::E),
        0x46 => Some(Key::F),
        0x47 => Some(Key::G),
        0x48 => Some(Key::H),
        0x49 => Some(Key::I),
        0x4A => Some(Key::J),
        0x4B => Some(Key::K),
        0x4C => Some(Key::L),
        0x4D => Some(Key::M),
        0x4E => Some(Key::N),
        0x4F => Some(Key::O),
        0x50 => Some(Key::P),
        0x51 => Some(Key::Q),
        0x52 => Some(Key::R),
        0x53 => Some(Key::S),
        0x54 => Some(Key::T),
        0x55 => Some(Key::U),
        0x56 => Some(Key::V),
        0x57 => Some(Key::W),
        0x58 => Some(Key::X),
        0x59 => Some(Key::Y),
        0x5A => Some(Key::Z),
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
        0x70 => Some(Key::F1),
        0x71 => Some(Key::F2),
        0x72 => Some(Key::F3),
        0x73 => Some(Key::F4),
        0x74 => Some(Key::F5),
        0x75 => Some(Key::F6),
        0x76 => Some(Key::F7),
        0x77 => Some(Key::F8),
        0x78 => Some(Key::F9),
        0x79 => Some(Key::F10),
        0x7A => Some(Key::F11),
        0x7B => Some(Key::F12),
        0x1B => Some(Key::Escape),
        0x09 => Some(Key::Tab),
        0x0D => Some(Key::Enter),
        0xBD => Some(Key::Minus),
        0xBB => Some(Key::Equal),
        0xDB => Some(Key::BracketLeft),
        0xDD => Some(Key::BracketRight),
        0xBC => Some(Key::Comma),
        0xBF => Some(Key::Slash),
        0x25 => Some(Key::Left),
        0x26 => Some(Key::Up),
        0x27 => Some(Key::Right),
        0x28 => Some(Key::Down),
        0x24 => Some(Key::Home),
        0x23 => Some(Key::End),
        0x21 => Some(Key::PageUp),
        0x22 => Some(Key::PageDown),
        _ => None,
    }
}

#[inline]
unsafe fn win32_mods() -> Modifiers {
    Modifiers {
        shift: unsafe { GetKeyState(VK_SHIFT) } < 0,
        ctrl: unsafe { GetKeyState(VK_CONTROL) } < 0,
        alt: unsafe { GetKeyState(VK_MENU) } < 0,
    }
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn ChoosePixelFormat(hdc: HDC, ppfd: *const PIXELFORMATDESCRIPTOR) -> c_int;
    fn SetPixelFormat(hdc: HDC, format: c_int, ppfd: *const PIXELFORMATDESCRIPTOR) -> BOOL;
    fn SwapBuffers(hdc: HDC) -> BOOL;
    fn StretchDIBits(
        hdc: HDC,
        x_dest: c_int,
        y_dest: c_int,
        dest_width: c_int,
        dest_height: c_int,
        x_src: c_int,
        y_src: c_int,
        src_width: c_int,
        src_height: c_int,
        lp_bits: *const c_void,
        lpbmi: *const BITMAPINFO,
        i_usage: UINT,
        rop: DWORD,
    ) -> c_int;
}

#[link(name = "opengl32")]
unsafe extern "system" {
    fn wglCreateContext(hdc: HDC) -> HGLRC;
    fn wglDeleteContext(hglrc: HGLRC) -> BOOL;
    fn wglMakeCurrent(hdc: HDC, hglrc: HGLRC) -> BOOL;
    fn wglGetProcAddress(lpsz_proc: *const c_char) -> *const c_void;
}

type WglCreateContextAttribsArbFn =
    unsafe extern "system" fn(HDC, HGLRC, *const c_int) -> HGLRC;
type WglSwapIntervalExtFn = unsafe extern "system" fn(c_int) -> BOOL;

#[derive(Clone, Copy)]
enum WinEvent {
    MouseMove(f32, f32),
    Button { btn: u8, down: bool, x: f32, y: f32 },
    Wheel(f32),
    Resize(u32, u32),
    KeyPress(Key, Modifiers),
    Mods(Modifiers),
    Focus(bool),
}

struct WndUserData {
    tx: Producer<WinEvent>,
}

#[inline]
fn lparam_xy(lp: LPARAM) -> (f32, f32) {
    let x = (lp as u32 & 0xFFFF) as i16 as f32;
    let y = ((lp as u32 >> 16) & 0xFFFF) as i16 as f32;
    (x, y)
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: UINT,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_ERASEBKGND {
        return 1;
    }
    let ud_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut WndUserData;
    if !ud_ptr.is_null() {
        let ud = unsafe { &mut *ud_ptr };
        match msg {
            WM_MOUSEMOVE => {
                let (x, y) = lparam_xy(lparam);
                let _ = ud.tx.push(WinEvent::MouseMove(x, y));
                return 0;
            }
            WM_SETFOCUS => {
                let _ = ud.tx.push(WinEvent::Focus(true));
                return 0;
            }
            WM_KILLFOCUS => {
                let _ = ud.tx.push(WinEvent::Focus(false));
                return 0;
            }
            // Swallow translated character messages and Alt-menu activation so Windows
            // never plays its default system "ding" beep after shortcuts.
            WM_CHAR | WM_DEADCHAR | WM_SYSCHAR | WM_SYSDEADCHAR => {
                return 0;
            }
            WM_SYSCOMMAND if (wparam & 0xFFF0) == SC_KEYMENU => {
                return 0;
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let mut mods = unsafe { win32_mods() };
                if msg == WM_SYSKEYDOWN {
                    mods.alt = true;
                }
                let _ = ud.tx.push(WinEvent::Mods(mods));
                if let Some(key) = map_vk(wparam) {
                    let _ = ud.tx.push(WinEvent::KeyPress(key, mods));
                    return 0;
                }
                // Forward unbound keys (especially VK_SPACE) straight to host DAW parent.
                if !matches!(wparam, 0x10 | 0x11 | 0x12) {
                    let parent = unsafe { GetParent(hwnd) };
                    if !parent.is_null() {
                        unsafe { PostMessageW(parent, msg, wparam, lparam) };
                    }
                }
                return 0;
            }
            WM_KEYUP | WM_SYSKEYUP => {
                let mut mods = unsafe { win32_mods() };
                if wparam == VK_MENU as usize {
                    mods.alt = false;
                }
                let _ = ud.tx.push(WinEvent::Mods(mods));
                if map_vk(wparam).is_none() && !matches!(wparam, 0x10 | 0x11 | 0x12) {
                    let parent = unsafe { GetParent(hwnd) };
                    if !parent.is_null() {
                        unsafe { PostMessageW(parent, msg, wparam, lparam) };
                    }
                }
                return 0;
            }
            WM_LBUTTONDOWN => {
                unsafe {
                    SetCapture(hwnd);
                    SetFocus(hwnd);
                }
                let (x, y) = lparam_xy(lparam);
                let _ = ud.tx.push(WinEvent::Button { btn: 1, down: true, x, y });
                return 0;
            }
            WM_LBUTTONUP => {
                unsafe { ReleaseCapture() };
                let (x, y) = lparam_xy(lparam);
                let _ = ud.tx.push(WinEvent::Button { btn: 1, down: false, x, y });
                return 0;
            }
            WM_MBUTTONDOWN => {
                unsafe { SetCapture(hwnd) };
                let (x, y) = lparam_xy(lparam);
                let _ = ud.tx.push(WinEvent::Button { btn: 2, down: true, x, y });
                return 0;
            }
            WM_MBUTTONUP => {
                unsafe { ReleaseCapture() };
                let (x, y) = lparam_xy(lparam);
                let _ = ud.tx.push(WinEvent::Button { btn: 2, down: false, x, y });
                return 0;
            }
            WM_RBUTTONDOWN => {
                unsafe { SetCapture(hwnd) };
                let (x, y) = lparam_xy(lparam);
                let _ = ud.tx.push(WinEvent::Button { btn: 3, down: true, x, y });
                return 0;
            }
            WM_RBUTTONUP => {
                unsafe { ReleaseCapture() };
                let (x, y) = lparam_xy(lparam);
                let _ = ud.tx.push(WinEvent::Button { btn: 3, down: false, x, y });
                return 0;
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam >> 16) as u16 as i16) as f32 / 120.0;
                let _ = ud.tx.push(WinEvent::Wheel(delta));
                return 0;
            }
            WM_SIZE => {
                let nw = (lparam as u32 & 0xFFFF).max(1);
                let nh = ((lparam as u32 >> 16) & 0xFFFF).max(1);
                let _ = ud.tx.push(WinEvent::Resize(nw, nh));
                return 0;
            }
            _ => {}
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// Embedded Win32 editor with dedicated 60 FPS OpenGL 3.3 Core (WGL) render thread
/// and automatic GDI `StretchDIBits` fallback.
pub struct Win32Editor {
    /// Logical window size reported to `truce` (`size()` / `set_size()`).
    logical_w: u32,
    logical_h: u32,
    /// Host DPI content scale factor delivered via `set_scale_factor()`.
    scale: f64,
    host_scale_bits: Arc<AtomicU32>,
    /// Physical child HWND pixel size shared with the render thread.
    phys_w: Arc<AtomicU32>,
    phys_h: Arc<AtomicU32>,
    stop: Arc<AtomicBool>,
    parent_hwnd: HWND,
    hwnd: HWND,
    class_name: Vec<u16>,
    user_data: *mut WndUserData,
    thread: Option<JoinHandle<()>>,
    hub: Option<Arc<SharedHub>>,
}

// SAFETY: Host calls `Editor` methods on its UI thread; render thread only touches `HWND` via `GetDC`/`GetClientRect`.
unsafe impl Send for Win32Editor {}

impl Win32Editor {
    /// Create a new Win32 editor attached to an optional live `SharedHub`.
    pub fn new(hub: Option<Arc<SharedHub>>) -> Self {
        Self {
            logical_w: 920,
            logical_h: 520,
            scale: 1.0,
            host_scale_bits: Arc::new(AtomicU32::new(1.0f32.to_bits())),
            phys_w: Arc::new(AtomicU32::new(920)),
            phys_h: Arc::new(AtomicU32::new(520)),
            stop: Arc::new(AtomicBool::new(false)),
            parent_hwnd: ptr::null_mut(),
            hwnd: ptr::null_mut(),
            class_name: Vec::new(),
            user_data: ptr::null_mut(),
            thread: None,
            hub,
        }
    }

    /// Compute the target physical pixel size of the child HWND (preferring the actual
    /// attached parent client rect, falling back to `logical * scale`). Must run on UI thread.
    fn compute_physical_size(&self) -> (u32, u32) {
        if !self.parent_hwnd.is_null() {
            let mut rc = RECT::default();
            if unsafe { GetClientRect(self.parent_hwnd, &mut rc) } != 0 {
                let pw = (rc.right - rc.left).max(0) as u32;
                let ph = (rc.bottom - rc.top).max(0) as u32;
                if pw > 0 && ph > 0 {
                    return (pw, ph);
                }
            }
        }
        let s = self.scale.clamp(0.5, 4.0);
        let pw = ((self.logical_w as f64) * s).round().max(1.0) as u32;
        let ph = ((self.logical_h as f64) * s).round().max(1.0) as u32;
        (pw, ph)
    }

    /// Resize the child HWND on the host UI thread to fill 100% of the parent client rect.
    fn sync_child_to_parent(&self) {
        if self.hwnd.is_null() {
            return;
        }
        let (pw, ph) = self.compute_physical_size();
        let mut cur = RECT::default();
        let cur_ok = unsafe { GetClientRect(self.hwnd, &mut cur) } != 0;
        let cur_w = if cur_ok { (cur.right - cur.left).max(0) as u32 } else { 0 };
        let cur_h = if cur_ok { (cur.bottom - cur.top).max(0) as u32 } else { 0 };
        if cur_w != pw || cur_h != ph {
            unsafe {
                MoveWindow(self.hwnd, 0, 0, pw as c_int, ph as c_int, 1);
            }
        }
        self.phys_w.store(pw, Ordering::Relaxed);
        self.phys_h.store(ph, Ordering::Relaxed);
    }
}

impl Drop for Win32Editor {
    fn drop(&mut self) {
        self.close();
    }
}

impl Editor for Win32Editor {
    fn size(&self) -> (u32, u32) {
        // Strictly logical points; truce-vst3/truce-clap scale by host DPI.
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
            self.sync_child_to_parent();
        }
    }

    fn set_size(&mut self, width: u32, height: u32) -> bool {
        self.logical_w = width.max(480);
        self.logical_h = height.max(320);
        self.sync_child_to_parent();
        true
    }

    fn open(&mut self, parent: RawWindowHandle, _context: PluginContext) {
        let parent_hwnd = match parent {
            RawWindowHandle::Win32(ptr) => ptr,
            _ => return,
        };
        if parent_hwnd.is_null() {
            return;
        }
        self.close();
        self.parent_hwnd = parent_hwnd;

        let (pw, ph) = self.compute_physical_size();
        self.phys_w.store(pw, Ordering::Relaxed);
        self.phys_h.store(ph, Ordering::Relaxed);
        let (ev_tx, ev_rx) = ring::<WinEvent>(256);

        let h_inst = unsafe { GetModuleHandleW(ptr::null()) };
        let cls_str = format!("InsighWin32_{:x}\0", self as *const Self as usize);
        let cls_w: Vec<u16> = cls_str.encode_utf16().collect();

        let wc = WNDCLASSEXW {
            cb_size: size_of::<WNDCLASSEXW>() as UINT,
            style: CS_OWNDC,
            lpfn_wnd_proc: Some(wnd_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: h_inst,
            h_icon: ptr::null_mut(),
            h_cursor: unsafe { LoadCursorW(ptr::null_mut(), IDC_ARROW) },
            hbr_background: ptr::null_mut(),
            lpsz_menu_name: ptr::null(),
            lpsz_class_name: cls_w.as_ptr(),
            h_icon_sm: ptr::null_mut(),
        };
        unsafe { RegisterClassExW(&wc) };

        let hwnd = unsafe {
            CreateWindowExW(
                0,
                cls_w.as_ptr(),
                cls_w.as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WS_CLIPCHILDREN,
                0,
                0,
                pw as c_int,
                ph as c_int,
                parent_hwnd,
                ptr::null_mut(),
                h_inst,
                ptr::null_mut(),
            )
        };
        if hwnd.is_null() {
            unsafe { UnregisterClassW(cls_w.as_ptr(), h_inst) };
            return;
        }

        let ud = Box::into_raw(Box::new(WndUserData { tx: ev_tx }));
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, ud as isize) };

        self.parent_hwnd = parent_hwnd;
        self.hwnd = hwnd;
        self.class_name = cls_w;
        self.user_data = ud;

        let stop = Arc::new(AtomicBool::new(false));
        let stop_t = Arc::clone(&stop);
        let width_t = Arc::clone(&self.phys_w);
        let height_t = Arc::clone(&self.phys_h);
        let scale_t = Arc::clone(&self.host_scale_bits);
        let hub = self.hub.clone();
        let parent_raw = parent_hwnd as usize;
        let hwnd_raw = hwnd as usize;

        self.stop = stop;
        self.thread = thread::Builder::new()
            .name("insigh-win32-gl".into())
            .spawn(move || {
                run_win32_loop(
                    parent_raw as HWND,
                    hwnd_raw as HWND,
                    width_t,
                    height_t,
                    scale_t,
                    stop_t,
                    ev_rx,
                    hub,
                );
            })
            .ok();
    }

    fn idle(&mut self) {
        // Keep child HWND locked 1:1 to parent client rect on the host UI thread.
        self.sync_child_to_parent();
    }

    fn close(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
        if !self.hwnd.is_null() {
            unsafe {
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                DestroyWindow(self.hwnd);
            }
            self.hwnd = ptr::null_mut();
        }
        self.parent_hwnd = ptr::null_mut();
        if !self.user_data.is_null() {
            unsafe { drop(Box::from_raw(self.user_data)) };
            self.user_data = ptr::null_mut();
        }
        if !self.class_name.is_empty() {
            let h_inst = unsafe { GetModuleHandleW(ptr::null()) };
            unsafe { UnregisterClassW(self.class_name.as_ptr(), h_inst) };
            self.class_name.clear();
        }
    }
}

enum WinRenderer {
    Gl {
        backend: GlBackend,
        hglrc: HGLRC,
        vsync: bool,
    },
    Gdi {
        backend: SoftwareBackend,
        bgra_buf: Vec<u8>,
    },
}

unsafe fn try_init_wgl(hdc: HDC, w: u32, h: u32, gpu: &Gpu) -> Option<WinRenderer> {
    let pfd = PIXELFORMATDESCRIPTOR {
        n_size: size_of::<PIXELFORMATDESCRIPTOR>() as WORD,
        n_version: 1,
        dw_flags: PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER,
        i_pixel_type: PFD_TYPE_RGBA,
        c_color_bits: 32,
        c_red_bits: 0,
        c_red_shift: 0,
        c_green_bits: 0,
        c_green_shift: 0,
        c_blue_bits: 0,
        c_blue_shift: 0,
        c_alpha_bits: 8,
        c_alpha_shift: 0,
        c_accum_bits: 0,
        c_accum_red_bits: 0,
        c_accum_green_bits: 0,
        c_accum_blue_bits: 0,
        c_accum_alpha_bits: 0,
        c_depth_bits: 24,
        c_stencil_bits: 0,
        c_aux_buffers: 0,
        i_layer_type: PFD_MAIN_PLANE,
        b_reserved: 0,
        dw_layer_mask: 0,
        dw_visible_mask: 0,
        dw_damage_mask: 0,
    };

    let fmt = unsafe { ChoosePixelFormat(hdc, &pfd) };
    if fmt == 0 || unsafe { SetPixelFormat(hdc, fmt, &pfd) } == 0 {
        return None;
    }

    // Create bootstrap legacy context to query wglCreateContextAttribsARB
    let legacy = unsafe { wglCreateContext(hdc) };
    if legacy.is_null() || unsafe { wglMakeCurrent(hdc, legacy) } == 0 {
        if !legacy.is_null() {
            unsafe { wglDeleteContext(legacy) };
        }
        return None;
    }

    let create_attribs_name = b"wglCreateContextAttribsARB\0";
    let create_attribs_ptr = unsafe { wglGetProcAddress(create_attribs_name.as_ptr() as *const c_char) };
    let hglrc = if !create_attribs_ptr.is_null() {
        let create_attribs: WglCreateContextAttribsArbFn =
            unsafe { std::mem::transmute(create_attribs_ptr) };
        let attribs: [c_int; 7] = [
            WGL_CONTEXT_MAJOR_VERSION_ARB,
            3,
            WGL_CONTEXT_MINOR_VERSION_ARB,
            3,
            WGL_CONTEXT_PROFILE_MASK_ARB,
            WGL_CONTEXT_CORE_PROFILE_BIT_ARB,
            0,
        ];
        let core = unsafe { create_attribs(hdc, ptr::null_mut(), attribs.as_ptr()) };
        if !core.is_null() && unsafe { wglMakeCurrent(hdc, core) } != 0 {
            unsafe { wglDeleteContext(legacy) };
            core
        } else {
            if !core.is_null() {
                unsafe { wglDeleteContext(core) };
            }
            legacy
        }
    } else {
        legacy
    };

    // Load opengl32.dll handle for GL 1.1 core functions that wglGetProcAddress returns NULL for
    let gl32 = unsafe { LoadLibraryA(b"opengl32.dll\0".as_ptr() as *const c_char) };
    let gl_backend = unsafe {
        GlBackend::new(w, h, gpu, |name| {
            let Ok(c) = CString::new(name) else {
                return ptr::null();
            };
            let p = wglGetProcAddress(c.as_ptr());
            if !p.is_null()
                && p as usize != 1
                && p as usize != 2
                && p as usize != 3
                && p as isize != -1
            {
                return p;
            }
            if !gl32.is_null() {
                GetProcAddress(gl32, c.as_ptr())
            } else {
                ptr::null()
            }
        })
    };

    // Enable true monitor VSync via wglSwapIntervalEXT(1)
    let swap_interval_ptr =
        unsafe { wglGetProcAddress(b"wglSwapIntervalEXT\0".as_ptr() as *const c_char) };
    let vsync = if !swap_interval_ptr.is_null() {
        let swap_interval: WglSwapIntervalExtFn = unsafe { std::mem::transmute(swap_interval_ptr) };
        unsafe { swap_interval(1) != 0 }
    } else {
        false
    };

    match gl_backend {
        Some(backend) => Some(WinRenderer::Gl {
            backend,
            hglrc,
            vsync,
        }),
        None => {
            unsafe {
                wglMakeCurrent(ptr::null_mut(), ptr::null_mut());
                wglDeleteContext(hglrc);
            }
            None
        }
    }
}

fn run_win32_loop(
    parent_hwnd: HWND,
    hwnd: HWND,
    shared_w: Arc<AtomicU32>,
    shared_h: Arc<AtomicU32>,
    host_scale_bits: Arc<AtomicU32>,
    stop: Arc<AtomicBool>,
    mut ev_rx: Consumer<WinEvent>,
    hub: Option<Arc<SharedHub>>,
) {
    let mut w = shared_w.load(Ordering::Relaxed).max(1);
    let mut h = shared_h.load(Ordering::Relaxed).max(1);

    let hdc = unsafe { GetDC(hwnd) };
    if hdc.is_null() {
        return;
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

    let mut renderer = match unsafe { try_init_wgl(hdc, w, h, &gpu) } {
        Some(r) => r,
        None => WinRenderer::Gdi {
            backend: SoftwareBackend::new(w, h, &gpu),
            bgra_buf: vec![0u8; (w * h * 4) as usize],
        },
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

        // 0. Keep child HWND locked 1:1 to parent client rect using non-blocking SWP_ASYNCWINDOWPOS
        //    (safe cross-thread even when host never calls `idle()`), then sync GL/GDI to child rect.
        if !parent_hwnd.is_null() {
            let mut prc = RECT::default();
            let mut crc = RECT::default();
            if unsafe { GetClientRect(parent_hwnd, &mut prc) } != 0
                && unsafe { GetClientRect(hwnd, &mut crc) } != 0
            {
                let pw = (prc.right - prc.left).max(0) as u32;
                let ph = (prc.bottom - prc.top).max(0) as u32;
                let cw = (crc.right - crc.left).max(0) as u32;
                let ch = (crc.bottom - crc.top).max(0) as u32;
                if pw > 0 && ph > 0 && (pw != cw || ph != ch) {
                    unsafe {
                        SetWindowPos(
                            hwnd,
                            ptr::null_mut(),
                            0,
                            0,
                            pw as c_int,
                            ph as c_int,
                            SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
                        );
                    }
                }
            }
        }
        let mut rc = RECT::default();
        if unsafe { GetClientRect(hwnd, &mut rc) } != 0 {
            let cw = (rc.right - rc.left).max(0) as u32;
            let ch = (rc.bottom - rc.top).max(0) as u32;
            if cw > 0 && ch > 0 && (cw != w || ch != h) {
                w = cw;
                h = ch;
                shared_w.store(w, Ordering::Relaxed);
                shared_h.store(h, Ordering::Relaxed);
                match &mut renderer {
                    WinRenderer::Gl { backend, .. } => backend.resize(w, h),
                    WinRenderer::Gdi { backend, bgra_buf } => {
                        backend.resize(w, h);
                        bgra_buf.resize((w * h * 4) as usize, 0);
                    }
                }
            }
        }

        // 1. Drain Win32 input/resize events from lock-free SPSC queue
        while let Some(ev) = ev_rx.pop() {
            match ev {
                WinEvent::MouseMove(x, y) => phys_mouse = Vec2::new(x, y),
                WinEvent::Button { btn, down, x, y } => {
                    phys_mouse = Vec2::new(x, y);
                    match btn {
                        1 => {
                            if down {
                                draw.input.left_down = true;
                                draw.input.left_pressed = true;
                            } else {
                                draw.input.left_down = false;
                                draw.input.left_released = true;
                            }
                        }
                        2 => draw.input.middle_down = down,
                        3 => {
                            if down && !draw.input.right_down {
                                draw.input.right_pressed = true;
                            }
                            draw.input.right_down = down;
                        }
                        _ => {}
                    }
                }
                WinEvent::Wheel(delta) => draw.input.wheel += delta,
                WinEvent::KeyPress(key, mods) => {
                    draw.input.modifiers = mods;
                    draw.input.push_key(key, mods);
                }
                WinEvent::Mods(mods) => {
                    draw.input.modifiers = mods;
                }
                WinEvent::Focus(focused) => {
                    draw.input.window_focused = focused;
                    if !focused {
                        draw.input.modifiers = Modifiers::NONE;
                    }
                }
                WinEvent::Resize(nw, nh) => {
                    let nw = nw.max(1);
                    let nh = nh.max(1);
                    if nw != w || nh != h {
                        w = nw;
                        h = nh;
                        shared_w.store(w, Ordering::Relaxed);
                        shared_h.store(h, Ordering::Relaxed);
                        match &mut renderer {
                            WinRenderer::Gl { backend, .. } => backend.resize(w, h),
                            WinRenderer::Gdi { backend, bgra_buf } => {
                                backend.resize(w, h);
                                bgra_buf.resize((w * h * 4) as usize, 0);
                            }
                        }
                    }
                }
            }
        }

        // 2. Pull live analysis data from SharedHub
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

        // 3. Render frame on GPU (OpenGL 3.3 Core WGL) or GDI fallback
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
            WinRenderer::Gl { backend, .. } => {
                backend.render(&draw);
                unsafe { SwapBuffers(hdc) };
            }
            WinRenderer::Gdi { backend, bgra_buf } => {
                backend.render(&draw);
                let needed = (w * h * 4) as usize;
                if backend.pixels.len() >= needed && bgra_buf.len() >= needed {
                    for (src, dst) in backend.pixels[..needed]
                        .chunks_exact(4)
                        .zip(bgra_buf[..needed].chunks_exact_mut(4))
                    {
                        dst[0] = src[2];
                        dst[1] = src[1];
                        dst[2] = src[0];
                        dst[3] = 255;
                    }
                    let bmi = BITMAPINFO {
                        bmi_header: BITMAPINFOHEADER {
                            bi_size: size_of::<BITMAPINFOHEADER>() as DWORD,
                            bi_width: w as LONG,
                            bi_height: -(h as LONG), // top-down DIB
                            bi_planes: 1,
                            bi_bit_count: 32,
                            bi_compression: BI_RGB,
                            bi_size_image: 0,
                            bi_x_pels_per_meter: 0,
                            bi_y_pels_per_meter: 0,
                            bi_clr_used: 0,
                            bi_clr_important: 0,
                        },
                        bmi_colors: [0],
                    };
                    unsafe {
                        StretchDIBits(
                            hdc,
                            0,
                            0,
                            w as c_int,
                            h as c_int,
                            0,
                            0,
                            w as c_int,
                            h as c_int,
                            bgra_buf.as_ptr() as *const c_void,
                            &bmi,
                            DIB_RGB_COLORS,
                            SRCCOPY,
                        );
                    }
                }
            }
        }

        let elapsed = frame_start.elapsed();
        match &renderer {
            WinRenderer::Gl { vsync: true, .. } => {
                // SwapBuffers blocks on true monitor VSync (60/120/144/240Hz).
                // Guard only against drivers with VSync forced globally OFF spinning at >500 FPS.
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

    // Clean GPU shutdown
    if let WinRenderer::Gl { backend, hglrc, .. } = renderer {
        drop(backend);
        unsafe {
            wglMakeCurrent(ptr::null_mut(), ptr::null_mut());
            wglDeleteContext(hglrc);
        }
    }
    unsafe { ReleaseDC(hwnd, hdc) };
}
