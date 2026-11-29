struct Placement {
    rect: vec4<f32>,
    viewport: vec4<f32>,
};

@group(0) @binding(0) var<uniform> placement: Placement;
@group(0) @binding(1) var image: texture_2d<f32>;
@group(0) @binding(2) var image_sampler: sampler;

struct GuiVertex {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn gui_vs(@builtin(vertex_index) i: u32) -> GuiVertex {
    let corners = array(vec2(0.0, 0.0), vec2(0.0, 1.0), vec2(1.0, 0.0),
        vec2(1.0, 0.0), vec2(0.0, 1.0), vec2(1.0, 1.0));
    let uv = corners[i];
    let pixel = placement.rect.xy + uv * placement.rect.zw;
    let ndc = pixel / placement.viewport.xy * vec2(2.0, -2.0) + vec2(-1.0, 1.0);
    return GuiVertex(vec4(ndc, 0.0, 1.0), uv);
}

@fragment
fn gui_fs(v: GuiVertex) -> @location(0) vec4<f32> {
    return textureSampleLevel(image, image_sampler, v.uv, 0.0);
}
