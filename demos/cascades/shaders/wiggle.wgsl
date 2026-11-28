// ParticleWaterWiggle.{vsh,gsh,psh}: 256 small particles drift about to make
// the falling-water sprite texture (wigglyParticlesTex), each frame.

struct Wiggle {
    // .xyz position, .w unused; then frequencies.
    pos: array<vec4<f32>, 256>,
    freq: array<vec4<f32>, 256>,
    time: vec4<f32>,
}

@group(0) @binding(0) var<uniform> wg: Wiggle;
@group(0) @binding(1) var single_tex: texture_2d<f32>;
@group(0) @binding(2) var linear_clamp: sampler;

struct W2F {
    @builtin(position) pos: vec4<f32>,
    @location(0) tex: vec2<f32>,
}

@vertex
fn vs_wiggle(@builtin(vertex_index) vid: u32, @builtin(instance_index) id: u32) -> W2F {
    let p = wg.pos[id];
    var c = vec4<f32>(p.xy, 0.0, 1.0);
    let range = vec2<f32>(0.03, 0.03);
    let size = 0.015;
    let t = 2.5 * wg.time.x;
    var fr = wg.freq[id];
    let yw = 0.25 * (sin(t * fr.x) + sin(t * fr.y) + sin(t * fr.z) + sin(t * fr.w));
    fr *= p.z;
    let xw = 0.25 * (sin(t * fr.x) + sin(t * fr.y) + sin(t * fr.z) + sin(t * fr.w));
    c = vec4<f32>(c.xy + vec2<f32>(xw * range.x, yw * range.y), c.zw);
    let ys = 0.8 * (0.3 + (2.0 - p.z));
    let corners = array<vec2<f32>, 4>(
        vec2<f32>(-size, size * ys), vec2<f32>(-size, -size * ys), vec2<f32>(size, size * ys), vec2<f32>(size, -size * ys));
    let tcs = array<vec2<f32>, 4>(vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 1.0), vec2<f32>(0.0, 1.0));
    var o: W2F;
    o.pos = vec4<f32>(c.xy + corners[vid], 0.0, 1.0);
    o.tex = tcs[vid];
    return o;
}

@fragment
fn fs_wiggle(v: W2F) -> @location(0) vec4<f32> {
    return textureSample(single_tex, linear_clamp, v.tex);
}
