// UpdateWaterReadbackVolPass (ParticleWaterGSUpdateReadbackVol.gsh and its
// pixel shader): every water particle adds 0.01 to one cell of an 8x8x24
// float volume. Counted here as integers; the read-back scales by 0.01.
// Prefixed by common.wgsl.

struct Particle {
    pos: vec4<f32>,
    vel: vec4<f32>,
    params: vec4<f32>,
}

@group(0) @binding(0) var<uniform> rock: RockCB;
@group(0) @binding(1) var<storage, read> src: array<Particle>;
@group(0) @binding(2) var<storage, read> src_count: array<u32>;
@group(0) @binding(3) var<storage, read_write> vol: array<atomic<u32>>;

const SIZE: vec3<f32> = vec3<f32>(8.0, 8.0, 24.0);

@compute @workgroup_size(64)
fn cs_tally(@builtin(global_invocation_id) g: vec3<u32>) {
    let i = g.x;
    if i >= src_count[0] {
        return;
    }
    let p = src[i].pos;
    let rt = u32(fract(p.y * rock.uvw_to_ws_y.y + rock.inv_voxel_dim.y) * SIZE.z);
    // uv.y *= -1, then a point at (uv, 0, 1): the pixel holding its centre.
    let sx = (p.x + 1.0) * 0.5 * SIZE.x;
    let sy = (1.0 + p.z) * 0.5 * SIZE.y;
    if sx < 0.0 || sy < 0.0 || sx >= SIZE.x || sy >= SIZE.y || rt >= 24u {
        return;
    }
    let cell = (rt * 8u + u32(sy)) * 8u + u32(sx);
    atomicAdd(&vol[cell], 1u);
}
