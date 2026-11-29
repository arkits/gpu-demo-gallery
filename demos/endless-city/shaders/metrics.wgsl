struct Overlay {
    viewport: vec4<f32>,
    glyphs: array<vec4<u32>, 18>,
};

@group(0) @binding(0) var<uniform> overlay: Overlay;
@group(0) @binding(1) var<storage, read> tessellation_counts: array<u32, 9>;

const DIGITS = array(0x6999996u, 0x2622227u, 0x691248fu, 0xe11211eu, 0x26aaf22u,
    0xf88e11eu, 0x688e996u, 0xf112244u, 0x6996996u, 0x6997116u);
const DECIMALS = array(100000000u, 10000000u, 1000000u, 100000u, 10000u, 1000u, 100u, 10u, 1u);

struct HudVertex {
    @builtin(position) clip: vec4<f32>,
    @location(0) pixel: vec2<f32>,
};

@vertex
fn hud_vs(@builtin(vertex_index) i: u32) -> HudVertex {
    let corners = array(vec2(0.0, 0.0), vec2(0.0, 1.0), vec2(1.0, 0.0),
        vec2(1.0, 0.0), vec2(0.0, 1.0), vec2(1.0, 1.0));
    let local = corners[i] * vec2(131.0, 39.0);
    let scale = clamp(round(overlay.viewport.y / 340.0), 1.0, 3.0);
    let origin = vec2(max(0.0, overlay.viewport.x - 143.0 * scale), 12.0 * scale);
    let ndc = (origin + local * scale) / overlay.viewport.xy * vec2(2.0, -2.0) + vec2(-1.0, 1.0);
    return HudVertex(vec4(ndc, 0.0, 1.0), local);
}

@fragment
fn hud_fs(v: HudVertex) -> @location(0) vec4<f32> {
    let p = vec2<i32>(v.pixel) - vec2(8, 6);
    let panel = vec4(0.031, 0.055, 0.065, 0.89);
    if any(p < vec2(0)) || p.x >= 115 || p.y >= 30 { return panel; }
    let ink = vec2(u32(p.x) % 5u, u32(p.y) % 10u);
    if ink.x >= 4u || ink.y >= 7u { return panel; }
    let glyph = u32(p.x / 5 + p.y / 10 * 23);
    var mask = overlay.glyphs[glyph / 4u][glyph % 4u];
    let column = u32(p.x / 5);
    if p.y / 10 == 1 && column < 9u {
        let tris = u32(overlay.viewport.z) + select(0u, tessellation_counts[8], overlay.viewport.w > 0.5);
        let scale = DECIMALS[column];
        if column == 8u || tris >= scale {
            mask = DIGITS[(tris / scale) % 10u];
        }
    }
    let bit = (6u - ink.y) * 4u + (3u - ink.x);
    if (mask & (1u << bit)) == 0u { return panel; }
    return vec4(0.79, 0.92, 0.87, 1.0);
}
