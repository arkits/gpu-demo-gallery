// Fractional-odd triangle partitioning adapted from the Microsoft D3D11
// tessellator reference. See docs/TESSELLATOR-LICENSE.txt.
struct TessCamera {
    view_proj: mat4x4<f32>,
    inverse_view_proj: mat4x4<f32>,
    eye_time: vec4<f32>,
    direction_day: vec4<f32>,
    settings: vec4<f32>,
    fog: vec4<f32>,
    night_fog: vec4<f32>,
    day_fog: vec4<f32>,
    night_tint: vec4<f32>,
    day_tint: vec4<f32>,
    display: vec4<f32>,
};

struct ControlPoint {
    position_u: vec4<f32>,
    normal_v: vec4<f32>,
};
struct Placement {
    model: mat4x4<f32>,
    color: vec4<f32>,
    flags: vec4<f32>,
    block: vec4<f32>,
};

// The frame settings are followed by the authored edge scale and max factor.
@group(0) @binding(0) var<uniform> camera: TessCamera;
@group(0) @binding(1) var<uniform> settings: vec4<f32>;
@group(0) @binding(2) var<storage, read> source: array<ControlPoint>;
@group(0) @binding(3) var<storage, read> instances: array<Placement>;
@group(0) @binding(4) var<storage, read> jobs: array<vec4<u32>>;
// Each domain point of a patch once: the patch it belongs to and where in it.
@group(0) @binding(5) var<storage, read_write> points: array<vec2<u32>>;
// The indexed indirect draw's five words, then the number of points made.
@group(0) @binding(6) var<storage, read_write> draw_args: array<atomic<u32>, 6>;
@group(0) @binding(7) var<storage, read_write> budget: array<atomic<u32>, 9>;
// Three point numbers a triangle.
@group(0) @binding(8) var<storage, read_write> indices: array<u32>;
var<workgroup> tally: array<atomic<u32>, 7>;

const SCALES = array(1.0, 0.85, 0.65, 0.5, 0.33, 0.125, 0.0);

const ONE = 65536u;
const HALF = 32768u;
const SPLIT_ORDER = array(
    0u, 32u, 16u, 8u, 17u, 4u, 18u, 9u, 19u, 2u, 20u, 10u, 21u, 5u, 22u, 11u, 23u,
    1u, 24u, 12u, 25u, 6u, 26u, 13u, 27u, 3u, 28u, 14u, 29u, 7u, 30u, 15u, 31u
);

struct Edge {
    half_points: u32,
    blend: u32,
    split: u32,
    lo_recip: u32,
    hi_recip: u32,
};

fn reciprocal(n: u32) -> u32 {
    return (ONE + n / 2u) / n;
}

fn make_edge(factor: u32) -> Edge {
    let h = (factor + 1u) / 2u + HALF;
    let lo = h >> 16u;
    let hi = (h + ONE - 1u) >> 16u;
    var split = hi + 1u;
    if lo != hi {
        split = 0u;
        if lo > 1u {
            let value = lo - 1u;
            split = ((value ^ (1u << firstLeadingBit(value))) << 1u) + 1u;
        }
    }
    return Edge(hi, h & 65535u, split, reciprocal(lo * 2u - 1u), reciprocal(hi * 2u - 1u));
}

fn edge_steps(edge: Edge) -> u32 {
    return edge.half_points * 2u - 1u;
}

fn along(edge: Edge, index: u32) -> u32 {
    let flip = index >= edge.half_points;
    let i = select(index, edge_steps(edge) - index, flip);
    let low = (i - u32(i > edge.split)) * edge.lo_recip;
    let high = i * edge.hi_recip;
    let value = (low * (ONE - edge.blend) + high * edge.blend + HALF) >> 16u;
    return select(value, ONE - value, flip);
}

fn point(edge: Edge, side: u32, ring: u32, index: u32) -> vec2<u32> {
    let t = select(edge_steps(edge) - ring - index, ring + index, side == 1u);
    let delta = (along(edge, ring) * 0xaaaau + HALF) >> 16u;
    let axial = along(edge, t) - (delta + 1u) / 2u;
    switch side {
        case 0u: { return vec2(delta, axial); }
        case 1u: { return vec2(axial, delta); }
        default: { return vec2(axial, ONE - axial - delta); }
    }
}

