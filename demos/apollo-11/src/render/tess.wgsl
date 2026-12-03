// D3D11's fixed-function tessellator for what this demo uses: tri domain,
// fractional_odd partitioning, triangle_cw output. A port of Microsoft's reference
// (CHWTessellator, MIT licence, as carried by Mesa) with its 16.16 fixed point.
//
// A pass's patches, of all its draws, are tessellated together in three
// dispatches: `count` (an invocation per patch) adds each patch's points and
// indices to its draw's totals, `arrange` (one invocation) gives every draw its
// place in the buffers and writes its indirect draw, and `main` (an invocation
// per patch) writes the points and indices. A dispatch per draw, as it was,
// took as long as its longest patch, one draw after another.

struct Vec4s { d: array<vec4<f32>> }
struct Domain { pid: u32, u: f32, v: f32, pad: u32 }
struct Domains { d: array<Domain> }
struct Indices { d: array<u32> }
struct Counters { points: atomic<u32>, indices: atomic<u32>, overflow: atomic<u32>, pad: u32 }
// A draw to tessellate: (patch-constant register, component) of the four
// factors, its patches (`first`: the mesh triangle of the first one), where
// its patch constants start (in registers) and how many a patch has, the
// HS's greatest factor, the pass's patches before its own, and its slot.
struct Job {
  ueq0: vec2<u32>, veq0: vec2<u32>, weq0: vec2<u32>, inside: vec2<u32>,
  patches: u32, first: u32, pc_base: u32, pc_regs: u32,
  max_factor: f32, before: u32, slot: u32, pad: u32,
}
struct Jobs { d: array<Job> }
// Per job: the totals `count` adds up, then where `arrange` put the draw.
struct Draw { points: atomic<u32>, indices: atomic<u32>, point_base: u32, index_base: u32 }
struct Draws { d: array<Draw> }
// Per patch of the pass: its points and indices within its draw.
struct Places { d: array<vec2<u32>> }
struct Pass {
  job_first: u32, job_count: u32, patches: u32, max_points: u32,
  max_indices: u32, pad0: u32, pad1: u32, pad2: u32,
}
struct Indirect { d: array<u32> }

@group(0) @binding(0) var<storage, read> patch_consts: Vec4s;
@group(0) @binding(1) var<storage, read_write> points: Domains;
@group(0) @binding(2) var<storage, read_write> indices: Indices;
@group(0) @binding(3) var<storage, read_write> counters: Counters;
@group(0) @binding(4) var<uniform> P: Pass;
@group(0) @binding(5) var<storage, read> jobs: Jobs;
@group(0) @binding(6) var<storage, read_write> places: Places;
@group(0) @binding(7) var<storage, read_write> draws: Draws;
@group(0) @binding(8) var<storage, read_write> indirect: Indirect;

const NO_ROOM: u32 = 0xffffffffu;

const FXP_ONE: i32 = 65536;
const FXP_ONE_THIRD: i32 = 0x5555;
const FXP_TWO_THIRDS: i32 = 0xaaaa;
const FXP_ONE_HALF: i32 = 0x8000;
const FXP_FRACTION_MASK: i32 = 0xffff;
const FXP_INTEGER_MASK: i32 = 0x7fff0000;
const EPSILON: f32 = 0.0000152587890625;

const RECIP = array<i32, 65>(
  -1,
  0x10000, 0x8000, 0x5555, 0x4000, 0x3333, 0x2aab, 0x2492, 0x2000,
  0x1c72, 0x199a, 0x1746, 0x1555, 0x13b1, 0x1249, 0x1111, 0x1000,
  0xf0f, 0xe39, 0xd79, 0xccd, 0xc31, 0xba3, 0xb21, 0xaab,
  0xa3d, 0x9d9, 0x97b, 0x925, 0x8d4, 0x889, 0x842, 0x800,
  0x7c2, 0x788, 0x750, 0x71c, 0x6eb, 0x6bd, 0x690, 0x666,
  0x63e, 0x618, 0x5f4, 0x5d1, 0x5b0, 0x591, 0x572, 0x555,
  0x539, 0x51f, 0x505, 0x4ec, 0x4d5, 0x4be, 0x4a8, 0x492,
  0x47e, 0x46a, 0x457, 0x444, 0x432, 0x421, 0x410, 0x400);

