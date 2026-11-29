//! Assembles the ray tracing compute shader: translated OptiX programs (see `ptx.rs`) plus the
//! parts OptiX/SceniX provided natively (acceleration structure traversal, the SceniX triangle
//! intersection program, texture samplers, program dispatch).

use std::collections::HashMap;
use std::fmt::Write;

use crate::Error;
use crate::ptx::{self, Gen, Kind, Module, PAYLOAD_WORDS};

/// Program ids stored in a material's `__program` word.
pub const PROGRAMS: [&str; 5] = ["uber", "phong", "metal", "glass", "carpaint"];
/// Frames of suspended Whitted closest-hit invocations (DesignGarage sets maxReflectionDepth
/// and maxRefractionDepth to 5; the depth counter allows at most 6 nested invocations).
pub const WHITTED_DEPTH: usize = 8;

pub struct Sources {
    pub raygen: Module,
    /// Indexed like `PROGRAMS`.
    pub materials: Vec<Module>,
}

impl Sources {
    pub fn parse(raygen: &str, materials: &[&str]) -> Result<Self, Error> {
        Ok(Self {
            raygen: ptx::parse(raygen)?,
            materials: materials
                .iter()
                .map(|s| ptx::parse(s))
                .collect::<Result<_, _>>()?,
        })
    }

    /// Word bases of the constant tables in the `consts` buffer and their contents.
    pub fn constants(&self) -> (HashMap<String, usize>, Vec<u32>) {
        let mut base = HashMap::new();
        let mut words = Vec::new();
        for m in std::iter::once(&self.raygen).chain(self.materials.iter()) {
            for (name, data) in ptx::const_tables(m) {
                if let Some(&b) = base.get(&name) {
                    let b: usize = b;
                    if words[b..b + data.len()] != data[..] {
                        // Identical names must carry identical tables across modules.
                        continue;
                    }
                    continue;
                }
                base.insert(name, words.len());
                words.extend(data);
            }
        }
        (base, words)
    }
}

const RUNTIME: &str = r#"
struct Node { lo: vec3<f32>, a: u32, hi: vec3<f32>, n: u32 }
struct TexInfo { base: u32, w: u32, h: u32, wrap: u32 }
struct AH14 { pl: array<u32, 14>, code: u32 }
struct AH4 { pl: array<u32, 4>, code: u32 }
struct AH5 { pl: array<u32, 5>, code: u32 }

@group(0) @binding(0) var<storage, read> ctx: array<u32>;
@group(0) @binding(1) var<storage, read> matp: array<u32>;
@group(0) @binding(2) var<storage, read> consts: array<u32>;
@group(0) @binding(3) var<storage, read> nodes: array<Node>;
@group(0) @binding(4) var<storage, read> tris: array<vec4<u32>>;
@group(0) @binding(5) var<storage, read> pos: array<f32>;
@group(0) @binding(6) var<storage, read> vattr: array<f32>;
@group(0) @binding(7) var<storage, read> texinfo: array<TexInfo>;
@group(0) @binding(8) var<storage, read> texels: array<u32>;
@group(0) @binding(9) var<storage, read_write> deposit: array<vec4<f32>>;

// Hit record of the invocation being dispatched (copied into locals by every program).
var<private> h_ray: array<u32, 9>;
var<private> h_attr: array<u32, 20>;
var<private> h_t: f32;

fn texel(t: TexInfo, x: i32, y: i32) -> vec4<f32> {
  var xi = x; var yi = y;
  let w = i32(t.w); let h = i32(t.h);
  if ((t.wrap & 1u) != 0u) { xi = clamp(xi, 0, w - 1); } else { xi = ((xi % w) + w) % w; }
  if ((t.wrap & 2u) != 0u) { yi = clamp(yi, 0, h - 1); } else { yi = ((yi % h) + h) % h; }
  return unpack4x8unorm(texels[t.base + u32(yi * w + xi)]);
}

// rtTextureSampler: normalized coordinates, linear filtering, normalized float reads.
fn tex2d(ti: u32, u: f32, v: f32) -> vec4<f32> {
  if (ti == 0xffffffffu) { return vec4<f32>(0.0); }
  let t = texinfo[ti];
  let x = u * f32(t.w) - 0.5;
  let y = v * f32(t.h) - 0.5;
  let fx = floor(x); let fy = floor(y);
  let ax = x - fx; let ay = y - fy;
  let x0 = i32(fx); let y0 = i32(fy);
  let a = mix(texel(t, x0, y0), texel(t, x0 + 1, y0), ax);
  let b = mix(texel(t, x0, y0 + 1), texel(t, x0 + 1, y0 + 1), ax);
  return mix(a, b, ay);
}

