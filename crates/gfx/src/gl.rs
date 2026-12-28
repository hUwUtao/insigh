//! Zero-dependency OpenGL 3.3 Core GPU backend for `insigh-gfx`.
//!
//! Platform-agnostic: takes any `loader: impl FnMut(&str) -> *const c_void`
//! (e.g., `glXGetProcAddressARB` on Linux or `wglGetProcAddress` on Windows).
//!
//! GPU pipelines:
//! 1. `batch_prog`: single-draw batched 2D UI, AA curves, palette-mapped spectrum, vectorscope, text
//! 2. `spec2d_prog`: bilinear `GL_R16` circular ring-texture spectrogram + 1D palette LUT
//! 3. `hf3d_prog`: zero-VBO GPU-generated heightfield mesh (`gl_VertexID`) with hardware depth test,
//!    finite-difference surface normals, directional shading, and depth fog.

use crate::api::{
    Camera3D, Color, Draw, DrawCmd, Gpu, HeightfieldDesc, Rect, RingTexId, Vec2,
};
use crate::colormap::Palette;
use crate::font::{ATLAS_HEIGHT, ATLAS_WIDTH, Mip, SOLID_UV, atlas_r8, glyph_uv};
use std::ffi::{CString, c_char, c_int, c_uint, c_void};
use std::mem::size_of;
use std::ptr;

type GLenum = c_uint;
type GLbitfield = c_uint;
type GLuint = c_uint;
type GLint = c_int;
type GLsizei = c_int;
type GLboolean = u8;
type GLfloat = f32;
type GLsizeiptr = isize;
type GLintptr = isize;

const GL_FALSE: GLboolean = 0;
const GL_DEPTH_BUFFER_BIT: GLbitfield = 0x0000_0100;
const GL_COLOR_BUFFER_BIT: GLbitfield = 0x0000_4000;
const GL_TRIANGLES: GLenum = 0x0004;
const GL_SRC_ALPHA: GLenum = 0x0302;
const GL_ONE_MINUS_SRC_ALPHA: GLenum = 0x0303;
const GL_DEPTH_TEST: GLenum = 0x0B71;
const GL_BLEND: GLenum = 0x0BE2;
const GL_SCISSOR_TEST: GLenum = 0x0C11;
const GL_UNPACK_ALIGNMENT: GLenum = 0x0CF5;
const GL_TEXTURE_2D: GLenum = 0x0DE1;
const GL_UNSIGNED_BYTE: GLenum = 0x1401;
const GL_UNSIGNED_SHORT: GLenum = 0x1403;
const GL_FLOAT: GLenum = 0x1406;
const GL_RED: GLenum = 0x1903;
const GL_RGBA: GLenum = 0x1908;
const GL_RGBA8: GLenum = 0x8058;
const GL_R8: GLenum = 0x8229;
const GL_R16: GLenum = 0x822A;
const GL_NEAREST: GLint = 0x2600;
const GL_LINEAR: GLint = 0x2601;
const GL_REPEAT: GLint = 0x2901;
const GL_CLAMP_TO_EDGE: GLint = 0x812F;
const GL_TEXTURE_MAG_FILTER: GLenum = 0x2800;
const GL_TEXTURE_MIN_FILTER: GLenum = 0x2801;
const GL_TEXTURE_WRAP_S: GLenum = 0x2802;
const GL_TEXTURE_WRAP_T: GLenum = 0x2803;
const GL_TEXTURE0: GLenum = 0x84C0;
const GL_TEXTURE1: GLenum = 0x84C1;
const GL_ARRAY_BUFFER: GLenum = 0x8892;
const GL_STREAM_DRAW: GLenum = 0x88E0;
const GL_FRAGMENT_SHADER: GLenum = 0x8B30;
const GL_VERTEX_SHADER: GLenum = 0x8B31;
const GL_COMPILE_STATUS: GLenum = 0x8B81;
const GL_LINK_STATUS: GLenum = 0x8B82;
const GL_LEQUAL: GLenum = 0x0203;

#[allow(non_snake_case)]
struct GlFns {
    Viewport: unsafe extern "system" fn(GLint, GLint, GLsizei, GLsizei),
    Scissor: unsafe extern "system" fn(GLint, GLint, GLsizei, GLsizei),
    Enable: unsafe extern "system" fn(GLenum),
    Disable: unsafe extern "system" fn(GLenum),
    BlendFunc: unsafe extern "system" fn(GLenum, GLenum),
    DepthFunc: unsafe extern "system" fn(GLenum),
    ClearColor: unsafe extern "system" fn(GLfloat, GLfloat, GLfloat, GLfloat),
    Clear: unsafe extern "system" fn(GLbitfield),
    PixelStorei: unsafe extern "system" fn(GLenum, GLint),
    GenTextures: unsafe extern "system" fn(GLsizei, *mut GLuint),
    DeleteTextures: unsafe extern "system" fn(GLsizei, *const GLuint),
    ActiveTexture: unsafe extern "system" fn(GLenum),
    BindTexture: unsafe extern "system" fn(GLenum, GLuint),
    TexParameteri: unsafe extern "system" fn(GLenum, GLenum, GLint),
    TexImage2D: unsafe extern "system" fn(
        GLenum,
        GLint,
        GLint,
        GLsizei,
        GLsizei,
        GLint,
        GLenum,
        GLenum,
        *const c_void,
    ),
    TexSubImage2D: unsafe extern "system" fn(
        GLenum,
        GLint,
        GLint,
        GLint,
        GLsizei,
        GLsizei,
        GLenum,
        GLenum,
        *const c_void,
    ),
    GenVertexArrays: unsafe extern "system" fn(GLsizei, *mut GLuint),
    DeleteVertexArrays: unsafe extern "system" fn(GLsizei, *const GLuint),
    BindVertexArray: unsafe extern "system" fn(GLuint),
    GenBuffers: unsafe extern "system" fn(GLsizei, *mut GLuint),
    DeleteBuffers: unsafe extern "system" fn(GLsizei, *const GLuint),
    BindBuffer: unsafe extern "system" fn(GLenum, GLuint),
    BufferData: unsafe extern "system" fn(GLenum, GLsizeiptr, *const c_void, GLenum),
    BufferSubData: unsafe extern "system" fn(GLenum, GLintptr, GLsizeiptr, *const c_void),
    EnableVertexAttribArray: unsafe extern "system" fn(GLuint),
    VertexAttribPointer:
        unsafe extern "system" fn(GLuint, GLint, GLenum, GLboolean, GLsizei, *const c_void),
    CreateShader: unsafe extern "system" fn(GLenum) -> GLuint,
    ShaderSource: unsafe extern "system" fn(GLuint, GLsizei, *const *const c_char, *const GLint),
    CompileShader: unsafe extern "system" fn(GLuint),
    GetShaderiv: unsafe extern "system" fn(GLuint, GLenum, *mut GLint),
    DeleteShader: unsafe extern "system" fn(GLuint),
    CreateProgram: unsafe extern "system" fn() -> GLuint,
    AttachShader: unsafe extern "system" fn(GLuint, GLuint),
    LinkProgram: unsafe extern "system" fn(GLuint),
    GetProgramiv: unsafe extern "system" fn(GLuint, GLenum, *mut GLint),
    DeleteProgram: unsafe extern "system" fn(GLuint),
    UseProgram: unsafe extern "system" fn(GLuint),
    GetUniformLocation: unsafe extern "system" fn(GLuint, *const c_char) -> GLint,
    Uniform1i: unsafe extern "system" fn(GLint, GLint),
    Uniform1f: unsafe extern "system" fn(GLint, GLfloat),
    Uniform2f: unsafe extern "system" fn(GLint, GLfloat, GLfloat),
    Uniform4f: unsafe extern "system" fn(GLint, GLfloat, GLfloat, GLfloat, GLfloat),
    DrawArrays: unsafe extern "system" fn(GLenum, GLint, GLsizei),
}