const FINAL_POS = array<i32, 33>(0, 32, 16, 8, 17, 4, 18, 9, 19, 2, 20, 10, 21, 5, 22, 11, 23,
  1, 24, 12, 25, 6, 26, 13, 27, 3, 28, 14, 29, 7, 30, 15, 31);
const LOOP_START = array<i32, 33>(1,1,17,9,9,5,5,5,5,3,3,3,3,3,3,3,3,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2);
const LOOP_END = array<i32, 33>(0,0,17,17,25,25,25,25,29,29,29,29,29,29,29,29,31,31,31,31,31,31,31,31,31,31,31,31,31,31,31,31,32);

// floatToIDotF<15, 16, unsigned> for the clamped, positive factors used here.
fn to_fixed(f: f32) -> i32 {
  let bits = bitcast<i32>(f);
  let e = ((bits >> 23) & 0xff) - 127;
  if e < -17 { return 0; }
  var m = (bits & 0x7fffff) | 0x800000;
  let extra = 23 - 16 - e;
  if extra >= 0 {
    let lsb = 1 << u32(extra);
    let mask = lsb - 1;
    let half = lsb >> 1u;
    if (m & lsb) != 0 || (m & mask) > half { m += half; }
    return m >> u32(extra);
  }
  return m << u32(-extra);
}

fn flush(a: f32) -> f32 {
  let b = bitcast<u32>(a) & 0x7fffffffu;
  if b < 0x00800000u { return bitcast<f32>(bitcast<u32>(a) & 0x80000000u); }
  return a;
}
fn is_nan(a: f32) -> bool {
  let i = bitcast<u32>(a);
  return (i & 0x7f800000u) == 0x7f800000u && (i & 0x007fffffu) != 0u;
}
fn tmin(a: f32, b: f32) -> f32 {
  let fa = flush(a); let fb = flush(b);
  if is_nan(fb) { return a; }
  if fa == 0.0 && fb == 0.0 { return select(b, a, (bitcast<u32>(fa) & 0x80000000u) != 0u); }
  return select(b, a, fa < fb);
}
fn tmax(a: f32, b: f32) -> f32 {
  let fa = flush(a); let fb = flush(b);
  if is_nan(fb) { return a; }
  if fa == 0.0 && fb == 0.0 { return select(b, a, (bitcast<u32>(fb) & 0x80000000u) != 0u); }
  return select(b, a, fa >= fb);
}

fn fxp_ceil(x: i32) -> i32 {
  if (x & FXP_FRACTION_MASK) != 0 { return (x & FXP_INTEGER_MASK) + FXP_ONE; }
  return x;
}
fn fxp_floor(x: i32) -> i32 { return x & FXP_INTEGER_MASK; }

fn remove_msb(val: i32) -> i32 {
  var check: i32;
  if val <= 0xffff { check = select(0x8000, 0x80, val <= 0xff); }
  else { check = select(i32(0x80000000u), 0x800000, val <= 0xffffff); }
  for (var i = 0; i < 8; i++) {
    if (val & check) != 0 { return val & ~check; }
    check = i32(u32(check) >> 1u);
  }
  return 0;
}

// Fractional odd partitioning throughout (Odd() is always true here).
struct Ctx { frac: i32, half_points: i32, split: i32, inv_floor: i32, inv_ceil: i32 }

fn num_points(tf: i32) -> i32 {
  return (fxp_ceil(FXP_ONE_HALF + (tf + 1) / 2) * 2) >> 16u;
}

fn context(tf: i32) -> Ctx {
  var c: Ctx;
  var half = (tf + 1) / 2;
  half += FXP_ONE_HALF;
  let fl = fxp_floor(half);
  let ce = fxp_ceil(half);
  c.frac = half - fl;
  c.half_points = ce >> 16u;
  if ce == fl {
    c.split = c.half_points + 1;
  } else if fl == FXP_ONE {
    c.split = 0;
  } else {
    c.split = (remove_msb((fl >> 16u) - 1) << 1u) + 1;
  }
  let nf = ((fl * 2) >> 16u) - 1;
  let nc = ((ce * 2) >> 16u) - 1;
  c.inv_floor = RECIP[nf];
  c.inv_ceil = RECIP[nc];
  return c;
}

