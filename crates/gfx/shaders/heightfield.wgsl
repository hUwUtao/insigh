// Canonical WGSL heightfield shader for native GPU backends (D3D11/Metal/GL via naga).
// Generates the grid mesh directly from `vertex_index` (no vertex buffer required)
// and samples heights from the circular R16Unorm ring texture ("packed dyntex").

@group(0) @binding(0) var hist: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var lut: texture_2d<f32>;

struct Uniforms {
    view_proj: mat4x4<f32>,
    grid: vec2<u32>,
    head: f32,
    rows: f32,
    height_scale: f32,
    _pad: vec3<f32>,
};

@group(0) @binding(3) var<uniform> u: Uniforms;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) h: f32,
    @location(1) fog: f32,
};

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> VsOut {
    let x = i % u.grid.x;
    let z = i / u.grid.x;
    let uv = vec2<f32>(f32(x) / f32(u.grid.x - 1u), f32(z) / f32(u.grid.y - 1u));
    let row = fract(u.head / u.rows - uv.y);
    let h = textureSampleLevel(hist, samp, vec2<f32>(uv.x, row), 0.0).r;
    var o: VsOut;
    o.pos = u.view_proj * vec4<f32>((uv.x - 0.5) * 1.5, h * u.height_scale, (uv.y - 0.5) * 1.1, 1.0);
    o.h = h;
    o.fog = 1.0 - uv.y * 0.65;
    return o;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let col = textureSampleLevel(lut, samp, vec2<f32>(clamp(in.h, 0.0, 1.0), 0.5), 0.0).rgb;
    return vec4<f32>(col * in.fog, 1.0);
}
