// build_ambo.psh (gradient + ambient occlusion), floater_start.psh and
// floater_max.psh (finding rock not attached to anything), one thin slice
// each.

struct AmboLut {
    ambo_dist: array<vec4<f32>, 16>,
    occlusion_amt: array<vec4<f32>, 16>,
    rays32: array<vec4<f32>, 32>,
    rays64: array<vec4<f32>, 64>,
}

struct FloaterCB {
    // .x pass 0/1/2; .yzw ray_sign_mult.
    pass_and_sign: vec4<f32>,
}

@group(0) @binding(0) var<uniform> rock: RockCB;
@group(0) @binding(1) var<uniform> lut: AmboLut;
@group(0) @binding(2) var<storage, read> ypos: array<vec4<f32>>;
@group(0) @binding(3) var field_tex: texture_3d<f32>;
@group(0) @binding(4) var floater_tex: texture_3d<f32>;
// Linear_ClampXY_WrapZ and Nearest_ClampXY_WrapZ.
@group(0) @binding(5) var lin_cxy_wz: sampler;
@group(0) @binding(6) var near_cxy_wz: sampler;
@group(0) @binding(7) var<uniform> fl: FloaterCB;

fn slice_uvw(q: Quad) -> vec3<f32> {
    let tex = q.pos.xy / vec2<f32>(rock.voxel_dim.x, rock.voxel_dim.z);
    let ws = vec3<f32>(tex.x * 2.0 - 1.0, ypos[q.inst].x, tex.y * 2.0 - 1.0);
    return ws_to_uvw(rock, ws);
}

fn field(p: vec3<f32>) -> f32 {
    return textureSampleLevel(field_tex, lin_cxy_wz, p, 0.0).x;
}

@fragment
fn fs_ambo(q: Quad) -> @location(0) vec4<f32> {
    let uvw = slice_uvw(q);
    let ivd = rock.inv_voxel_dim;
    var grad: vec3<f32>;
    grad.x = field(uvw + vec3<f32>(ivd.x, 0.0, 0.0) * 0.5) - field(uvw - vec3<f32>(ivd.x, 0.0, 0.0) * 0.5);
    grad.y = field(uvw + vec3<f32>(0.0, 0.0, ivd.y) * 0.5) - field(uvw - vec3<f32>(0.0, 0.0, ivd.y) * 0.5);
    grad.z = field(uvw + vec3<f32>(0.0, ivd.z, 0.0) * 0.5) - field(uvw - vec3<f32>(0.0, ivd.z, 0.0) * 0.5);
    grad = normalize(grad);

    let tweaked = ivd.xzy * min(1.0, rock.voxel_dim.x / 160.0);
    var ambo = 0.0;
    let skip = 1.25;
    let dist_cells = min(MAX_AMBO_RAY_DIST_CELLS, rock.voxel_dim.x * 0.2);
    for (var i = 0; i < AMBO_RAYS; i++) {
        let dir = lut.rays32[i].xyz;
        var start = uvw;
        start.z += rock.inv_voxel_dim_m1.y;
        var now = start + dir * ivd.xzy * skip;
        var delta = dir * tweaked * dist_cells;
        var this_ = 1.0;
        delta *= 1.0 / 16.0;
        for (var j = 0; j < 16; j++) {
            now += delta;
            let t = field(now);
            this_ = mix(this_, 0.0, saturate(t * 99.0) * lut.occlusion_amt[j].z);
        }
        ambo += this_;
    }
    ambo *= 1.0 / f32(AMBO_RAYS);
    return vec4<f32>(-grad * 0.5 + 0.5, ambo);
}

fn is_solid(base: vec3<f32>, offset: vec3<f32>) -> f32 {
    return saturate(999.0 * field(base + rock.inv_voxel_dim.xzy * offset));
}

@fragment
fn fs_floater_start(q: Quad) -> @location(0) vec4<f32> {
    let uvw = slice_uvw(q);
    var fixed = uvw;
    fixed = vec3<f32>(fixed.xy * ((rock.voxel_dim.x - 1.0) / rock.voxel_dim.x), fixed.z + 0.5 * rock.inv_voxel_dim.y);
    let sign = fl.pass_and_sign.yzw;
    var count = 0.0;
    for (var i = 0; i < 32; i++) {
        let dir = lut.rays32[i].xyz * sign;
        var misses = 0.0;
        var weight = 1.0;
        // fxc turns pow(x, 2) into x*x, defined for negative x too.
        let weight_mult = 1.2 + 0.2 * (dir.y * dir.y);
        var len = 0.0;
        for (var j = 1; j < 20; j++) {
            var off = dir * (f32(j) * 0.5);
            off.z = clamp(off.z, -7.0, 7.0);
            let solid = is_solid(fixed, off);
            misses += 1.0 - solid;
            let count_it = solid * saturate(2.0 - misses);
            len += count_it * weight;
            weight *= mix(1.0, weight_mult, count_it);
        }
        count += len;
    }
    return vec4<f32>(saturate(count * 0.016 * 0.1), 0.0, 0.0, 0.0);
}

@fragment
fn fs_floater_max(q: Quad) -> @location(0) vec4<f32> {
    let uvw = slice_uvw(q);
    var fixed = uvw;
    fixed = vec3<f32>(fixed.xy - 0.5 * rock.inv_voxel_dim_m1.xz, fixed.z + 0.5 * rock.inv_voxel_dim.y);
    let pass_ = u32(fl.pass_and_sign.x);
    let sign = fl.pass_and_sign.yzw;
    let misses_allowed = f32(5 - i32(pass_));
    var f = textureSampleLevel(floater_tex, near_cxy_wz, fixed, 0.0).x;
    if f < 0.91 || pass_ < 2u {
        var ray_num = pass_ * 23u;
        var k = 0;
        var dir = lut.rays64[ray_num].xyz * sign;
        var misses = 0.0;
        var alive = 0.0;
        var start = vec3<f32>(0.0);
        var last_good = vec3<f32>(0.0);
        var bounces = 0;
        for (var j = 0; j < 100; j++) {
            for (var z = 0; z < 4; z++) {
                var off = start + dir * f32(k) * 0.5;
                off.z = clamp(off.z, -6.0, 6.0);
                let solid = is_solid(fixed, off);
                misses += 1.0 - solid;
                alive = saturate(misses_allowed - misses);
                let f_this = textureSampleLevel(floater_tex, near_cxy_wz, fixed + rock.inv_voxel_dim.xzy * off, 0.0).x;
                f = mix(f, max(f, f_this), solid * alive);
                last_good = mix(last_good, off, vec3<f32>(solid * alive));
                k++;
            }
            let start_new = 1 - i32(alive);
            ray_num += u32(start_new);
            dir = lut.rays64[ray_num % 64u].xyz * sign;
            k *= 1 - start_new;
            misses *= f32(1 - start_new);
            start = mix(start, last_good, vec3<f32>(f32(start_new)));
            bounces += start_new;
            let reset = start_new * max(0, bounces + 1 - 3);
            start = mix(start, vec3<f32>(0.0), vec3<f32>(f32(reset)));
            bounces *= 1 - reset;
        }
    }
    return vec4<f32>(f, 0.0, 0.0, 0.0);
}