fn place(c: Ctx, p_in: i32) -> i32 {
  var p = p_in;
  var flip = false;
  if p >= c.half_points {
    p = (c.half_points << 1u) - p - 1;
    flip = true;
  }
  if p == c.half_points { return FXP_ONE_HALF; }
  let on_ceil = u32(p);
  var on_floor = on_ceil;
  if p > c.split { on_floor -= 1u; }
  let lf = i32(on_floor * u32(c.inv_floor));
  let lc = i32(on_ceil * u32(c.inv_ceil));
  var loc = i32(u32(lf) * u32(FXP_ONE - c.frac) + u32(lc) * u32(c.frac));
  loc = i32((u32(loc) + u32(FXP_ONE_HALF)) >> 16u);
  if flip { loc = FXP_ONE - loc; }
  return loc;
}

var<private> point_base: u32;
var<private> index_base: u32;
var<private> patch_id: u32;
var<private> local_id: u32;
var<private> n_idx: u32;
// Index patching for the third edge of each ring (PatchIndexValue).
var<private> patched: bool;
var<private> in_delta: i32;
var<private> in_bad: i32;
var<private> in_repl: i32;
var<private> out_base_patch: i32;
var<private> out_delta: i32;
var<private> out_bad: i32;
var<private> out_repl: i32;

fn fx_to_f(x: i32) -> f32 {
  return f32(x >> 16u) + f32(x & FXP_FRACTION_MASK) / 65536.0;
}

fn define_point(u: i32, v: i32, at: i32) {
  points.d[point_base + u32(at)] = Domain(patch_id, fx_to_f(u), fx_to_f(v), local_id);
}

fn patch_index(i: i32) -> i32 {
  if !patched { return i; }
  if i >= out_base_patch {
    if i == out_bad { return out_repl; }
    return i + out_delta;
  }
  if i == in_bad { return in_repl; }
  return i + in_delta;
}

fn tri(a: i32, b: i32, c: i32) {
  let o = index_base + n_idx;
  indices.d[o] = point_base + u32(patch_index(a));
  indices.d[o + 1u] = point_base + u32(patch_index(b));
  indices.d[o + 2u] = point_base + u32(patch_index(c));
  n_idx += 3u;
}

fn stitch_regular(n_inside: i32, inside_base: i32, outside_base: i32) {
  // bTrapezoid = true, DIAGONALS_MIRRORED.
  var ip = inside_base;
  var op = outside_base;
  tri(op, op + 1, ip);
  op++;
  var p = 0;
  for (; p < n_inside / 2; p++) {
    tri(op, ip + 1, ip);
    tri(op, op + 1, ip + 1);
    ip++; op++;
  }
  for (; p < n_inside - 1; p++) {
    tri(ip, op, op + 1);
    tri(ip, op + 1, ip + 1);
    ip++; op++;
  }
  tri(op, op + 1, ip);
}

fn stitch_transition(inside_base: i32, in_half_in: i32, outside_base: i32, out_half_in: i32) {
  // Both parities are odd for fractional_odd.
  let in_half = in_half_in - 1;
  let out_half = out_half_in - 1;
  var op = outside_base;
  var ip = inside_base;
  let i_start = min(LOOP_START[in_half], LOOP_START[out_half]);
  let i_end = max(LOOP_END[in_half], LOOP_END[out_half]);
  if FINAL_POS[0] < out_half {
    tri(op, op + 1, ip);
    op++;
  }
  for (var i = i_start; i <= i_end; i++) {
    if FINAL_POS[i] < in_half {
      tri(ip, op, ip + 1);
      ip++;
    }
    if FINAL_POS[i] < out_half {
      tri(op, op + 1, ip);
      op++;
    }
  }
  // Odd/odd: quad in the middle.
  tri(ip, op, ip + 1);
  tri(ip + 1, op, op + 1);
  ip++; op++;
  for (var i = i_end; i >= i_start; i--) {
    if FINAL_POS[i] < out_half {
      tri(op, op + 1, ip);
      op++;
    }
    if FINAL_POS[i] < in_half {
      tri(ip, op, ip + 1);
      ip++;
    }
  }
  if FINAL_POS[0] < out_half {
    tri(op, op + 1, ip);
    op++;
  }
}

fn factor(job: Job, at: vec2<u32>, local: u32) -> f32 {
  let v = patch_consts.d[job.pc_base + local * job.pc_regs + at.x];
  return v[at.y];
}

