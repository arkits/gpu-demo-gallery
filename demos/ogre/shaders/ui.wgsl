//! The menu: textured rectangles tinted by their on or off colour.

/// The menu: `_scr_tex` with `_tex_mod_color`.
struct Ui {
    @builtin(position) hpos: vec4f,
    @location(0) texture: vec2f,
    @location(1) color: vec3f,
};

@group(0) @binding(0) var ui_tex: texture_2d<f32>;
@group(0) @binding(1) var ui_sampler: sampler;

@vertex
fn ui_v(@location(0) at: vec2f, @location(1) uv: vec2f, @location(2) color: vec3f) -> Ui {
    var out: Ui;
    out.hpos = vec4f(at * 2.0 - 1.0, 0.0, 1.0);
    out.texture = uv;
    out.color = color;
    return out;
}

@fragment
fn ui_f(v: Ui) -> @location(0) vec4f {
    let t = textureSample(ui_tex, ui_sampler, v.texture);
    return vec4f(t.xyz * v.color, t.w);
}