struct Ring {
    edge: Edge,
    side: u32,
    level: u32,
    // The number of the ring's first point; the others follow it.
    first: u32,
};
fn ring_point(ring: Ring, index: u32) -> u32 {
    return ring.first + index;
}

fn write_ring(ring: Ring, count: u32, patch_ref: u32) {
    for (var i = 0u; i < count; i += 1u) {
        points[ring.first + i] = vec2(patch_ref, vertex_word(point(ring.edge, ring.side, ring.level, i)));
    }
}

fn vertex_word(p: vec2<u32>) -> u32 {
    // The three corners are the only domain samples with a component equal to 1.
    return min(p.x, 65535u) | (min(p.y, 65535u) << 16u);
}

struct Output {
    offset: u32,
};
fn triangle(out: ptr<function, Output>, a: u32, b: u32, c: u32) {
    let offset = (*out).offset;
    if offset + 2u < arrayLength(&indices) {
        indices[offset] = a;
        indices[offset + 1u] = b;
        indices[offset + 2u] = c;
    }
    (*out).offset += 3u;
}

fn advance_outside(out: ptr<function, Output>, inner: Ring, outer: Ring, i: u32, j: ptr<function, u32>) {
    triangle(out, ring_point(outer, *j), ring_point(outer, *j + 1u), ring_point(inner, i));
    *j += 1u;
}

fn advance_inside(out: ptr<function, Output>, inner: Ring, outer: Ring, i: ptr<function, u32>, j: u32) {
    triangle(out, ring_point(inner, *i), ring_point(outer, j), ring_point(inner, *i + 1u));
    *i += 1u;
}

fn transition(out: ptr<function, Output>, inner: Ring, outer: Ring) {
    let i_half = inner.edge.half_points - 1u;
    let j_half = outer.edge.half_points - 1u;
    var i = 0u;
    var j = 0u;
    if j_half > 0u {
        advance_outside(out, inner, outer, i, &j);
    }
    for (var order = 1u; order < 33u; order += 1u) {
        if SPLIT_ORDER[order] < i_half {
            advance_inside(out, inner, outer, &i, j);
        }
        if SPLIT_ORDER[order] < j_half {
            advance_outside(out, inner, outer, i, &j);
        }
    }
    advance_inside(out, inner, outer, &i, j);
    advance_outside(out, inner, outer, i, &j);
    for (var order = 32u; order > 0u; order -= 1u) {
        if SPLIT_ORDER[order] < j_half {
            advance_outside(out, inner, outer, i, &j);
        }
        if SPLIT_ORDER[order] < i_half {
            advance_inside(out, inner, outer, &i, j);
        }
    }
    if j_half > 0u {
        advance_outside(out, inner, outer, i, &j);
    }
}

fn stitch_inner(out: ptr<function, Output>, inner: Ring, outer: Ring) {
    let steps = edge_steps(inner.edge) - inner.level * 2u;
    var p = 0u;
    advance_outside(out, inner, outer, 0u, &p);
    for (var i = 0u; i < steps; i += 1u) {
        let a = ring_point(inner, i);
        let b = ring_point(inner, i + 1u);
        let c = ring_point(outer, p);
        let d = ring_point(outer, p + 1u);
        if i <= steps / 2u {
            triangle(out, c, b, a);
            triangle(out, c, d, b);
        } else {
            triangle(out, a, c, d);
            triangle(out, a, d, b);
        }
        p += 1u;
    }
    advance_outside(out, inner, outer, steps, &p);
}

fn tess_position(model: Placement, object: vec3<f32>) -> vec3<f32> {
    let world = (model.model * vec4(object, 1.0)).xyz;
    let id = i32(model.flags.y) & 255;
    if (id & 224) == 0 { return world; }
    let phase = (world.x - model.block.x + world.z - model.block.y) * 0.0025
        + 1.5707963 * f32((id >> 5) - 1);
    let t = 0.1 * camera.eye_time.w + phase;
    return world + vec3(2.5 * (sin(t * 1.25 + 1.0) + sin(t * 0.55)),
        5.0 * sin(t * 0.5), 2.5 * (sin(t * 0.35 + 2.0) + sin(t * 0.95)));
}