fn opaque(x: u32) -> u32 { return x; }

fn vpos(i: u32) -> vec3<f32> { return vec3<f32>(pos[3u * i], pos[3u * i + 1u], pos[3u * i + 2u]); }

struct Cand { t: f32, beta: f32, gamma: f32, ok: bool, fnrm: vec3<f32> }

// SceniX `intersect` (scenixrt8 intersect.cu), same operation order as its PTX.
fn intersect_tri(tri: vec4<u32>, o: vec3<f32>, d: vec3<f32>, tmin: f32, tmax: f32) -> Cand {
  var c: Cand; c.ok = false;
  let p0 = vpos(tri.x); let p1 = vpos(tri.y); let p2 = vpos(tri.z);
  let f10 = p0.z - p2.z; let f11 = p1.x - p0.x; let f12 = p1.z - p0.z; let f13 = p0.x - p2.x;
  let f18 = p0.y - o.y; let f19 = p0.y - p2.y; let f20 = p1.y - p0.y; let f21 = p0.x - o.x; let f22 = p0.z - o.z;
  let f27 = f12 * f13 - f10 * f11;
  let f29 = f20 * f10 - f12 * f19;
  let f31 = f11 * f19 - f13 * f20;
  let f36 = f29 * f21 + f18 * f27;
  let f37 = f29 * d.x + f27 * d.y;
  let f38 = f31 * f22 + f36;
  let f39 = f31 * d.z + f37;
  let f40 = 1.0 / f39;
  let t = f38 * f40;
  if (!(tmax > t && tmin < t)) { return c; }
  let f48 = f21 * d.y - f18 * d.x;
  let f50 = f22 * d.x - f21 * d.z;
  let f52 = f18 * d.z - f22 * d.y;
  let f55 = f10 * f48 + (f13 * f52 + f19 * f50);
  let beta = f55 * f40;
  if (!(beta >= 0.0)) { return c; }
  let f60 = f12 * f48 + (f11 * f52 + f20 * f50);
  let gamma = f60 * f40;
  if (!(f39 * f39 >= f39 * (f55 + f60))) { return c; }
  if (!(gamma >= 0.0)) { return c; }
  c.ok = true; c.t = t; c.beta = beta; c.gamma = gamma; c.fnrm = vec3<f32>(-f29, -f27, -f31);
  return c;
}

fn interp(i0: u32, i1: u32, i2: u32, k: u32, alpha: f32, beta: f32, gamma: f32) -> f32 {
  let a0 = vattr[10u * i0 + k]; let a1 = vattr[10u * i1 + k]; let a2 = vattr[10u * i2 + k];
  return a2 * gamma + (a0 * alpha + a1 * beta);
}

// Writes the attributes of a candidate into the hit record (normal, faceNormal, tangent,
// texcoord0, texcoord1 as float4 each).
fn set_hit(tri: vec4<u32>, c: Cand) {
  let alpha = 1.0 - c.beta - c.gamma;
  h_t = c.t;
  h_attr[4] = bitcast<u32>(c.fnrm.x); h_attr[5] = bitcast<u32>(c.fnrm.y); h_attr[6] = bitcast<u32>(c.fnrm.z); h_attr[7] = 0u;
  for (var k = 0u; k < 3u; k++) { h_attr[k] = bitcast<u32>(interp(tri.x, tri.y, tri.z, k, alpha, c.beta, c.gamma)); }
  h_attr[3] = 0u;
  for (var k = 0u; k < 3u; k++) { h_attr[8u + k] = bitcast<u32>(interp(tri.x, tri.y, tri.z, 3u + k, alpha, c.beta, c.gamma)); }
  h_attr[11] = 0u;
  for (var k = 0u; k < 2u; k++) { h_attr[12u + k] = bitcast<u32>(interp(tri.x, tri.y, tri.z, 6u + k, alpha, c.beta, c.gamma)); }
  h_attr[14] = 0u; h_attr[15] = 0u;
  for (var k = 0u; k < 2u; k++) { h_attr[16u + k] = bitcast<u32>(interp(tri.x, tri.y, tri.z, 8u + k, alpha, c.beta, c.gamma)); }
  h_attr[18] = 0u; h_attr[19] = 0u;
}

