// build_rock.vsh + build_rock.gsh: marching cubes over one thin slice of
// cells, appending triangles to a thick slice's vertex buffer (the original
// streamed them out). One invocation per cell, cells (i/95, j/95).

struct McLut {
    case_to_numpolys: array<vec4<u32>, 256>,
    corner_a0123: array<vec4<f32>, 12>,
    corner_a4567: array<vec4<f32>, 12>,
    corner_b0123: array<vec4<f32>, 12>,
    corner_b4567: array<vec4<f32>, 12>,
    vec_start: array<vec4<f32>, 12>,
    vec_dir: array<vec4<f32>, 12>,
}

struct Vert {
    pos_ambo: vec4<f32>,
    normal: vec4<f32>,
}

struct Args {
    vertex_count: atomic<u32>,
    instance_count: u32,
    first_vertex: u32,
    first_instance: u32,
}

struct McSlice {
    // .x bottom of the slice, .y bottom of the slice above, .z capacity in vertices.
    y: vec4<f32>,
}

@group(0) @binding(0) var<uniform> rock: RockCB;
@group(0) @binding(1) var<storage, read> lut: McLut;
@group(0) @binding(2) var<storage, read> tri_table: array<vec4<i32>, 1280>;
@group(0) @binding(3) var<storage, read> jobs: array<McSlice>;
@group(0) @binding(4) var field_tex: texture_3d<f32>;
@group(0) @binding(5) var grad_ambo_tex: texture_3d<f32>;
@group(0) @binding(6) var floater_tex: texture_3d<f32>;
@group(0) @binding(7) var lin_cxy_wz: sampler;
@group(0) @binding(8) var near_cxy_wz: sampler;
@group(0) @binding(9) var<storage, read_write> verts: array<Vert>;
@group(0) @binding(10) var<storage, read_write> args: Args;

struct Cell {
    ws: vec4<f32>,
    uvw: vec3<f32>,
    f0123: vec4<f32>,
    f4567: vec4<f32>,
}

fn field(p: vec3<f32>) -> f32 {
    return textureSampleLevel(field_tex, lin_cxy_wz, p, 0.0).x;
}

fn place(c: Cell, e: u32) -> Vert {
    let str0 = dot(lut.corner_a0123[e], c.f0123) + dot(lut.corner_a4567[e], c.f4567);
    let str1 = dot(lut.corner_b0123[e], c.f0123) + dot(lut.corner_b4567[e], c.f4567);
    let t = saturate(str0 / (str0 - str1));
    let p = lut.vec_start[e].xyz + t * lut.vec_dir[e].xyz;
    var ws: vec3<f32>;
    ws = vec3<f32>(c.ws.x + p.x * rock.ws_voxel_size.x, mix(c.ws.y, c.ws.w, p.y), c.ws.z + p.z * rock.ws_voxel_size.x);
    let uvw = c.uvw + p.xzy * rock.inv_voxel_dim_m1.xzy;

    let st = rock.inv_voxel_dim.xyz * 0.5;
    let a = (textureSampleLevel(grad_ambo_tex, lin_cxy_wz, uvw + st, 0.0).w
        + textureSampleLevel(grad_ambo_tex, lin_cxy_wz, uvw + st * vec3<f32>(1.0, 1.0, -1.0), 0.0).w
        + textureSampleLevel(grad_ambo_tex, lin_cxy_wz, uvw + st * vec3<f32>(1.0, -1.0, 1.0), 0.0).w
        + textureSampleLevel(grad_ambo_tex, lin_cxy_wz, uvw + st * vec3<f32>(1.0, -1.0, -1.0), 0.0).w
        + textureSampleLevel(grad_ambo_tex, lin_cxy_wz, uvw + st * vec3<f32>(-1.0, 1.0, 1.0), 0.0).w
        + textureSampleLevel(grad_ambo_tex, lin_cxy_wz, uvw + st * vec3<f32>(-1.0, 1.0, -1.0), 0.0).w
        + textureSampleLevel(grad_ambo_tex, lin_cxy_wz, uvw + st * vec3<f32>(-1.0, -1.0, 1.0), 0.0).w
        + textureSampleLevel(grad_ambo_tex, lin_cxy_wz, uvw - st, 0.0).w) * 0.125;

    let ivd = rock.inv_voxel_dim;
    var grad: vec3<f32>;
    grad.x = field(uvw + vec3<f32>(ivd.x, 0.0, 0.0)) - field(uvw - vec3<f32>(ivd.x, 0.0, 0.0));
    grad.y = field(uvw + vec3<f32>(0.0, 0.0, ivd.y)) - field(uvw - vec3<f32>(0.0, 0.0, ivd.y));
    grad.z = field(uvw + vec3<f32>(0.0, ivd.z, 0.0)) - field(uvw - vec3<f32>(0.0, ivd.z, 0.0));
    var v: Vert;
    v.pos_ambo = vec4<f32>(ws, a);
    v.normal = vec4<f32>(-normalize(grad), 0.0);
    return v;
}