fn offscreen_code(clip: vec4<f32>) -> f32 {
    let p = clip.xy / clip.w;
    return 1.0 - 2.0 * f32(p.y <= -1.1) - 5.0 * f32(p.y >= 1.1)
        - 15.0 * f32(p.x <= -1.1) - 45.0 * f32(p.x >= 1.1);
}

fn hull_factors(patch_index: u32, job: vec4<u32>) -> vec4<f32> {
    let instance = instances[job.z];
    let shape = bitcast<f32>(job.w);
    let base = job.x + patch_index * 3u;
    var pos: array<vec3<f32>, 3>;
    var clip: array<vec4<f32>, 3>;
    var code: array<f32, 3>;
    var factors: array<f32, 3>;
    for (var i = 0u; i < 3u; i += 1u) {
        pos[i] = tess_position(instance, source[base + i].position_u.xyz);
        clip[i] = camera.view_proj * vec4(pos[i], 1.0);
        code[i] = offscreen_code(clip[i]);
        factors[i] = select(code[i], shape, code[i] > 0.0);
    }
    if max(clip[0].w, max(clip[1].w, clip[2].w)) < 1.0 ||
       (min(clip[0].w, min(clip[1].w, clip[2].w)) > 0.0 && code[0] < 0.0 && code[0] == code[1] && code[1] == code[2]) {
        return vec4(0.0);
    }
    var replacement = (max(factors[0], 0.0) + max(factors[1], 0.0) + max(factors[2], 0.0)) / 3.0;
    if replacement == 0.0 { replacement = settings.z * 0.5; }
    var edge_factors: vec3<f32>;
    var total = 0.0;
    let x_proj = 1.0 / (tan(0.660595 * 0.5) * camera.settings.x / camera.display.y);
    for (var side = 0u; side < 3u; side += 1u) {
        let a = (side + 1u) % 3u;
        let b = (side + 2u) % 3u;
        let midpoint_depth = (clip[a].w + clip[b].w) * 0.5;
        let weight = select(replacement, factors[a], factors[a] > 0.0)
            + select(replacement, factors[b], factors[b] > 0.0);
        let f = select(0.0, weight * distance(pos[a], pos[b]) * x_proj / midpoint_depth * settings.y,
            abs(midpoint_depth) > 0.00001);
        total += f;
        edge_factors[side] = f;
    }

    return vec4(edge_factors, total * 0.33333);
}

fn fixed_factors(factors: vec4<f32>, scale: f32) -> vec4<u32> {
    return vec4<u32>(round(clamp(factors * scale, vec4(1.0), vec4(settings.z)) * f32(ONE)));
}

fn steps_for(factor: u32) -> u32 {
    return ((factor + 3u * ONE - 1u) >> 17u) * 2u - 1u;
}

fn triangle_count(factors: vec4<u32>) -> u32 {
    if all(factors == vec4(ONE)) { return 1u; }
    let inner = steps_for(max(ONE + 1u, factors.w));
    let rings = (inner - 1u) / 2u;
    let boundary = steps_for(factors.x) + steps_for(factors.y) + steps_for(factors.z);
    return 1u + boundary + (3u * inner - 6u) + 6u * rings * (rings - 1u);
}

@compute @workgroup_size(32)
fn count_mesh(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    let index = group.y * 256u + group.x;
    if index < u32(settings.x) {
        let job = jobs[index + u32(settings.w)];
        for (var patch_index = lane; patch_index < job.y; patch_index += 32u) {
            let factors = hull_factors(patch_index, job);
            if any(factors != vec4(0.0)) {
                for (var level = 0u; level < 7u; level += 1u) {
                    let count = triangle_count(fixed_factors(factors, SCALES[level]));
                    atomicAdd(&tally[level], count * 3u);
                }
            }
        }
    }
    workgroupBarrier();
    if lane < 7u { atomicAdd(&budget[lane], atomicLoad(&tally[lane])); }
}

@compute @workgroup_size(1)
fn choose_budget() {
    var level = 6u;
    for (var candidate = 0u; candidate < 6u; candidate += 1u) {
        if atomicLoad(&budget[candidate]) <= arrayLength(&indices) {
            level = candidate;
            break;
        }
    }
    atomicStore(&budget[7], level);
}