// The job of the pass's patch `g`: the last one with no more than `g` patches
// before it.
fn job_of(g: u32) -> u32 {
  var lo = P.job_first;
  var hi = P.job_first + P.job_count;
  for (var k = 0; k < 16 && hi - lo > 1u; k++) {
    let mid = (lo + hi) / 2u;
    if jobs.d[mid].before <= g { lo = mid; } else { hi = mid; }
  }
  return lo;
}

// What `prepare` finds of a patch.
var<private> job_at: u32;
var<private> unit: bool;
var<private> out_ctx: array<Ctx, 3>;
var<private> in_ctx: Ctx;
var<private> n_out: array<i32, 3>;
var<private> n_in: i32;
var<private> inside_point_base: i32;

// Reads patch `g` of the pass: its factors as the tessellator rounds them and
// the numbers of its points and indices (none for a culled patch).
fn prepare(g: u32) -> vec2<u32> {
  job_at = job_of(g);
  let job = jobs.d[job_at];
  let local = g - job.before;
  patch_id = job.first + local;
  local_id = local;
  unit = false;
  // The HS's maxtessfactor clamps the factors before the tessellator.
  var tf = array<f32, 3>(factor(job, job.ueq0, local), factor(job, job.veq0, local), factor(job, job.weq0, local));
  var inside = factor(job, job.inside, local);
  // Culled patch: any edge factor not > 0 (NaN included).
  if !(tf[0] > 0.0) || !(tf[1] > 0.0) || !(tf[2] > 0.0) { return vec2<u32>(0u); }
  for (var e = 0; e < 3; e++) { tf[e] = tmin(job.max_factor, tf[e]); }
  inside = tmin(job.max_factor, inside);
  var lower = 1.0;
  let upper = 63.0;
  for (var e = 0; e < 3; e++) { tf[e] = tmin(upper, tmax(lower, tf[e])); }
  let half_eps = 1.0 + EPSILON / 2.0;
  if tf[0] > half_eps || tf[1] > half_eps || tf[2] > half_eps {
    lower = 1.0 + EPSILON;
  }
  inside = tmin(upper, tmax(lower, inside));

  var out_fx = array<i32, 3>(to_fixed(tf[0]), to_fixed(tf[1]), to_fixed(tf[2]));
  let in_fx = to_fixed(inside);

  if in_fx == FXP_ONE && out_fx[0] == FXP_ONE && out_fx[1] == FXP_ONE && out_fx[2] == FXP_ONE {
    unit = true;
    return vec2<u32>(3u, 3u);
  }

  var n_points = 0;
  for (var e = 0; e < 3; e++) {
    out_ctx[e] = context(out_fx[e]);
    n_out[e] = num_points(out_fx[e]);
    n_points += n_out[e];
  }
  n_points -= 3;
  in_ctx = context(in_fx);
  n_in = max(4, num_points(in_fx));
  inside_point_base = n_points;
  let rings_i = (n_in >> 1u) - 1;
  n_points += 3 * (rings_i * (rings_i + 1) - rings_i);

  // Index count, as TriGenerateConnectivity produces them.
  var n_indices = 0;
  {
    var no = n_out;
    let num_rings = (n_in + 1) >> 1u;
    for (var ring = 1; ring < num_rings; ring++) {
      let ni = n_in - 2 * ring;
      for (var e = 0; e < 3; e++) {
        n_indices += (ni + no[e] - 2) * 3;
        no[e] = ni;
      }
    }
    n_indices += 3;
  }
  return vec2<u32>(u32(n_points), u32(n_indices));
}

@compute @workgroup_size(64)
fn count(@builtin(global_invocation_id) gid: vec3<u32>) {
  if gid.x >= P.patches { return; }
  let n = prepare(gid.x);
  if n.x == 0u { return; }
  places.d[gid.x] = vec2<u32>(atomicAdd(&draws.d[job_at].points, n.x), atomicAdd(&draws.d[job_at].indices, n.y));
}

