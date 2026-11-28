// bkg.vsh / bkg.psh (the sky, drawn at half size, no multisampling) and the
// light cubes (light_cube_diffuse.psh, light_cube_spec.psh with lighting.h
// evaluated per texel: the original drew a box around the cube camera and
// normalised the interpolated position, which is the texel's direction).

struct Sliders {
    bump_scale: f32,
    parallax_depth: f32,
    parallax_distance: f32,
    fog_density: f32,
    vine_thickness: f32,
    diffuse_light: f32,
    spec_light: f32,
    light_wrap: f32,
    color_saturation: f32,
    texture_scale: f32,
    rainbow_degrees: f32,
    rainbow_strength: f32,
    ambient_occlusion_exp: f32,
    pad0: f32,
    pad1: f32,
    pad2: f32,
}

struct Lights {
    col: array<vec4<f32>, 3>,
    avg: vec4<f32>,
    dir: array<vec4<f32>, 3>,
}

struct Sky {
    view: mat4x4<f32>,
    proj: mat4x4<f32>,
    xform: array<mat4x4<f32>, 3>,
    // .x animated time.
    time: vec4<f32>,
    // cube faces: +x -x +y -y +z -z; .x face, .y size.
    face: vec4<f32>,
}

@group(0) @binding(0) var<uniform> sliders: Sliders;
@group(0) @binding(1) var<uniform> lights: Lights;
@group(0) @binding(2) var<uniform> sky: Sky;
@group(0) @binding(3) var noise_vol1: texture_3d<f32>;
@group(0) @binding(4) var noise_vol2: texture_3d<f32>;
@group(0) @binding(5) var noise_vol3: texture_3d<f32>;
@group(0) @binding(6) var sky_cube: texture_cube<f32>;
@group(0) @binding(7) var linear_repeat: sampler;

const GLOBAL_COLOR_SCALE: f32 = 0.5;

struct V2F {
    @builtin(position) pos: vec4<f32>,
    @location(0) world: vec3<f32>,
}

@vertex
fn vs_bkg(@location(0) obj: vec3<f32>) -> V2F {
    var o: V2F;
    // view._41_42_43 is the matrix's bottom row, (0, 0, 0) for this camera.
    let t = vec3<f32>(sky.view[0].w, sky.view[1].w, sky.view[2].w);
    let w = obj - t;
    o.world = normalize(w);
    let es = (sky.view * vec4<f32>(w, 0.0)).xyz;
    o.pos = sky.proj * vec4<f32>(es, 1.0);
    return o;
}

fn diffuse_for_bkg(n: vec3<f32>) -> vec3<f32> {
    return (abs(0.3 + 0.7 * dot(n, lights.dir[0].xyz)) * lights.col[0].xyz
        + abs(0.3 + 0.7 * dot(n, lights.dir[1].xyz)) * lights.col[1].xyz
        + abs(0.3 + 0.7 * dot(n, lights.dir[2].xyz)) * lights.col[2].xyz) * sliders.diffuse_light;
}

fn tex3(t: texture_3d<f32>, p: vec3<f32>) -> vec3<f32> {
    return textureSample(t, linear_repeat, p).xyz;
}