fn tessellate(job_index: u32, patch_index: u32, job: vec4<u32>) {
    let factors = hull_factors(patch_index, job);
    if all(factors == vec4(0.0)) { return; }
    let fixed = fixed_factors(factors, SCALES[atomicLoad(&budget[7])]);
    let patch_ref = job_index | (patch_index << 16u);
    if all(fixed == vec4(ONE)) {
        let first = atomicAdd(&draw_args[5], 3u);
        var out = Output(atomicAdd(&draw_args[0], 3u));
        if first + 3u > arrayLength(&points) {
            // No room: a triangle without area.
            triangle(&out, 0u, 0u, 0u);
            return;
        }
        points[first] = vec2(patch_ref, vertex_word(vec2(0u, ONE)));
        points[first + 1u] = vec2(patch_ref, vertex_word(vec2(0u, 0u)));
        points[first + 2u] = vec2(patch_ref, vertex_word(vec2(ONE, 0u)));
        triangle(&out, first, first + 1u, first + 2u);
        return;
    }

    let inner = make_edge(max(ONE + 1u, fixed.w));
    let rings = inner.half_points - 1u;
    let steps = edge_steps(inner);
    let edges = array(make_edge(fixed.x), make_edge(fixed.y), make_edge(fixed.z));
    // The boundary's points side by side (a corner belongs to both its sides), then
    // ring by ring inwards: ring r has steps + 1 - 2r points a side.
    let boundary = array(edge_steps(edges[0]) + 1u, edge_steps(edges[1]) + 1u, edge_steps(edges[2]) + 1u);
    let boundary_points = boundary[0] + boundary[1] + boundary[2];
    let point_count = boundary_points + 3u * rings * (steps - rings);
    let index_count = triangle_count(fixed) * 3u;
    let first = atomicAdd(&draw_args[5], point_count);
    var out = Output(atomicAdd(&draw_args[0], index_count));
    if out.offset >= arrayLength(&indices) { return; }
    if first + point_count > arrayLength(&points) {
        for (var i = 0u; i < index_count; i += 3u) {
            triangle(&out, 0u, 0u, 0u);
        }
        return;
    }
    var outer: array<Ring, 3>;
    var next = first;
    for (var side = 0u; side < 3u; side += 1u) {
        outer[side] = Ring(edges[side], side, 0u, next);
        write_ring(outer[side], boundary[side], patch_ref);
        next += boundary[side];
    }
    let inside = first + boundary_points;
    for (var ring = 1u; ring <= rings; ring += 1u) {
        for (var side = 0u; side < 3u; side += 1u) {
            write_ring(inner_ring(inner, side, ring, inside, steps), steps + 1u - 2u * ring, patch_ref);
        }
    }
    for (var side = 0u; side < 3u; side += 1u) {
        transition(&out, inner_ring(inner, side, 1u, inside, steps), outer[side]);
    }
    for (var ring = 2u; ring <= rings; ring += 1u) {
        for (var side = 0u; side < 3u; side += 1u) {
            stitch_inner(&out, inner_ring(inner, side, ring, inside, steps),
                inner_ring(inner, side, ring - 1u, inside, steps));
        }
    }
    triangle(&out, inner_ring(inner, 0u, rings, inside, steps).first,
        inner_ring(inner, 1u, rings, inside, steps).first,
        inner_ring(inner, 2u, rings, inside, steps).first);
}

// Ring `level` (from 1) of the inside: the rings before it hold
// 3 (level - 1)(steps + 1 - level) points.
fn inner_ring(edge: Edge, side: u32, level: u32, inside: u32, steps: u32) -> Ring {
    return Ring(edge, side, level,
        inside + 3u * (level - 1u) * (steps + 1u - level) + side * (steps + 1u - 2u * level));
}

@compute @workgroup_size(32)
fn build_mesh(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    let index = group.y * 256u + group.x;
    if index >= u32(settings.x) { return; }
    let job_index = index + u32(settings.w);
    let job = jobs[job_index];
    for (var patch_index = lane; patch_index < job.y; patch_index += 32u) {
        tessellate(job_index, patch_index, job);
    }
}

@compute @workgroup_size(1)
fn prepare_draw() {
    let vertex_count = min(atomicLoad(&draw_args[0]), (arrayLength(&indices) / 3u) * 3u);
    atomicStore(&draw_args[0], vertex_count);
    atomicStore(&draw_args[1], 1u);
    atomicAdd(&budget[8], vertex_count / 3u);
}
