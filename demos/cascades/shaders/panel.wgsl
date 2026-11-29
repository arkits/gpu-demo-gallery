// The slider panel's quads (NVSlider): a picture over a clip-space rectangle.

struct Quad {
    // clip-space rectangle x0, y0, x1, y1
    rect: vec4<f32>,
}

@group(0) @binding(0) var<uniform> q: Quad;
@group(0) @binding(1) var tex: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;

struct V2F {
    @builtin(position) pos: vec4<f32>,
    @location(0) tex: vec2<f32>,
}

@vertex
fn vs_quad(@builtin(vertex_index) v: u32) -> V2F {
    let c = vec2<f32>(f32(v & 1u), f32((v >> 1u) & 1u));
    var o: V2F;
    o.pos = vec4<f32>(mix(q.rect.xy, q.rect.zw, c), 0.5, 1.0);
    // Pictures are stored from the bottom row.
    o.tex = c;
    return o;
}

@fragment
fn fs_quad(v: V2F) -> @location(0) vec4<f32> {
    return textureSample(tex, samp, v.tex);
}
