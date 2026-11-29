@group(0) @binding(0) var linear: sampler;
@group(0) @binding(1) var source: texture_2d<f32>;
@group(0) @binding(2) var small_bloom: texture_2d<f32>;
@group(0) @binding(3) var large_bloom: texture_2d<f32>;
@group(0) @binding(4) var vignette: texture_2d<f32>;
@group(0) @binding(5) var other: texture_2d<f32>;
@group(0) @binding(6) var<uniform> params: vec4<f32>;

struct Quad {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}
@vertex fn vs(@builtin(vertex_index) index: u32) -> Quad {
    let p = array(vec2(-1.0,-1.0), vec2(3.0,-1.0), vec2(-1.0,3.0))[index];
    return Quad(vec4(p, 0.0, 1.0), p * vec2(0.5, -0.5) + 0.5);
}

const POISSON = array(
    vec2(-0.9420,-0.3991), vec2(0.9456,-0.7689), vec2(-0.0942,-0.9294), vec2(0.3450,0.2939),
    vec2(-0.9159,0.4577), vec2(-0.8154,-0.8791), vec2(-0.3828,0.2768), vec2(0.9748,0.7565),
    vec2(0.4432,-0.9751), vec2(0.5374,-0.4737), vec2(-0.2650,-0.4189), vec2(0.7920,0.1909),
    vec2(-0.2419,0.9971), vec2(-0.8141,0.9144), vec2(0.1998,0.7864), vec2(0.1438,-0.1410),
);

fn filtered(uv: vec2<f32>) -> vec3<f32> {
    let texel = 2.0 / vec2f(textureDimensions(source));
    var sum = vec3(0.0);
    for (var i = 0u; i < 16u; i++) {
        sum += textureSampleLevel(source, linear, uv + POISSON[i] * texel, 0.0).rgb;
    }
    return sum / 16.0;
}

@fragment fn bright(q: Quad) -> @location(0) vec4<f32> {
    let color = filtered(q.uv);
    return vec4(color * clamp(dot(color, vec3(1.0)) - 0.35, 0.0, 1.0), 1.0);
}

@fragment fn downsample(q: Quad) -> @location(0) vec4<f32> {
    return vec4(filtered(q.uv) * 2.0, 1.0);
}

fn blur(uv: vec2<f32>, direction: vec2<f32>) -> vec4<f32> {
    let weights = array(0.044759, 0.089983, 0.170041, 0.166446, 0.090909,
        0.166446, 0.170041, 0.089983, 0.04475);
    let offsets = array(-3.5, -2.5, -1.5, -0.5, 0.0, 0.5, 1.5, 2.5, 3.5);
    let step_uv = direction / vec2f(textureDimensions(source));
    var sum = vec3(0.0);
    for (var i = 0u; i < 9u; i++) {
        sum += weights[i] * textureSampleLevel(source, linear, uv + offsets[i] * step_uv, 0.0).rgb;
    }
    return vec4(sum, 1.0);
}

@fragment fn vertical(q: Quad) -> @location(0) vec4<f32> { return blur(q.uv, vec2(0.0, 1.20619)); }
@fragment fn horizontal(q: Quad) -> @location(0) vec4<f32> { return blur(q.uv, vec2(0.859107, 0.0)); }
@fragment fn broad_vertical(q: Quad) -> @location(0) vec4<f32> { return blur(q.uv, vec2(0.0, 1.35052)); }
@fragment fn broad_horizontal(q: Quad) -> @location(0) vec4<f32> { return blur(q.uv, vec2(1.30498, 0.0)); }

@fragment fn compose(q: Quad) -> @location(0) vec4<f32> {
    let scene = textureSample(source, linear, q.uv).rgb;
    let bloom = textureSample(small_bloom, linear, q.uv).rgb * 0.463918 +
        textureSample(large_bloom, linear, q.uv).rgb * 0.178694;
    let shade = textureSample(vignette, linear, q.uv).r;
    let pattern = select(0.052, 0.35, abs(q.uv.x - params.y) <= 0.025);
    return vec4(mix((scene + bloom) * shade, vec3(pattern), params.z), 1.0);
}

fn scan(uv: vec2<f32>) -> vec3<f32> {
    let a = textureSample(source, linear, uv).rgb;
    let b = textureSample(other, linear, uv).rgb;
    return select(a, b, uv.y < params.x);
}
@fragment fn display(q: Quad) -> @location(0) vec4<f32> {
    let rgb = max(scan(q.uv), vec3(0.0));
    let encoded = select(1.055 * pow(rgb, vec3(1.0 / 2.4)) - 0.055, rgb * 12.92, rgb <= vec3(0.0031308));
    return vec4(select(encoded, rgb, params.w > 0.5), 1.0);
}
