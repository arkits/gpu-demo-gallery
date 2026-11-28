// Shared by the rock passes: hypernoise_on_gpu.xsh's g_GlobalRockCB and its
// helpers. Matrices are column-major here: HLSL mul(M, v) is m * v.

const NOISE_LATTICE_SIZE: f32 = 16.0;
const AMBO_RAYS: i32 = 32;
const MAX_AMBO_RAY_DIST_CELLS: f32 = 24.0;

struct RockCB {
    // 96, 288, 96 (x, slices, z).
    voxel_dim: vec4<f32>,
    inv_voxel_dim: vec4<f32>,
    // 1/95, 1/288, 1/95.
    inv_voxel_dim_m1: vec4<f32>,
    // .xy = 2/95, 95/2.
    ws_voxel_size: vec4<f32>,
    // .xy = 288*2/95, 95/(288*2).
    uvw_to_ws_y: vec4<f32>,
    octave: array<mat4x4<f32>, 4>,
    prewarp: array<mat4x4<f32>, 4>,
    // .x animated, .y real time.
    time: vec4<f32>,
    eye: vec4<f32>,
    look_at: vec4<f32>,
}

fn ws_to_uvw(rock: RockCB, ws: vec3<f32>) -> vec3<f32> {
    var uvw = ws.xzy * vec3<f32>(0.5, 0.5, rock.uvw_to_ws_y.y) + vec3<f32>(0.5, 0.5, 0.0);
    uvw = vec3<f32>(uvw.xy + 0.5 * rock.inv_voxel_dim_m1.xz, uvw.z);
    return uvw;
}

fn saturate(x: f32) -> f32 {
    return clamp(x, 0.0, 1.0);
}

fn saturate3(x: vec3<f32>) -> vec3<f32> {
    return clamp(x, vec3<f32>(0.0), vec3<f32>(1.0));
}

// A triangle covering the target; tex is (0,0) at the top left as in D3D.
struct Quad {
    @builtin(position) pos: vec4<f32>,
    @location(0) tex: vec2<f32>,
    @location(1) @interpolate(flat) inst: u32,
}

@vertex
fn vs_quad(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> Quad {
    let xy = vec2<f32>(f32((v << 1u) & 2u), f32(v & 2u));
    var o: Quad;
    o.pos = vec4<f32>(xy * 2.0 - 1.0, 0.5, 1.0);
    o.tex = vec2<f32>(xy.x, 1.0 - xy.y);
    o.inst = i;
    return o;
}