fn set_ray(o: vec3<f32>, d: vec3<f32>, rt: u32, tmin: f32, tmax: f32) {
  h_ray[0] = bitcast<u32>(o.x); h_ray[1] = bitcast<u32>(o.y); h_ray[2] = bitcast<u32>(o.z);
  h_ray[3] = bitcast<u32>(d.x); h_ray[4] = bitcast<u32>(d.y); h_ray[5] = bitcast<u32>(d.z);
  h_ray[6] = rt; h_ray[7] = bitcast<u32>(tmin); h_ray[8] = bitcast<u32>(tmax);
}

fn mat_base(tri: vec4<u32>) -> u32 { return tri.w * MAT_STRIDEu; }
fn mat_prog(mb: u32) -> u32 { return matp[mb + PROGRAM_SLOTu]; }

fn box_hit(n: Node, o: vec3<f32>, inv: vec3<f32>, tmax: f32) -> f32 {
  let t0 = (n.lo - o) * inv; let t1 = (n.hi - o) * inv;
  let tn = max(max(min(t0.x, t1.x), min(t0.y, t1.y)), min(t0.z, t1.z));
  let tf = min(min(max(t0.x, t1.x), max(t0.y, t1.y)), max(t0.z, t1.z));
  if (tf >= max(tn, 0.0) && tn < tmax) { return max(tn, 0.0); }
  return 1e30;
}
"#;

/// Traversal template; `RT`, `PLW` and `DEPTH` are substituted per ray type.
const TRAVERSE: &str = r#"
fn trace_NAME(o: vec3<f32>, d: vec3<f32>, tmin: f32, tmax_in: f32, pl_in: array<u32, PLW>) -> array<u32, PLW> {
  var pl = pl_in;
  set_ray(o, d, RTu, tmin, tmax_in);
  let ray_save = h_ray;
  let inv = 1.0 / d;
  var tmax = tmax_in;
  var best = 0xffffffffu;
  var bc: Cand;
  var stack: array<u32, 64>;
  var sp = 0u;
  var node = 0u;
  var terminated = false;
  loop {
    let n = nodes[node];
    if (n.n > 0u) {
      for (var i = n.a; i < n.a + n.n; i++) {
        let tri = tris[i];
        var c = intersect_tri(tri, o, d, tmin, tmax);
        if (!c.ok) { continue; }
        let mb = mat_base(tri);
        ANYHIT
        tmax = c.t; best = i; bc = c;
      }
      if (terminated) { break; }
      if (sp == 0u) { break; }
      sp--; node = stack[sp];
    } else {
      let l = n.a; let r = n.a + 1u;
      let tl = box_hit(nodes[l], o, inv, tmax);
      let tr = box_hit(nodes[r], o, inv, tmax);
      if (tl < 1e30 && tr < 1e30) {
        if (tl <= tr) { node = l; stack[sp] = r; } else { node = r; stack[sp] = l; }
        sp = min(sp + 1u, 63u);
      } else if (tl < 1e30) { node = l; }
      else if (tr < 1e30) { node = r; }
      else { if (sp == 0u) { break; } sp--; node = stack[sp]; }
    }
  }
  h_ray = ray_save;
  h_ray[8] = bitcast<u32>(tmax);
  CLOSEST
  return pl;
}
"#;