impl GlFns {
    unsafe fn load<F: FnMut(&str) -> *const c_void>(mut get: F) -> Option<Self> {
        macro_rules! load_fn {
            ($name:literal) => {{
                let p = get($name);
                if p.is_null() {
                    return None;
                }
                unsafe { std::mem::transmute(p) }
            }};
        }
        Some(Self {
            Viewport: load_fn!("glViewport"),
            Scissor: load_fn!("glScissor"),
            Enable: load_fn!("glEnable"),
            Disable: load_fn!("glDisable"),
            BlendFunc: load_fn!("glBlendFunc"),
            DepthFunc: load_fn!("glDepthFunc"),
            ClearColor: load_fn!("glClearColor"),
            Clear: load_fn!("glClear"),
            PixelStorei: load_fn!("glPixelStorei"),
            GenTextures: load_fn!("glGenTextures"),
            DeleteTextures: load_fn!("glDeleteTextures"),
            ActiveTexture: load_fn!("glActiveTexture"),
            BindTexture: load_fn!("glBindTexture"),
            TexParameteri: load_fn!("glTexParameteri"),
            TexImage2D: load_fn!("glTexImage2D"),
            TexSubImage2D: load_fn!("glTexSubImage2D"),
            GenVertexArrays: load_fn!("glGenVertexArrays"),
            DeleteVertexArrays: load_fn!("glDeleteVertexArrays"),
            BindVertexArray: load_fn!("glBindVertexArray"),
            GenBuffers: load_fn!("glGenBuffers"),
            DeleteBuffers: load_fn!("glDeleteBuffers"),
            BindBuffer: load_fn!("glBindBuffer"),
            BufferData: load_fn!("glBufferData"),
            BufferSubData: load_fn!("glBufferSubData"),
            EnableVertexAttribArray: load_fn!("glEnableVertexAttribArray"),
            VertexAttribPointer: load_fn!("glVertexAttribPointer"),
            CreateShader: load_fn!("glCreateShader"),
            ShaderSource: load_fn!("glShaderSource"),
            CompileShader: load_fn!("glCompileShader"),
            GetShaderiv: load_fn!("glGetShaderiv"),
            DeleteShader: load_fn!("glDeleteShader"),
            CreateProgram: load_fn!("glCreateProgram"),
            AttachShader: load_fn!("glAttachShader"),
            LinkProgram: load_fn!("glLinkProgram"),
            GetProgramiv: load_fn!("glGetProgramiv"),
            DeleteProgram: load_fn!("glDeleteProgram"),
            UseProgram: load_fn!("glUseProgram"),
            GetUniformLocation: load_fn!("glGetUniformLocation"),
            Uniform1i: load_fn!("glUniform1i"),
            Uniform1f: load_fn!("glUniform1f"),
            Uniform2f: load_fn!("glUniform2f"),
            Uniform4f: load_fn!("glUniform4f"),
            DrawArrays: load_fn!("glDrawArrays"),
        })
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Vert2D {
    x: f32,
    y: f32,
    u: f32,
    v: f32,
    r: f32,
    g: f32,
    b: f32,
    a: f32,
}

struct GlRingTex {
    tex: GLuint,
    width: usize,
    height: usize,
    head: usize,
}

const BATCH_VS: &str = r#"#version 330 core
layout(location = 0) in vec2 a_pos;
layout(location = 1) in vec2 a_uv;
layout(location = 2) in vec4 a_col;
uniform vec2 u_res;
out vec2 v_uv;
out vec4 v_col;
void main() {
    vec2 ndc = vec2((a_pos.x / u_res.x) * 2.0 - 1.0, 1.0 - (a_pos.y / u_res.y) * 2.0);
    gl_Position = vec4(ndc, 0.0, 1.0);
    v_uv = a_uv;
    v_col = a_col;
}
"#;

const BATCH_FS: &str = r#"#version 330 core
uniform sampler2D u_font;
in vec2 v_uv;
in vec4 v_col;
out vec4 o_col;
void main() {
    float cov = texture(u_font, v_uv).r;
    o_col = vec4(v_col.rgb, v_col.a * cov);
}
"#;

const SPEC2D_VS: &str = r#"#version 330 core
uniform vec4 u_rect; // x, y, w, h in pixels
uniform vec2 u_res;
out vec2 v_uv;
void main() {
    vec2 corners[6] = vec2[](
        vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(1.0, 1.0),
        vec2(0.0, 0.0), vec2(1.0, 1.0), vec2(0.0, 1.0)
    );
    vec2 uv = corners[gl_VertexID];
    vec2 px = u_rect.xy + uv * u_rect.zw;
    vec2 ndc = vec2((px.x / u_res.x) * 2.0 - 1.0, 1.0 - (px.y / u_res.y) * 2.0);
    gl_Position = vec4(ndc, 0.0, 1.0);
    v_uv = uv;
}
"#;

const SPEC2D_FS: &str = r#"#version 330 core
uniform sampler2D u_hist;
uniform sampler2D u_lut;
uniform float u_head;
uniform float u_rows;
in vec2 v_uv;
out vec4 o_col;
void main() {
    float v_safe = clamp(v_uv.y, 0.0, 1.0) * max(u_rows - 2.0, 1.0) / u_rows;
    float row = fract((u_head - 1.0) / u_rows - v_safe + 0.5 / u_rows);
    float s = texture(u_hist, vec2(v_uv.x, row)).r;
    vec3 col = texture(u_lut, vec2(clamp(s, 0.0, 1.0), 0.5)).rgb;
    o_col = vec4(col, 1.0);
}
"#;

const HF3D_VS: &str = r#"#version 330 core
uniform sampler2D u_hist;
uniform vec2 u_grid;       // gx, gz
uniform float u_head;
uniform float u_rows;
uniform float u_height;
uniform vec4 u_cam;        // yaw, pitch, dist, aspect
uniform vec2 u_pan;        // pan_x, pan_y
out float v_h;
out float v_v;
out float v_shade;
out vec2 v_uv;
out float v_skirt;         // 0.0 = top surface, 1.0 = side-fill wall
out float v_skirt_y;       // 1.0 = top crease rim, 0.0 = floor base
out float v_front_edge;    // 1.0 on front live spectrum crease

// Seam-safe ring lookup: maps uv.y in [0, 1] strictly inside [0.5, u_rows - 1.5]
// so GL_LINEAR never blends across the newest/oldest row wrap boundary (kills flicker).
float sample_raw(vec2 uv) {
    float u = clamp(uv.x, 0.0, 1.0);
    float v_safe = clamp(uv.y, 0.0, 1.0) * max(u_rows - 2.0, 1.0) / u_rows;
    float row = fract((u_head - 1.0) / u_rows - v_safe + 0.5 / u_rows);
    return textureLod(u_hist, vec2(u, row), 0.0).r;
}

// Gentle 3-tap horizontal filter to remove bin-level shimmer while keeping sharp peaks.
float sample_h(vec2 uv, float du) {
    float c = sample_raw(uv);
    float l = sample_raw(vec2(max(uv.x - du * 0.5, 0.0), uv.y));
    float r = sample_raw(vec2(min(uv.x + du * 0.5, 1.0), uv.y));
    return 0.56 * c + 0.22 * (l + r);
}

void main() {
    int gx = int(u_grid.x);
    int gz = int(u_grid.y);
    int cx = gx - 1;
    int cz = gz - 1;
    int top_quads = cx * cz;
    int quad = gl_VertexID / 6;
    int sub = gl_VertexID % 6;

    float du = 1.0 / float(cx);
    float dv = 1.0 / float(cz);

    vec2 uv = vec2(0.0);
    float h = 0.0;
    float wy = 0.0;
    float skirt = 0.0;
    float skirt_y = 1.0;
    float front_edge = 0.0;
    vec3 n = vec3(0.0, 1.0, 0.0);

    if (quad < top_quads) {
        // Main heightfield surface
        int ix = quad % cx;
        int iz = quad / cx;
        ivec2 offs[6] = ivec2[](
            ivec2(0, 0), ivec2(1, 0), ivec2(1, 1),
            ivec2(0, 0), ivec2(1, 1), ivec2(0, 1)
        );
        ivec2 p = ivec2(ix, iz) + offs[sub];
        uv = vec2(float(p.x) * du, float(p.y) * dv);
        h = sample_h(uv, du);
        wy = h * u_height;

        // Central-difference normal (symmetric, zero half-cell phase shift)
        float h_l = sample_h(vec2(max(uv.x - du, 0.0), uv.y), du);
        float h_r = sample_h(vec2(min(uv.x + du, 1.0), uv.y), du);
        float h_f = sample_h(vec2(uv.x, max(uv.y - dv, 0.0)), du);
        float h_b = sample_h(vec2(uv.x, min(uv.y + dv, 1.0)), du);
        float dhx = (h_r - h_l) * u_height / (3.2 * du);
        float dhz = (h_b - h_f) * u_height / (-2.48 * dv);
        n = normalize(vec3(-dhx, 1.0, -dhz));
    } else {
        // Side-fill skirts: 4 vertical walls closing the spectrogram into a solid block
        int sq = quad - top_quads;
        skirt = 1.0;
        // 6 vertices of a vertical wall quad: (a, top), (b, top), (b, base), (a, top), (b, base), (a, base)
        int end_idx[6] = int[](0, 1, 1, 0, 1, 0);
        float y_fac[6] = float[](1.0, 1.0, 0.0, 1.0, 0.0, 0.0);
        int e = end_idx[sub];
        skirt_y = y_fac[sub];

        if (sq < cx) {
            // Front wall (uv.y = 0, newest live spectrum)
            uv = vec2(float(sq + e) * du, 0.0);
            n = vec3(0.0, 0.25, 0.97);
            front_edge = 1.0;
        } else if (sq < 2 * cx) {
            // Back wall (uv.y = 1, oldest slice)
            int i = sq - cx;
            uv = vec2(float(i + e) * du, 1.0);
            n = vec3(0.0, 0.25, -0.97);
        } else if (sq < 2 * cx + cz) {
            // Left wall (uv.x = 0, low-frequency edge)
            int j = sq - 2 * cx;
            uv = vec2(0.0, float(j + e) * dv);
            n = vec3(-0.97, 0.25, 0.0);
        } else {
            // Right wall (uv.x = 1, high-frequency edge)
            int j = sq - 2 * cx - cz;
            uv = vec2(1.0, float(j + e) * dv);
            n = vec3(0.97, 0.25, 0.0);
        }
        h = sample_h(uv, du);
        wy = h * u_height * skirt_y;
    }

    vec3 light = normalize(vec3(-0.32, 0.86, 0.40));
    float ndl = clamp(dot(n, light), 0.0, 1.0);
    // Double-sided fill light so viewing from underneath / back stays legible
    float ndl_back = clamp(dot(-n, light), 0.0, 1.0) * 0.35;
    v_shade = 0.36 + 0.64 * max(ndl, ndl_back);

    // World position: newest slice (uv.y = 0) at FRONT (+z = +0.62), scrolling toward BACK (-z = -0.62)
    float wx = (uv.x - 0.5) * 1.6;
    float wz = (0.5 - uv.y) * 1.24;

    float cy = cos(u_cam.x);
    float sy = sin(u_cam.x);
    float cp = cos(u_cam.y);
    float sp = sin(u_cam.y);

    float rx = wx * cy - wz * sy;
    float rz = wx * sy + wz * cy;
    float ry = wy * cp - rz * sp;
    float dz = wy * sp + rz * cp + u_cam.z;

    float focal = 2.05;
    float aspect = max(u_cam.w, 0.1);
    float sx = (rx * focal / aspect) + u_pan.x * 0.70 * dz;
    float sy_ndc = (ry * focal) - (0.12 + u_pan.y * 0.70) * dz;

    // Proper hyperbolic perspective depth (near=0.05, far=30.0) -> crisp 24-bit Z, zero flicker
    float near_p = 0.05;
    float far_p = 30.0;
    float z_clip = ((far_p + near_p) * dz - 2.0 * far_p * near_p) / (far_p - near_p);

    gl_Position = vec4(sx, sy_ndc, z_clip, max(dz, 0.02));
    v_h = h;
    v_v = uv.y;
    v_uv = uv;
    v_skirt = skirt;
    v_skirt_y = skirt_y;
    v_front_edge = front_edge;
}
"#;

const HF3D_FS: &str = r#"#version 330 core
uniform sampler2D u_lut;
uniform float u_wire;
uniform vec2 u_grid;
in float v_h;
in float v_v;
in float v_shade;
in vec2 v_uv;
in float v_skirt;
in float v_skirt_y;
in float v_front_edge;
out vec4 o_col;
void main() {
    float fog = 1.0 - v_v * 0.52;
    vec3 base = texture(u_lut, vec2(clamp(v_h * 1.12, 0.04, 1.0), 0.5)).rgb;

    vec3 col;
    if (v_skirt > 0.5) {
        // Side-fill wall: shaded vertical plinth gradient from dark base to lit palette top
        float grad = mix(0.22, 0.78, pow(clamp(v_skirt_y, 0.0, 1.0), 0.75));
        col = base * grad * v_shade * fog;

        // Highlighted crease right along the top fill edge where skirt meets surface
        float crease_w = max(fwidth(v_skirt_y) * 1.8, 0.045);
        float crease = smoothstep(1.0 - crease_w * 2.2, 1.0 - crease_w * 0.25, v_skirt_y);
        vec3 rim_col = mix(base * 1.45 + vec3(0.20, 0.24, 0.30), vec3(0.55, 0.92, 1.0), v_front_edge * 0.45);
        col = mix(col, rim_col * (0.65 + 0.35 * fog), crease * (0.72 + 0.25 * v_front_edge));
    } else {
        // Top surface with subtle rim highlight along all 4 outer crease borders
        col = (base * v_shade + vec3(0.06, 0.05, 0.04) * v_h * v_shade) * fog;

        float bx = min(v_uv.x, 1.0 - v_uv.x);
        float by = min(v_uv.y, 1.0 - v_uv.y);
        float wx_e = max(fwidth(v_uv.x) * 1.6, 0.004);
        float wy_e = max(fwidth(v_uv.y) * 1.6, 0.004);
        float border = max(1.0 - smoothstep(0.0, wx_e, bx), 1.0 - smoothstep(0.0, wy_e, by));
        float front_boost = 1.0 - smoothstep(0.0, wy_e * 1.4, v_uv.y);
        vec3 edge_col = mix(base * 1.40 + vec3(0.18, 0.22, 0.28), vec3(0.55, 0.92, 1.0), front_boost * 0.45);
        col = mix(col, edge_col * (0.70 + 0.30 * fog), border * (0.65 + 0.30 * front_boost));

        if (u_wire > 0.5) {
            // Screen-space antialiased iso-height contours (zero moire, zero flicker)
            float lvl = v_h * 8.0;
            float d = abs(fract(lvl - 0.5) - 0.5) / max(fwidth(lvl), 1e-4);
            float line = 1.0 - smoothstep(0.0, 1.35, d);
            col = mix(col, (base + vec3(0.22)) * fog, line * 0.32);
        }
    }
    o_col = vec4(col, 1.0);
}
"#;

/// Hardware-accelerated OpenGL 3.3 Core backend.
pub struct GlBackend {
    gl: GlFns,
    width: u32,
    height: u32,
    logical_w: f32,
    logical_h: f32,
    ui_scale: f32,
    batch_prog: GLuint,
    batch_u_res: GLint,
    batch_u_font: GLint,
    batch_vao: GLuint,
    batch_vbo: GLuint,
    batch_cap: usize,
    verts: Vec<Vert2D>,
    font_tex: GLuint,

    spec2d_prog: GLuint,
    spec2d_u_rect: GLint,
    spec2d_u_res: GLint,
    spec2d_u_hist: GLint,
    spec2d_u_lut: GLint,
    spec2d_u_head: GLint,
    spec2d_u_rows: GLint,

    hf3d_prog: GLuint,
    hf3d_u_hist: GLint,
    hf3d_u_lut: GLint,
    hf3d_u_grid: GLint,
    hf3d_u_head: GLint,
    hf3d_u_rows: GLint,
    hf3d_u_height: GLint,
    hf3d_u_cam: GLint,
    hf3d_u_pan: GLint,
    hf3d_u_wire: GLint,

    empty_vao: GLuint,
    lut_textures: [GLuint; 5],
    ring_textures: Vec<GlRingTex>,
    heightfields: Vec<HeightfieldDesc>,
}

unsafe fn compile_shader(gl: &GlFns, kind: GLenum, src: &str) -> Option<GLuint> {
    let sh = unsafe { (gl.CreateShader)(kind) };
    let cstr = CString::new(src).ok()?;
    let ptr = cstr.as_ptr();
    unsafe {
        (gl.ShaderSource)(sh, 1, &ptr, ptr::null());
        (gl.CompileShader)(sh);
        let mut ok: GLint = 0;
        (gl.GetShaderiv)(sh, GL_COMPILE_STATUS, &mut ok);
        if ok == 0 {
            (gl.DeleteShader)(sh);
            return None;
        }
    }
    Some(sh)
}

unsafe fn link_program(gl: &GlFns, vs_src: &str, fs_src: &str) -> Option<GLuint> {
    let vs = unsafe { compile_shader(gl, GL_VERTEX_SHADER, vs_src)? };
    let fs = match unsafe { compile_shader(gl, GL_FRAGMENT_SHADER, fs_src) } {
        Some(f) => f,
        None => {
            unsafe { (gl.DeleteShader)(vs) };
            return None;
        }
    };
    let prog = unsafe { (gl.CreateProgram)() };
    unsafe {
        (gl.AttachShader)(prog, vs);
        (gl.AttachShader)(prog, fs);
        (gl.LinkProgram)(prog);
        (gl.DeleteShader)(vs);
        (gl.DeleteShader)(fs);
        let mut ok: GLint = 0;
        (gl.GetProgramiv)(prog, GL_LINK_STATUS, &mut ok);
        if ok == 0 {
            (gl.DeleteProgram)(prog);
            return None;
        }
    }
    Some(prog)
}

unsafe fn uniform_loc(gl: &GlFns, prog: GLuint, name: &str) -> GLint {
    let Ok(c) = CString::new(name) else {
        return -1;
    };
    unsafe { (gl.GetUniformLocation)(prog, c.as_ptr()) }
}

fn palette_index(p: Palette) -> usize {
    match p {
        Palette::Inferno => 0,
        Palette::Cyan => 1,
        Palette::Viridis => 2,
        Palette::Plasma => 3,
        Palette::Mono => 4,
    }
}

impl GlBackend {
    /// Initialize OpenGL 3.3 Core resources on the currently bound GL context.
    ///
    /// # Safety
    /// A valid OpenGL 3.3+ context must be current on the calling thread.
    pub unsafe fn new<F: FnMut(&str) -> *const c_void>(
        width: u32,
        height: u32,
        gpu: &Gpu,
        loader: F,
    ) -> Option<Self> {
        let gl = unsafe { GlFns::load(loader)? };
        let batch_prog = unsafe { link_program(&gl, BATCH_VS, BATCH_FS)? };
        let spec2d_prog = unsafe { link_program(&gl, SPEC2D_VS, SPEC2D_FS)? };
        let hf3d_prog = unsafe { link_program(&gl, HF3D_VS, HF3D_FS)? };

        let mut batch_vao = 0;
        let mut batch_vbo = 0;
        let mut empty_vao = 0;
        let initial_cap = 16_384usize;

        unsafe {
            (gl.GenVertexArrays)(1, &mut batch_vao);
            (gl.BindVertexArray)(batch_vao);
            (gl.GenBuffers)(1, &mut batch_vbo);
            (gl.BindBuffer)(GL_ARRAY_BUFFER, batch_vbo);
            (gl.BufferData)(
                GL_ARRAY_BUFFER,
                (initial_cap * size_of::<Vert2D>()) as GLsizeiptr,
                ptr::null(),
                GL_STREAM_DRAW,
            );
            (gl.EnableVertexAttribArray)(0);
            (gl.VertexAttribPointer)(
                0,
                2,
                GL_FLOAT,
                GL_FALSE,
                size_of::<Vert2D>() as GLsizei,
                ptr::null(),
            );
            (gl.EnableVertexAttribArray)(1);
            (gl.VertexAttribPointer)(
                1,
                2,
                GL_FLOAT,
                GL_FALSE,
                size_of::<Vert2D>() as GLsizei,
                (2 * size_of::<f32>()) as *const c_void,
            );
            (gl.EnableVertexAttribArray)(2);
            (gl.VertexAttribPointer)(
                2,
                4,
                GL_FLOAT,
                GL_FALSE,
                size_of::<Vert2D>() as GLsizei,
                (4 * size_of::<f32>()) as *const c_void,
            );

            (gl.GenVertexArrays)(1, &mut empty_vao);
            (gl.BindVertexArray)(0);
            (gl.PixelStorei)(GL_UNPACK_ALIGNMENT, 2);
        }

        // Upload R8 font atlas texture (80x42, GL_NEAREST)
        let mut font_tex = 0u32;
        let font_pixels = atlas_r8();
        unsafe {
            (gl.GenTextures)(1, &mut font_tex);
            (gl.BindTexture)(GL_TEXTURE_2D, font_tex);
            (gl.TexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST);
            (gl.TexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_NEAREST);
            (gl.TexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
            (gl.TexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
            (gl.TexImage2D)(
                GL_TEXTURE_2D,
                0,
                GL_R8 as GLint,
                ATLAS_WIDTH as GLsizei,
                ATLAS_HEIGHT as GLsizei,
                0,
                GL_RED,
                GL_UNSIGNED_BYTE,
                font_pixels.as_ptr() as *const c_void,
            );
        }

        // Upload 5 palette LUT textures (256x1 RGBA8)
        let palettes = [
            Palette::Inferno,
            Palette::Cyan,
            Palette::Viridis,
            Palette::Plasma,
            Palette::Mono,
        ];
        let mut lut_textures = [0u32; 5];
        unsafe { (gl.GenTextures)(5, lut_textures.as_mut_ptr()) };
        let mut lut_rgba = [0u8; 256 * 4];
        for (pi, &pal) in palettes.iter().enumerate() {
            for i in 0..256 {
                let c = pal.sample(i as f32 / 255.0);
                lut_rgba[i * 4] = c.r;
                lut_rgba[i * 4 + 1] = c.g;
                lut_rgba[i * 4 + 2] = c.b;
                lut_rgba[i * 4 + 3] = 255;
            }
            unsafe {
                (gl.BindTexture)(GL_TEXTURE_2D, lut_textures[pi]);
                (gl.TexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
                (gl.TexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
                (gl.TexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
                (gl.TexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
                (gl.TexImage2D)(
                    GL_TEXTURE_2D,
                    0,
                    GL_RGBA8 as GLint,
                    256,
                    1,
                    0,
                    GL_RGBA,
                    GL_UNSIGNED_BYTE,
                    lut_rgba.as_ptr() as *const c_void,
                );
            }
        }

        // Allocate GPU R16 ring textures
        let mut ring_textures = Vec::with_capacity(gpu.ring_textures.len());
        for desc in &gpu.ring_textures {
            let w = desc.width.max(1);
            let h = desc.height.max(1);
            let mut tex = 0u32;
            let zeros = vec![0u16; w * h];
            unsafe {
                (gl.GenTextures)(1, &mut tex);
                (gl.BindTexture)(GL_TEXTURE_2D, tex);
                (gl.TexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
                (gl.TexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
                (gl.TexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
                (gl.TexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_REPEAT);
                (gl.TexImage2D)(
                    GL_TEXTURE_2D,
                    0,
                    GL_R16 as GLint,
                    w as GLsizei,
                    h as GLsizei,
                    0,
                    GL_RED,
                    GL_UNSIGNED_SHORT,
                    zeros.as_ptr() as *const c_void,
                );
            }
            ring_textures.push(GlRingTex {
                tex,
                width: w,
                height: h,
                head: 0,
            });
        }

        let batch_u_res = unsafe { uniform_loc(&gl, batch_prog, "u_res") };
        let batch_u_font = unsafe { uniform_loc(&gl, batch_prog, "u_font") };
        let spec2d_u_rect = unsafe { uniform_loc(&gl, spec2d_prog, "u_rect") };
        let spec2d_u_res = unsafe { uniform_loc(&gl, spec2d_prog, "u_res") };
        let spec2d_u_hist = unsafe { uniform_loc(&gl, spec2d_prog, "u_hist") };
        let spec2d_u_lut = unsafe { uniform_loc(&gl, spec2d_prog, "u_lut") };
        let spec2d_u_head = unsafe { uniform_loc(&gl, spec2d_prog, "u_head") };
        let spec2d_u_rows = unsafe { uniform_loc(&gl, spec2d_prog, "u_rows") };

        let hf3d_u_hist = unsafe { uniform_loc(&gl, hf3d_prog, "u_hist") };
        let hf3d_u_lut = unsafe { uniform_loc(&gl, hf3d_prog, "u_lut") };
        let hf3d_u_grid = unsafe { uniform_loc(&gl, hf3d_prog, "u_grid") };
        let hf3d_u_head = unsafe { uniform_loc(&gl, hf3d_prog, "u_head") };
        let hf3d_u_rows = unsafe { uniform_loc(&gl, hf3d_prog, "u_rows") };
        let hf3d_u_height = unsafe { uniform_loc(&gl, hf3d_prog, "u_height") };
        let hf3d_u_cam = unsafe { uniform_loc(&gl, hf3d_prog, "u_cam") };
        let hf3d_u_pan = unsafe { uniform_loc(&gl, hf3d_prog, "u_pan") };
        let hf3d_u_wire = unsafe { uniform_loc(&gl, hf3d_prog, "u_wire") };

        let mut backend = Self {
            gl,
            width,
            height,
            logical_w: width as f32,
            logical_h: height as f32,
            ui_scale: 1.0,
            batch_prog,
            batch_u_res,
            batch_u_font,
            batch_vao,
            batch_vbo,
            batch_cap: initial_cap,
            verts: Vec::with_capacity(initial_cap),
            font_tex,
            spec2d_prog,
            spec2d_u_rect,
            spec2d_u_res,
            spec2d_u_hist,
            spec2d_u_lut,
            spec2d_u_head,
            spec2d_u_rows,
            hf3d_prog,
            hf3d_u_hist,
            hf3d_u_lut,
            hf3d_u_grid,
            hf3d_u_head,
            hf3d_u_rows,
            hf3d_u_height,
            hf3d_u_cam,
            hf3d_u_pan,
            hf3d_u_wire,
            empty_vao,
            lut_textures,
            ring_textures,
            heightfields: gpu.heightfields.clone(),
        };

        for (id, row) in &gpu.pending_rows {
            backend.push_row(*id, row);
        }
        Some(backend)
    }

    /// Update viewport dimensions.
    pub fn resize(&mut self, width: u32, height: u32) {
        self.width = width.max(1);
        self.height = height.max(1);
    }

    /// Upload a single new spectrogram row directly into the GPU `GL_R16` ring texture.
    pub fn push_row(&mut self, id: RingTexId, row: &[u16]) {
        let Some(rt) = self.ring_textures.get_mut(id.0) else {
            return;
        };
        let copy_w = row.len().min(rt.width);
        unsafe {
            (self.gl.BindTexture)(GL_TEXTURE_2D, rt.tex);
            (self.gl.TexSubImage2D)(
                GL_TEXTURE_2D,
                0,
                0,
                rt.head as GLint,
                copy_w as GLsizei,
                1,
                GL_RED,
                GL_UNSIGNED_SHORT,
                row.as_ptr() as *const c_void,
            );
        }
        rt.head = (rt.head + 1) % rt.height;
    }

    #[inline]
    fn col4(c: Color) -> (f32, f32, f32, f32) {
        (
            c.r as f32 / 255.0,
            c.g as f32 / 255.0,
            c.b as f32 / 255.0,
            c.a as f32 / 255.0,
        )
    }

    #[inline]
    fn push_quad(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, c: Color) {
        let (r, g, b, a) = Self::col4(c);
        let [u, v] = SOLID_UV;
        let v00 = Vert2D { x: x0, y: y0, u, v, r, g, b, a };
        let v10 = Vert2D { x: x1, y: y0, u, v, r, g, b, a };
        let v11 = Vert2D { x: x1, y: y1, u, v, r, g, b, a };
        let v01 = Vert2D { x: x0, y: y1, u, v, r, g, b, a };
        self.verts.extend_from_slice(&[v00, v10, v11, v00, v11, v01]);
    }

    #[inline]
    fn push_line(&mut self, a: Vec2, b: Vec2, thickness: f32, c: Color) {
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let len = (dx * dx + dy * dy).sqrt();
        if len < 1e-4 {
            return;
        }
        let half = thickness.max(1.0) * 0.5;
        let nx = -dy / len * half;
        let ny = dx / len * half;
        let (r, g, bl, al) = Self::col4(c);
        let [u, v] = SOLID_UV;
        let p0 = Vert2D { x: a.x + nx, y: a.y + ny, u, v, r, g, b: bl, a: al };
        let p1 = Vert2D { x: b.x + nx, y: b.y + ny, u, v, r, g, b: bl, a: al };
        let p2 = Vert2D { x: b.x - nx, y: b.y - ny, u, v, r, g, b: bl, a: al };
        let p3 = Vert2D { x: a.x - nx, y: a.y - ny, u, v, r, g, b: bl, a: al };
        self.verts.extend_from_slice(&[p0, p1, p2, p0, p2, p3]);
    }

    fn push_text(&mut self, text: &str, x: f32, y: f32, size: f32, color: Color) {
        let scale = self.ui_scale.max(0.5);
        let phys_h = size * scale;
        let mip = Mip::choose(phys_h);
        let m = mip.meta();
        let mul = (phys_h / m.height as f32).floor().max(1.0);
        let gw = (m.width as f32 * mul) / scale;
        let gh = (m.height as f32 * mul) / scale;
        let mut cx = (x * scale).round() / scale;
        let cy = (y * scale).round() / scale;
        let (r, g, b, a) = Self::col4(color);
        for ch in text.chars() {
            if ch != ' ' {
                let [u0, v0, u1, v1] = glyph_uv(mip, ch);
                let v00 = Vert2D { x: cx, y: cy, u: u0, v: v0, r, g, b, a };
                let v10 = Vert2D { x: cx + gw, y: cy, u: u1, v: v0, r, g, b, a };
                let v11 = Vert2D { x: cx + gw, y: cy + gh, u: u1, v: v1, r, g, b, a };
                let v01 = Vert2D { x: cx, y: cy + gh, u: u0, v: v1, r, g, b, a };
                self.verts.extend_from_slice(&[v00, v10, v11, v00, v11, v01]);
            }
            cx += gw;
        }
    }

    fn flush_batch(&mut self) {
        if self.verts.is_empty() {
            return;
        }
        unsafe {
            (self.gl.Disable)(GL_DEPTH_TEST);
            (self.gl.Disable)(GL_SCISSOR_TEST);
            (self.gl.Enable)(GL_BLEND);
            (self.gl.BlendFunc)(GL_SRC_ALPHA, GL_ONE_MINUS_SRC_ALPHA);
            (self.gl.Viewport)(0, 0, self.width as GLsizei, self.height as GLsizei);
            (self.gl.UseProgram)(self.batch_prog);
            (self.gl.Uniform2f)(self.batch_u_res, self.logical_w, self.logical_h);
            (self.gl.Uniform1i)(self.batch_u_font, 0);
            (self.gl.ActiveTexture)(GL_TEXTURE0);
            (self.gl.BindTexture)(GL_TEXTURE_2D, self.font_tex);
            (self.gl.BindVertexArray)(self.batch_vao);
            (self.gl.BindBuffer)(GL_ARRAY_BUFFER, self.batch_vbo);

            let needed = self.verts.len();
            let byte_len = (needed * size_of::<Vert2D>()) as GLsizeiptr;
            if needed > self.batch_cap {
                self.batch_cap = needed.next_power_of_two();
                (self.gl.BufferData)(
                    GL_ARRAY_BUFFER,
                    (self.batch_cap * size_of::<Vert2D>()) as GLsizeiptr,
                    ptr::null(),
                    GL_STREAM_DRAW,
                );
            } else {
                // Orphan buffer to prevent CPU/GPU pipeline sync stalls
                (self.gl.BufferData)(
                    GL_ARRAY_BUFFER,
                    (self.batch_cap * size_of::<Vert2D>()) as GLsizeiptr,
                    ptr::null(),
                    GL_STREAM_DRAW,
                );
            }
            (self.gl.BufferSubData)(
                GL_ARRAY_BUFFER,
                0,
                byte_len,
                self.verts.as_ptr() as *const c_void,
            );
            (self.gl.DrawArrays)(GL_TRIANGLES, 0, needed as GLsizei);
        }
        self.verts.clear();
    }

    fn draw_spec2d(&mut self, id: RingTexId, r: Rect, palette: Palette) {
        self.flush_batch();
        let Some(rt) = self.ring_textures.get(id.0) else {
            return;
        };
        let lut = self.lut_textures[palette_index(palette)];
        unsafe {
            (self.gl.Disable)(GL_DEPTH_TEST);
            (self.gl.Disable)(GL_BLEND);
            (self.gl.Viewport)(0, 0, self.width as GLsizei, self.height as GLsizei);
            (self.gl.UseProgram)(self.spec2d_prog);
            (self.gl.Uniform4f)(self.spec2d_u_rect, r.x, r.y, r.w, r.h);
            (self.gl.Uniform2f)(self.spec2d_u_res, self.logical_w, self.logical_h);
            (self.gl.Uniform1i)(self.spec2d_u_hist, 0);
            (self.gl.Uniform1i)(self.spec2d_u_lut, 1);
            (self.gl.Uniform1f)(self.spec2d_u_head, rt.head as f32);
            (self.gl.Uniform1f)(self.spec2d_u_rows, rt.height as f32);
            (self.gl.ActiveTexture)(GL_TEXTURE0);
            (self.gl.BindTexture)(GL_TEXTURE_2D, rt.tex);
            (self.gl.ActiveTexture)(GL_TEXTURE1);
            (self.gl.BindTexture)(GL_TEXTURE_2D, lut);
            (self.gl.BindVertexArray)(self.empty_vao);
            (self.gl.DrawArrays)(GL_TRIANGLES, 0, 6);
        }
    }

    fn draw_hf3d(&mut self, hf_idx: usize, r: Rect, cam: &Camera3D) {
        let Some(desc) = self.heightfields.get(hf_idx).copied() else {
            return;
        };
        let Some(rt) = self.ring_textures.get(desc.texture.0) else {
            return;
        };
        let rt_tex = rt.tex;
        let rt_head = rt.head as f32;
        let rt_rows = rt.height as f32;

        // Draw subtle backdrop + floor reference grid into batch first
        self.push_quad(r.x, r.y, r.x + r.w, r.y + r.h, Color::rgb(9, 10, 15));

        let aspect = (r.w / r.h.max(1.0)).max(0.1);
        let cy = cam.yaw.cos();
        let sy = cam.yaw.sin();
        let cp = cam.pitch.cos();
        let sp = cam.pitch.sin();
        let project = |wx: f32, wy: f32, wz: f32| -> Option<Vec2> {
            let rx = wx * cy - wz * sy;
            let rz = wx * sy + wz * cy;
            let ry = wy * cp - rz * sp;
            let dz = wy * sp + rz * cp + cam.distance;
            if dz <= 0.15 {
                return None;
            }
            let focal = 2.05;
            let ndc_x = (rx * focal / aspect) / dz + cam.pan_x * 0.70;
            let ndc_y = (ry * focal) / dz - (0.12 + cam.pan_y * 0.70);
            let sx = r.x + (ndc_x * 0.5 + 0.5) * r.w;
            let sy_scr = r.y + (0.5 - ndc_y * 0.5) * r.h;
            Some(Vec2::new(sx, sy_scr))
        };

        if cam.show_grid {
            let grid_col = Color::rgba(46, 54, 72, 115);
            for i in 0..=8 {
                let u = i as f32 / 8.0;
                let gx_w = (u - 0.5) * 1.6;
                if let (Some(a), Some(b)) = (project(gx_w, -0.005, -0.62), project(gx_w, -0.005, 0.62))
                {
                    self.push_line(a, b, 1.0, grid_col);
                }
            }
            for i in 0..=6 {
                let v = i as f32 / 6.0;
                let gz_w = (v - 0.5) * 1.24;
                if let (Some(a), Some(b)) = (project(-0.8, -0.005, gz_w), project(0.8, -0.005, gz_w))
                {
                    self.push_line(a, b, 1.0, grid_col);
                }
            }
        }
        self.flush_batch();

        // Render GPU-generated closed heightfield mesh (top + 4 side-fill skirts, single draw call)
        let (gx_raw, gz_raw) = cam.mesh_res.unwrap_or((desc.grid_x, desc.grid_z));
        let gx = gx_raw.clamp(24, 224);
        let gz = gz_raw.clamp(16, 128);
        let cx = gx - 1;
        let cz = gz - 1;
        let total_quads = cx * cz + 2 * cx + 2 * cz;
        let vert_count = (total_quads * 6) as GLsizei;
        let lut = self.lut_textures[palette_index(cam.palette)];

        let sx = self.width as f32 / self.logical_w.max(1.0);
        let sy = self.height as f32 / self.logical_h.max(1.0);
        let vx = (r.x * sx).round() as GLint;
        let vy = (self.height as f32 - (r.y + r.h) * sy).round() as GLint;
        let vw = (r.w * sx).round().max(1.0) as GLsizei;
        let vh = (r.h * sy).round().max(1.0) as GLsizei;

        unsafe {
            (self.gl.Viewport)(vx, vy, vw, vh);
            (self.gl.Enable)(GL_SCISSOR_TEST);
            (self.gl.Scissor)(vx, vy, vw, vh);
            (self.gl.Enable)(GL_DEPTH_TEST);
            (self.gl.DepthFunc)(GL_LEQUAL);
            (self.gl.Disable)(GL_BLEND);
            (self.gl.Clear)(GL_DEPTH_BUFFER_BIT);

            (self.gl.UseProgram)(self.hf3d_prog);
            (self.gl.Uniform1i)(self.hf3d_u_hist, 0);
            (self.gl.Uniform1i)(self.hf3d_u_lut, 1);
            (self.gl.Uniform2f)(self.hf3d_u_grid, gx as f32, gz as f32);
            (self.gl.Uniform1f)(self.hf3d_u_head, rt_head);
            (self.gl.Uniform1f)(self.hf3d_u_rows, rt_rows);
            (self.gl.Uniform1f)(self.hf3d_u_height, cam.height_scale);
            (self.gl.Uniform4f)(self.hf3d_u_cam, cam.yaw, cam.pitch, cam.distance, aspect);
            (self.gl.Uniform2f)(self.hf3d_u_pan, cam.pan_x, cam.pan_y);
            (self.gl.Uniform1f)(self.hf3d_u_wire, if cam.show_wireframe { 1.0 } else { 0.0 });

            (self.gl.ActiveTexture)(GL_TEXTURE0);
            (self.gl.BindTexture)(GL_TEXTURE_2D, rt_tex);
            (self.gl.ActiveTexture)(GL_TEXTURE1);
            (self.gl.BindTexture)(GL_TEXTURE_2D, lut);
            (self.gl.BindVertexArray)(self.empty_vao);
            (self.gl.DrawArrays)(GL_TRIANGLES, 0, vert_count);

            (self.gl.Disable)(GL_SCISSOR_TEST);
            (self.gl.Disable)(GL_DEPTH_TEST);
            (self.gl.Viewport)(0, 0, self.width as GLsizei, self.height as GLsizei);
        }

        // Front-edge projected 3D frequency labels
        if !cam.freq_labels.is_empty() {
            let lbl_col = Color::rgba(205, 214, 232, 225);
            for (u, label) in &cam.freq_labels {
                let xw = (u.clamp(0.0, 1.0) - 0.5) * 1.6;
                if let Some(p) = project(xw, -0.02, 0.70) {
                    let tx = p.x - (label.len() as f32 * 3.0);
                    let ty = p.y + 2.0;
                    if tx >= r.x + 2.0
                        && tx + (label.len() as f32 * 6.0) <= r.x + r.w - 2.0
                        && ty >= r.y + 2.0
                        && ty + 8.0 <= r.y + r.h - 2.0
                    {
                        self.push_text(label, tx, ty, 8.0, lbl_col);
                    }
                }
            }
        }
    }

    /// Execute all queued uploads and draw commands on the GPU.
    pub fn render(&mut self, draw: &Draw) {
        self.logical_w = draw.width.max(1.0);
        self.logical_h = draw.height.max(1.0);
        self.ui_scale = draw.ui_scale.max(0.5);
        for (id, row) in &draw.row_uploads {
            self.push_row(*id, row);
        }
        self.verts.clear();

        for cmd in &draw.cmds {
            match cmd {
                DrawCmd::Clear(c) => {
                    self.verts.clear();
                    let (r, g, b, a) = Self::col4(*c);
                    unsafe {
                        (self.gl.Disable)(GL_SCISSOR_TEST);
                        (self.gl.Viewport)(0, 0, self.width as GLsizei, self.height as GLsizei);
                        (self.gl.ClearColor)(r, g, b, a);
                        (self.gl.Clear)(GL_COLOR_BUFFER_BIT | GL_DEPTH_BUFFER_BIT);
                    }
                }
                DrawCmd::FillRect { rect, color } => {
                    self.push_quad(rect.x, rect.y, rect.x + rect.w, rect.y + rect.h, *color);
                }
                DrawCmd::StrokeRect {
                    rect,
                    thickness,
                    color,
                } => {
                    let t = thickness.max(1.0);
                    self.push_quad(rect.x, rect.y, rect.x + rect.w, rect.y + t, *color);
                    self.push_quad(
                        rect.x,
                        rect.y + rect.h - t,
                        rect.x + rect.w,
                        rect.y + rect.h,
                        *color,
                    );
                    self.push_quad(rect.x, rect.y, rect.x + t, rect.y + rect.h, *color);
                    self.push_quad(
                        rect.x + rect.w - t,
                        rect.y,
                        rect.x + rect.w,
                        rect.y + rect.h,
                        *color,
                    );
                }
                DrawCmd::Line {
                    a,
                    b,
                    thickness,
                    color,
                } => {
                    self.push_line(*a, *b, *thickness, *color);
                }
                DrawCmd::LineStrip {
                    points,
                    thickness,
                    color,
                } => {
                    for w in points.windows(2) {
                        self.push_line(w[0], w[1], *thickness, *color);
                    }
                }
                DrawCmd::FilledCurve {
                    points,
                    baseline_y,
                    top_color,
                    bottom_color,
                } => {
                    let (tr, tg, tb, ta) = Self::col4(*top_color);
                    let (br, bg, bb, ba) = Self::col4(*bottom_color);
                    for w in points.windows(2) {
                        let [u, v] = SOLID_UV;
                        let a = Vert2D { x: w[0].x, y: w[0].y, u, v, r: tr, g: tg, b: tb, a: ta };
                        let b = Vert2D { x: w[1].x, y: w[1].y, u, v, r: tr, g: tg, b: tb, a: ta };
                        let c = Vert2D { x: w[1].x, y: *baseline_y, u, v, r: br, g: bg, b: bb, a: ba };
                        let d = Vert2D { x: w[0].x, y: *baseline_y, u, v, r: br, g: bg, b: bb, a: ba };
                        self.verts.extend_from_slice(&[a, b, c, a, c, d]);
                    }
                }
                DrawCmd::PaletteCurve {
                    points,
                    values,
                    baseline_y,
                    palette,
                } => {
                    let base_c = palette.sample(0.0);
                    let (br, bg, bb, _) = Self::col4(base_c);
                    for i in 0..(points.len() - 1) {
                        let p0 = points[i];
                        let p1 = points[i + 1];
                        let v0 = values[i].clamp(0.0, 1.0);
                        let v1 = values[i + 1].clamp(0.0, 1.0);
                        let c0 = palette.sample((v0 * 1.08).clamp(0.08, 1.0));
                        let c1 = palette.sample((v1 * 1.08).clamp(0.08, 1.0));
                        let (r0, g0, b0, _) = Self::col4(c0);
                        let (r1, g1, b1, _) = Self::col4(c1);
                        let [u, v] = SOLID_UV;
                        let a = Vert2D { x: p0.x, y: p0.y, u, v, r: r0, g: g0, b: b0, a: 0.78 };
                        let b = Vert2D { x: p1.x, y: p1.y, u, v, r: r1, g: g1, b: b1, a: 0.78 };
                        let c = Vert2D { x: p1.x, y: *baseline_y, u, v, r: br, g: bg, b: bb, a: 0.14 };
                        let d = Vert2D { x: p0.x, y: *baseline_y, u, v, r: br, g: bg, b: bb, a: 0.14 };
                        self.verts.extend_from_slice(&[a, b, c, a, c, d]);
                        let line_col = palette.sample((v0.max(v1) * 1.12).clamp(0.15, 1.0));
                        self.push_line(p0, p1, 1.6, line_col);
                    }
                }
                DrawCmd::Text {
                    text,
                    x,
                    y,
                    size,
                    color,
                } => {
                    self.push_text(text, *x, *y, *size, *color);
                }
                DrawCmd::Spectrogram2D { tex, rect, palette } => {
                    self.draw_spec2d(*tex, *rect, *palette);
                }
                DrawCmd::Heightfield3D { hf, rect, camera } => {
                    self.draw_hf3d(hf.0, *rect, camera);
                }
                DrawCmd::VectorPoints {
                    rect,
                    points,
                    color,
                } => {
                    let cx = rect.x + rect.w * 0.5;
                    let cy = rect.y + rect.h * 0.5;
                    let rad = rect.w.min(rect.h) * 0.44;
                    for &p in points {
                        let sx = cx + p.x * rad;
                        let sy = cy - p.y * rad;
                        if sx >= rect.x
                            && sx + 1.5 <= rect.x + rect.w
                            && sy >= rect.y
                            && sy + 1.5 <= rect.y + rect.h
                        {
                            self.push_quad(sx, sy, sx + 1.5, sy + 1.5, *color);
                        }
                    }
                }
            }
        }
        self.flush_batch();
    }
}

impl Drop for GlBackend {
    fn drop(&mut self) {
        unsafe {
            for rt in &self.ring_textures {
                (self.gl.DeleteTextures)(1, &rt.tex);
            }
            (self.gl.DeleteTextures)(5, self.lut_textures.as_ptr());
            (self.gl.DeleteTextures)(1, &self.font_tex);
            (self.gl.DeleteBuffers)(1, &self.batch_vbo);
            (self.gl.DeleteVertexArrays)(1, &self.batch_vao);
            (self.gl.DeleteVertexArrays)(1, &self.empty_vao);
            (self.gl.DeleteProgram)(self.batch_prog);
            (self.gl.DeleteProgram)(self.spec2d_prog);
            (self.gl.DeleteProgram)(self.hf3d_prog);
        }
    }
}