@fragment
fn fs_bkg(v: V2F) -> @location(0) vec4<f32> {
    let anim = sky.time.x * 0.45;
    let n = normalize(v.world);
    let orig = diffuse_for_bkg(n);
    var diff = orig;
    let inc = mix(v.world, n * 0.75, vec3<f32>(0.7));
    let nc1 = (sky.xform[0] * vec4<f32>(inc, 1.0)).xyz;
    let nc2 = (sky.xform[1] * vec4<f32>(inc, 1.0)).xyz;
    let nc3 = (sky.xform[2] * vec4<f32>(inc, 1.0)).xyz;
    let a1 = sky.xform[0][1].xyz;
    let a2 = sky.xform[1][1].xyz;
    let a3 = sky.xform[2][1].xyz;
    var lf = tex3(noise_vol2, nc3 * 0.5 + anim * a3 * 0.03) * 2.0 - 1.0;
    lf = tex3(noise_vol3, nc2 * 1.0 + anim * a2 * 0.03 + lf * 0.5) * 2.0 - 1.0;
    var hf = tex3(noise_vol2, nc1 * 1.9 + anim * a1 * 0.06 * 1.0) * 2.0 - 1.0;
    hf = tex3(noise_vol3, nc3 * 8.9 + anim * a3 * 0.26 * 1.0 + hf * 0.4) * 2.0 - 1.0;
    let s1 = tex3(noise_vol1, nc1 * 2.0 + anim * a1 * 0.17 + lf * 0.3 + hf * 0.05) * 2.0 - 1.0;
    let s2 = (tex3(noise_vol3, nc3 * 0.32 * 0.8 + anim * a3 * 0.04) * 2.0 - 1.0) * 3.5;
    diff = 0.24 + 0.24 * diff;
    var dd = vec3<f32>(0.0);
    dd += dot(s1 + s2, vec3<f32>(0.333)) * 0.3 * 0.35;
    dd += s1 * 0.007;
    dd += s2 * 0.012;
    var sc = textureSample(sky_cube, linear_repeat, n).xyz;
    sc = mix(sc, vec3<f32>(dot(sc, vec3<f32>(0.33, 0.37, 0.30))), vec3<f32>(0.75));
    var fc = sc * orig * 1.4 * (1.0 + dd * 0.8) + dd * 1.2;
    fc *= 1.12;
    fc = clamp(fc * 0.63, vec3<f32>(0.0), vec3<f32>(1.0)) / 0.63;
    return vec4<f32>(fc * GLOBAL_COLOR_SCALE, 0.0);
}

// Direction of a cube texel, D3D's (and WebGPU's) face layout.
fn cube_dir(face: i32, uv: vec2<f32>) -> vec3<f32> {
    let a = uv * 2.0 - 1.0;
    switch face {
        case 0: { return vec3<f32>(1.0, -a.y, -a.x); }
        case 1: { return vec3<f32>(-1.0, -a.y, a.x); }
        case 2: { return vec3<f32>(a.x, 1.0, a.y); }
        case 3: { return vec3<f32>(a.x, -1.0, -a.y); }
        case 4: { return vec3<f32>(a.x, -a.y, 1.0); }
        default: { return vec3<f32>(-a.x, -a.y, -1.0); }
    }
}

struct Q {
    @builtin(position) pos: vec4<f32>,
}

@vertex
fn vs_full(@builtin(vertex_index) v: u32) -> Q {
    let xy = vec2<f32>(f32((v << 1u) & 2u), f32(v & 2u));
    var o: Q;
    o.pos = vec4<f32>(xy * 2.0 - 1.0, 0.5, 1.0);
    return o;
}

@fragment
fn fs_diffuse_cube(q: Q) -> @location(0) vec4<f32> {
    let n = normalize(cube_dir(i32(sky.face.x), q.pos.xy / sky.face.y));
    let w = sliders.light_wrap;
    let col = (clamp(w * 0.5 + (1.0 - w * 0.5) * dot(n, lights.dir[0].xyz), 0.0, 1.0) * lights.col[0].xyz
        + clamp(w * 0.5 + (1.0 - w * 0.5) * dot(n, lights.dir[1].xyz), 0.0, 1.0) * lights.col[1].xyz
        + clamp(0.3 + 0.7 * dot(n, lights.dir[2].xyz), 0.0, 1.0) * lights.col[2].xyz) * sliders.diffuse_light;
    let lum = dot(col, vec3<f32>(0.32, 0.40, 0.28));
    return vec4<f32>(col, lum) * sliders.diffuse_light;
}

@fragment
fn fs_spec_cube(q: Q) -> @location(0) vec4<f32> {
    let r = normalize(cube_dir(i32(sky.face.x), q.pos.xy / sky.face.y));
    let e = 64.0;
    let col = (pow(clamp(dot(r, lights.dir[0].xyz), 0.0, 1.0), e) * 2.5 * lights.col[0].www
        + pow(clamp(dot(r, lights.dir[1].xyz), 0.0, 1.0), e) * 1.8 * lights.col[1].xyz
        + pow(clamp(dot(r, lights.dir[2].xyz), 0.0, 1.0), e) * 1.5 * lights.col[2].xyz) * sliders.spec_light;
    let lum = dot(col, vec3<f32>(0.32, 0.40, 0.28));
    return vec4<f32>(col, lum) * sliders.spec_light;
}