// A draw that does not fit draws nothing.
@compute @workgroup_size(1)
fn arrange() {
  var p = atomicLoad(&counters.points);
  var i = atomicLoad(&counters.indices);
  for (var j = P.job_first; j < P.job_first + P.job_count; j++) {
    let np = atomicLoad(&draws.d[j].points);
    let ni = atomicLoad(&draws.d[j].indices);
    // DrawIndexedIndirect: index_count, instance_count, first_index, base_vertex, first_instance
    let o = jobs.d[j].slot * 5u;
    let fits = p + np <= P.max_points && i + ni <= P.max_indices;
    draws.d[j].point_base = select(NO_ROOM, p, fits);
    draws.d[j].index_base = i;
    indirect.d[o] = select(0u, ni, fits);
    indirect.d[o + 1u] = 1u;
    indirect.d[o + 2u] = select(0u, i, fits);
    indirect.d[o + 3u] = 0u;
    indirect.d[o + 4u] = 0u;
    if fits {
      p += np;
      i += ni;
    } else {
      atomicAdd(&counters.overflow, 1u);
    }
  }
  atomicStore(&counters.points, p);
  atomicStore(&counters.indices, i);
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
  if gid.x >= P.patches { return; }
  let n = prepare(gid.x);
  if n.x == 0u { return; }
  let room = draws.d[job_at].point_base;
  if room == NO_ROOM { return; }
  let spot = places.d[gid.x];
  point_base = room + spot.x;
  index_base = draws.d[job_at].index_base + spot.y;
  n_idx = 0u;

  if unit {
    define_point(0, FXP_ONE, 0);
    define_point(0, 0, 1);
    define_point(FXP_ONE, 0, 2);
    tri(0, 1, 2);
    return;
  }

  // TriGeneratePoints: outer ring clockwise from V, then the inner rings.
  var off = 0;
  for (var e = 0; e < 3; e++) {
    let parity = e & 1;
    let end_p = n_out[e] - 1;
    for (var p = 0; p < end_p; p++) {
      let q = select(end_p - p, p, parity != 0);
      let param = place(out_ctx[e], q);
      if e == 0 {
        define_point(0, param, off);
      } else {
        define_point(param, select(0, FXP_ONE - param, e == 2), off);
      }
      off++;
    }
  }
  let num_rings_pts = n_in >> 1u;
  for (var ring = 1; ring < num_rings_pts; ring++) {
    let start_p = ring;
    let end_p = n_in - 1 - start_p;
    for (var e = 0; e < 3; e++) {
      let parity = e & 1;
      var perp = place(in_ctx, start_p);
      perp = perp * FXP_TWO_THIRDS;
      perp = (perp + FXP_ONE_HALF) >> 16u;
      for (var p = start_p; p < end_p; p++) {
        let q = select(end_p - (p - start_p), p, parity != 0);
        let param = place(in_ctx, q);
        let d = (perp + 1) / 2;
        if e == 0 {
          define_point(perp, param - d, off);
        } else if e == 1 {
          define_point(param - d, perp, off);
        } else {
          define_point(param - d, FXP_ONE - (param - d) - perp, off);
        }
        off++;
      }
    }
  }

  // TriGenerateConnectivity.
  let num_rings = (n_in + 1) >> 1u;
  var outside_half = array<i32, 3>(out_ctx[0].half_points, out_ctx[1].half_points, out_ctx[2].half_points);
  var nout = n_out;
  var inside_edge_base = inside_point_base;
  var outside_edge_base = 0;
  for (var ring = 1; ring < num_rings; ring++) {
    let ni = n_in - 2 * ring;
    let edge0_inside = inside_edge_base;
    let edge0_outside = outside_edge_base;
    for (var e = 0; e < 3; e++) {
      var ib0 = inside_edge_base;
      var ob0 = outside_edge_base;
      if e == 2 {
        in_delta = inside_edge_base;
        in_bad = ni - 1;
        in_repl = edge0_inside;
        out_base_patch = in_bad + 1;
        out_delta = outside_edge_base - out_base_patch;
        out_bad = out_base_patch + nout[e] - 1;
        out_repl = edge0_outside;
        patched = true;
        ib0 = 0;
        ob0 = out_base_patch;
      }
      if ring == 1 {
        stitch_transition(ib0, in_ctx.half_points, ob0, outside_half[e]);
      } else {
        stitch_regular(ni, ib0, ob0);
      }
      if e == 2 { patched = false; }
      outside_edge_base += nout[e] - 1;
      inside_edge_base += ni - 1;
      nout[e] = ni;
    }
    if ring == 1 {
      for (var e = 0; e < 3; e++) { outside_half[e] = in_ctx.half_points; }
    }
  }
  // Odd: the centre triangle.
  tri(outside_edge_base, outside_edge_base + 1, outside_edge_base + 2);
}