pub fn build(src: &Sources) -> Result<String, Error> {
    let (const_base, _) = src.constants();
    let mut body = String::new();
    let program_slot = ptx::slot(ptx::MAT, "__program").unwrap();
    let techs: Vec<ptx::Technique> = src
        .materials
        .iter()
        .map(|m| ptx::technique(&m.technique, m))
        .collect();
    let rg = ptx::technique(&src.raygen.technique, &src.raygen);
    let (mut loc_words, mut saved_words) = (1usize, 1usize);

    // Translated programs.
    for (pi, (m, t)) in src.materials.iter().zip(&techs).enumerate() {
        let prefix = PROGRAMS[pi];
        let emit = |entry: &str,
                    kind: Kind,
                    ray_type: usize,
                    out: &mut String|
         -> Result<(usize, usize), Error> {
            Gen {
                module: m,
                prefix,
                entry,
                kind,
                ray_type,
                depth: 0,
                const_base: &const_base,
            }
            .emit(out)
            .map_err(|e| format!("{prefix} {entry}: {e}").into())
        };
        if let Some(e) = &t.closest[0] {
            emit(e, Kind::Closest, 0, &mut body)?;
        }
        for rt in 0..3 {
            if let Some(e) = &t.any[rt] {
                emit(e, Kind::AnyHit, rt, &mut body)?;
            }
        }
        if let Some(e) = &t.closest[2] {
            let (l, s) = emit(e, Kind::Closest, 2, &mut body)?;
            loc_words = loc_words.max(l);
            saved_words = saved_words.max(s);
        }
    }
    for (i, e) in rg.raygen.iter().enumerate() {
        if i < 2 {
            Gen {
                module: &src.raygen,
                prefix: "rg",
                entry: e,
                kind: Kind::RayGen,
                ray_type: 0,
                depth: 0,
                const_base: &const_base,
            }
            .emit(&mut body)?;
        }
    }
    for rt in [0usize, 2] {
        if let Some(e) = &rg.miss[rt] {
            Gen {
                module: &src.raygen,
                prefix: "rg",
                entry: e,
                kind: Kind::Miss,
                ray_type: rt,
                depth: 0,
                const_base: &const_base,
            }
            .emit(&mut body)?;
        }
    }

    let mut out = String::new();
    out.push_str(
        &RUNTIME
            .replace("MAT_STRIDE", &ptx::MAT_STRIDE.to_string())
            .replace("PROGRAM_SLOT", &program_slot.to_string()),
    );
    writeln!(
        out,
        "struct Frame {{ pc: u32, prog: u32, mb: u32, req_local: u32, pl: array<u32, 5>, ray: array<u32, 9>, attr: array<u32, 20>, t: f32, req: array<f32, 8>, loc: array<u32, {loc_words}>, saved: array<u32, {saved_words}> }}\n"
    )?;
    out.push_str(&body);

    // Dispatchers.
    for rt in 0..3 {
        let w = PAYLOAD_WORDS[rt];
        writeln!(
            out,
            "fn has_ah_r{rt}(prog: u32) -> bool {{\n  switch prog {{"
        )?;
        for (pi, t) in techs.iter().enumerate() {
            if t.any[rt].is_some() {
                writeln!(out, "    case {pi}u: {{ return true; }}")?;
            }
        }
        writeln!(out, "    default: {{ return false; }}\n  }}\n}}\n")?;
        writeln!(
            out,
            "fn ah_r{rt}(prog: u32, pl: array<u32, {w}>, mb: u32) -> AH{w} {{\n  switch prog {{"
        )?;
        for (pi, t) in techs.iter().enumerate() {
            if let Some(e) = &t.any[rt] {
                writeln!(
                    out,
                    "    case {pi}u: {{ return {}(pl, mb); }}",
                    ptx::fn_name(PROGRAMS[pi], e, Kind::AnyHit, 0)
                )?;
            }
        }
        writeln!(out, "    default: {{ return AH{w}(pl, 0u); }}\n  }}\n}}\n")?;
    }
    writeln!(
        out,
        "fn ch_r0(prog: u32, pl: array<u32, 14>, mb: u32) -> array<u32, 14> {{\n  switch prog {{"
    )?;
    for (pi, t) in techs.iter().enumerate() {
        if let Some(e) = &t.closest[0] {
            writeln!(
                out,
                "    case {pi}u: {{ return {}(pl, mb); }}",
                ptx::fn_name(PROGRAMS[pi], e, Kind::Closest, 0)
            )?;
        }
    }
    writeln!(out, "    default: {{ return pl; }}\n  }}\n}}\n")?;
    writeln!(
        out,
        "fn step_r2(fr: ptr<function, Frame>) -> u32 {{\n  switch (*fr).prog {{"
    )?;
    for (pi, t) in techs.iter().enumerate() {
        if let Some(e) = &t.closest[2] {
            writeln!(
                out,
                "    case {pi}u: {{ return {}(fr); }}",
                ptx::fn_name(PROGRAMS[pi], e, Kind::Closest, 0)
            )?;
        }
    }
    writeln!(out, "    default: {{ return 0u; }}\n  }}\n}}\n")?;

    // Traversals.
    let any_call = |rt: usize| -> String {
        format!(
            "if (has_ah_r{rt}(mat_prog(mb))) {{ set_hit(tri, c); let ah = ah_r{rt}(mat_prog(mb), pl, mb); pl = ah.pl; h_ray = ray_save; \
             if (ah.code == 1u) {{ continue; }} if (ah.code == 2u) {{ terminated = true; tmax = c.t; best = i; bc = c; break; }} }}"
        )
    };
    let miss = |rt: usize| -> String {
        match &rg.miss[rt] {
            Some(e) => format!("{}(pl, 0u)", ptx::fn_name("rg", e, Kind::Miss, 0)),
            None => "pl".into(),
        }
    };
    let closest0 = format!(
        "if (best == 0xffffffffu) {{ return {}; }}\n  let tri = tris[best]; set_hit(tri, bc); h_ray = ray_save; h_ray[8] = bitcast<u32>(tmax);\n  let mb = mat_base(tri);\n  pl = ch_r0(mat_prog(mb), pl, mb);",
        miss(0)
    );
    out.push_str(
        &TRAVERSE
            .replace("NAME", "r0")
            .replace("HITOUT", "")
            .replace("PLW", "14")
            .replace("RT", "0")
            .replace("ANYHIT", &any_call(0))
            .replace("CLOSEST", &closest0),
    );
    out.push_str(
        &TRAVERSE
            .replace("NAME", "r1")
            .replace("PLW", "4")
            .replace("RT", "1")
            .replace("ANYHIT", &any_call(1))
            .replace("CLOSEST", ""),
    );
    // Whitted rays: traversal reports the hit; trace_r2 drives the closest-hit coroutines.
    let closest2 = "hit_best = best; if (best != 0xffffffffu) { let tri = tris[best]; set_hit(tri, bc); h_ray = ray_save; h_ray[8] = bitcast<u32>(tmax); }";
    out.push_str(
        &TRAVERSE
            .replace("NAME", "r2_find")
            .replace("PLW", "5")
            .replace("RT", "2")
            .replace("ANYHIT", &any_call(2))
            .replace("CLOSEST", closest2),
    );
    writeln!(
        out,
        r#"var<private> hit_best: u32;
const FRAMES = {frames}u;
// OptiX recursion for ray type 2: each closest-hit program runs as a coroutine that suspends at
// its own rtTrace calls; frames hold the suspended invocations.
fn trace_r2(o: vec3<f32>, d: vec3<f32>, tmin: f32, tmax: f32, pl_in: array<u32, 5>) -> array<u32, 5> {{
  var stack: array<Frame, FRAMES>;
  var sp = 0u;
  var ro = o; var rd = d; var rtmin = tmin; var rtmax = tmax; var rpl = pl_in;
  var result: array<u32, 5>;
  loop {{
    // Perform the pending trace request.
    let pl_after = trace_r2_find(ro, rd, rtmin, rtmax, rpl);
    var deliver = false;
    if (hit_best == 0xffffffffu || sp >= FRAMES) {{
      result = {miss2};
      deliver = true;
    }} else {{
      let tri = tris[hit_best];
      let mb = mat_base(tri);
      stack[sp].pc = 0u; stack[sp].prog = mat_prog(mb); stack[sp].mb = mb;
      stack[sp].pl = pl_after; stack[sp].ray = h_ray; stack[sp].attr = h_attr; stack[sp].t = h_t;
      sp++;
    }}
    loop {{
      if (deliver) {{
        if (sp == 0u) {{ return result; }}
        let lo = stack[sp - 1u].req_local;
        for (var k = 0u; k < 5u; k++) {{ stack[sp - 1u].loc[lo + k] = result[k]; }}
        deliver = false;
      }}
      let code = step_r2(&stack[sp - 1u]);
      if (code == 1u) {{
        let q = stack[sp - 1u].req;
        ro = vec3<f32>(q[0], q[1], q[2]); rd = vec3<f32>(q[3], q[4], q[5]); rtmin = q[6]; rtmax = q[7];
        let lo = stack[sp - 1u].req_local;
        for (var k = 0u; k < 5u; k++) {{ rpl[k] = stack[sp - 1u].loc[lo + k]; }}
        break;
      }}
      result = stack[sp - 1u].pl;
      sp--;
      deliver = true;
    }}
  }}
  return result;
}}
"#,
        frames = WHITTED_DEPTH,
        miss2 = miss(2).replace("(pl,", "(pl_after,")
    )?;

    // Entry points.
    let mc = ptx::fn_name("rg", &rg.raygen[0], Kind::RayGen, 0);
    let wh = ptx::fn_name("rg", &rg.raygen[1], Kind::RayGen, 0);
    let lw = ptx::slot(ptx::CTX, "__launch_w").unwrap();
    for (name, f) in [("main_montecarlo", mc), ("main_whitted", wh)] {
        writeln!(
            out,
            "@compute @workgroup_size(8, 8)\nfn {name}(@builtin(global_invocation_id) gid: vec3<u32>) {{\n  let w = ctx[{lw}]; let h = ctx[{}];\n  if (gid.x >= w || gid.y >= h) {{ return; }}\n  deposit[gid.y * w + gid.x] = {f}(gid.xy);\n}}\n",
            lw + 1
        )?;
    }
    Ok(out)
}