@compute @workgroup_size(8, 8)
fn cs_mc(@builtin(global_invocation_id) id: vec3<u32>) {
    let cells = u32(rock.voxel_dim.x) - 1u;
    if id.x >= cells || id.y >= cells {
        return;
    }
    let sl = jobs[id.z];
    let uv = vec2<f32>(f32(id.x), f32(id.y)) / f32(cells);
    var c: Cell;
    let ws = vec3<f32>(uv.x * 2.0 - 1.0, sl.y.x, uv.y * 2.0 - 1.0);
    c.uvw = ws_to_uvw(rock, ws);
    c.ws = vec4<f32>(ws, sl.y.y);
    let s = vec4<f32>(rock.inv_voxel_dim_m1.xzy, 0.0);
    c.f0123 = vec4<f32>(field(c.uvw + s.www), field(c.uvw + s.wwz), field(c.uvw + s.xwz), field(c.uvw + s.xww));
    c.f4567 = vec4<f32>(field(c.uvw + s.wyw), field(c.uvw + s.wyz), field(c.uvw + s.xyz), field(c.uvw + s.xyw));
    let i0 = vec4<u32>(saturate4(c.f0123 * 99999.0));
    let i4 = vec4<u32>(saturate4(c.f4567 * 99999.0));
    let cube_case = i0.x | (i0.y << 1u) | (i0.z << 2u) | (i0.w << 3u) | (i4.x << 4u) | (i4.y << 5u) | (i4.z << 6u)
        | (i4.w << 7u);

    var fixed = c.uvw;
    fixed = vec3<f32>(fixed.xy * ((rock.voxel_dim.x - 1.0) / rock.voxel_dim.x) + 0.5 * rock.inv_voxel_dim_m1.xz,
        fixed.z + 0.5 * rock.inv_voxel_dim.y);
    var vol = textureSampleLevel(floater_tex, near_cxy_wz, fixed, 0.0).x;
    vol = saturate((vol - 0.9) * 99999.0);
    if cube_case == 0u || cube_case == 255u || vol <= 0.5 {
        return;
    }
    let n = lut.case_to_numpolys[cube_case].x;
    let at = atomicAdd(&args.vertex_count, n * 3u);
    if at + n * 3u > u32(sl.y.z) {
        atomicSub(&args.vertex_count, n * 3u);
        return;
    }
    var pos = cube_case * 5u;
    for (var p = 0u; p < n; p++) {
        let tri = tri_table[pos];
        pos++;
        verts[at + p * 3u] = place(c, u32(tri.x));
        verts[at + p * 3u + 1u] = place(c, u32(tri.y));
        verts[at + p * 3u + 2u] = place(c, u32(tri.z));
    }
}

fn saturate4(x: vec4<f32>) -> vec4<f32> {
    return clamp(x, vec4<f32>(0.0), vec4<f32>(1.0));
}
