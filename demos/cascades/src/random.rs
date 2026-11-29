//! The random scene generators, from the disassembly: geometry (0x403bc0 with
//! 0x4780a0), textures (0x425010), lights (0x4239e0), and the background and
//! rock noise transforms (0x426b50, 0x407e90). x87 arithmetic is done in
//! double precision and rounded to float where the original stores a float.
use crate::args::Args;
use crate::field::Field;
use crate::preset::Xform;
use crate::rng::Rand;

fn f(x: f64) -> f32 {
    x as f32
}

fn unit(r: &mut Rand) -> f32 {
    r.unit() as f32
}

/// 0x403bc0: new rock parameters and the octave and prewarp transforms.
pub fn geometry(grid: u32, r: &mut Rand) -> (Field, [Xform; 4], [Xform; 4]) {
    let field = Field::random(grid, r);
    let mut octave: [Xform; 4] = Default::default();
    for (i, o) in octave.iter_mut().enumerate() {
        let a = 0xc4 + 12 * i;
        let s = 0x88 + 12 * i;
        o.rotation = [field.at(a), field.at(a + 4), field.at(a + 8)];
        o.scale = [field.at(s), field.at(s + 4), field.at(s + 8)];
        let (x, y, z) = (r.unit(), r.unit(), r.unit());
        o.translation = [f(x * 10.0 - 5.0), f(y * 10.0 - 5.0), f(z * 10.0 - 5.0)];
    }
    let mut prewarp: [Xform; 4] = Default::default();
    for p in &mut prewarp {
        let (x, y, z) = (r.unit(), r.unit(), r.unit());
        p.rotation = [
            f(x * 6.28000020980835),
            f(y * 6.28000020980835),
            f(z * 6.28000020980835),
        ];
        let (x, y, z) = (r.unit(), r.unit(), r.unit());
        p.translation = [f(x * 10.0 - 5.0), f(y * 10.0 - 5.0), f(z * 10.0 - 5.0)];
        let a = r.unit();
        let b = r.unit();
        let k = f((b * 0.4000000059604645 + a * 0.4000000059604645 + 0.6000000238418579) * 0.25);
        let mut sc = [0f32; 3];
        for v in &mut sc {
            let (x, y, z) = (r.unit(), r.unit(), r.unit());
            *v = f(z * y * x * 2.0 + 0.8999999761581421);
        }
        p.scale = sc.map(|v| f(f64::from(v) / f64::from(k)));
    }
    (field, octave, prewarp)
}

/// 0x424fb0: an index drawn from cumulative probabilities.
pub fn pick(table: &[f32], n: i32, r: &mut Rand) -> i32 {
    let x = r.unit();
    let mut c = n - 2;
    while c >= 0 {
        if f64::from(table[c as usize]) < x {
            return c + 1;
        }
        c -= 1;
    }
    0
}

/// 0x425010: three lichens for a motif (random if None) and their planar
/// scales.
pub fn textures(
    args: &Args,
    old_first: i32,
    motif: Option<i32>,
    r: &mut Rand,
) -> ([i32; 3], [f32; 3]) {
    let motif = motif.unwrap_or_else(|| pick(&args.motif, 5, r));
    let mut lichen = [0i32; 3];
    for l in &mut lichen {
        let k = if motif < 0 {
            old_first % args.lichens
        } else {
            pick(&args.motif_tex[motif as usize], args.lichens, r)
        };
        *l = k + 1;
    }
    let mut planar = [1f32; 3];
    for (i, p) in planar.iter_mut().enumerate() {
        let x = |r: &mut Rand| unit(r);
        // pow(r, e) * a + b, then (p * 0.5 + 0.5); or (r * a + b) * c.
        let powed = |r: &mut Rand, e: f64, a: f64, b: f64, p: f32| -> f32 {
            let u = x(r);
            let pw = f64::from(u).powf(e) as f32;
            let v = f((f64::from(pw) * a + b) * f64::from(p));
            f(f64::from(v) * 0.5 + 0.5)
        };
        let lin = |r: &mut Rand, a: f64, b: f64, c: f64, p: f32| -> f32 {
            let u = r.unit();
            f((u * a + b) * c * f64::from(p))
        };
        *p = match lichen[i] {
            1 | 2 | 4 | 6 => powed(r, 1.0, 0.0, 1.0, *p),
            3 => lin(
                r,
                0.4000000059604645,
                0.6000000238418579,
                1.2000000476837158,
                *p,
            ),
            5 => lin(
                r,
                0.6000000238418579,
                0.4000000059604645,
                1.2000000476837158,
                *p,
            ),
            7 => powed(r, 1.0, 0.20000000298023224, 1.0, *p),
            8 => lin(
                r,
                0.30000001192092896,
                0.699999988079071,
                1.100000023841858,
                *p,
            ),
            9 => powed(r, 1.5, 1.0, 1.5, *p),
            10 => powed(r, 1.0, 0.5, 1.0, *p),
            11 => lin(
                r,
                0.550000011920929,
                0.3499999940395355,
                1.399999976158142,
                *p,
            ),
            12 | 16 | 18 => powed(r, 1.0, 0.4000000059604645, 1.0, *p),
            13 => powed(r, 1.5, 0.4000000059604645, 1.0, *p),
            14 => lin(r, 0.4000000059604645, 0.6000000238418579, 1.0, *p),
            15 => powed(r, 1.0, 2.0999999046325684, 0.800000011920929, *p),
            17 => powed(r, 1.0, 1.0, 1.0, *p),
            19 => lin(r, 0.30000001192092896, 0.699999988079071, 1.0, *p),
            20 | 22 => {
                let c = if lichen[i] == 22 {
                    1.399999976158142
                } else {
                    1.0
                };
                lin(r, 0.4000000059604645, 0.4000000059604645, c, *p)
            }
            21 => lin(r, 0.20000000298023224, 0.5, 1.0, *p),
            _ => *p,
        };
    }
    (lichen, planar)
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    f(f64::from(a[2]) * f64::from(b[2])
        + f64::from(a[1]) * f64::from(b[1])
        + f64::from(a[0]) * f64::from(b[0]))
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let len = f(f64::from(dot(v, v)).sqrt());
    let inv = f(1.0 / f64::from(len));
    v.map(|c| c * inv)
}

/// 0x4239e0: three coloured lights. `vivid` is the argument the 'l' key passes.
pub fn lights(vivid: bool, r: &mut Rand) -> ([[f32; 4]; 3], [[f32; 3]; 3]) {
    let mut col = [[0f32; 4]; 3];
    let mut dir = [[0f32; 3]; 3];
    for i in 0..3 {
        for k in 0..3 {
            let u = unit(r);
            let p = f64::from(u).powf(f64::from(0.6f32)) as f32;
            col[i][k] = f(f64::from(p) * 1.4199999570846558 + 0.0);
        }
        let lum = f(f64::from(col[i][0]) * 0.3400000035762787
            + f64::from(col[i][1]) * 0.3700000047683716
            + f64::from(col[i][2]) * 0.28999999165534973);
        let e = if vivid { 0.8f32 } else { 0.5 };
        let a = r.unit();
        let b = r.unit();
        let m = f((b + a) * 0.5);
        let mix = f64::from(m).powf(f64::from(e)) as f32;
        for k in 0..3 {
            col[i][k] =
                f((1.0 - f64::from(mix)) * f64::from(col[i][k]) + f64::from(lum) * f64::from(mix));
        }
        if i == 2 {
            for k in 0..3 {
                col[i][k] = f(f64::from(col[i][k]) * 0.5);
            }
        }
        let x = f(r.unit() * 2.0 - 1.0);
        let y = f((r.unit() * 2.0 - 1.0) * 0.699999988079071 + 0.30000001192092896);
        let z = f(r.unit() * 2.0 - 1.0);
        let mut d = [x, y, z];
        if i == 1 {
            let n = normalize(d);
            d = [n[0] + -dir[0][0], n[1] + -dir[0][1], n[2] + -dir[0][2]];
        }
        dir[i] = normalize(d);
    }
    let half = normalize([
        dir[0][0] + dir[1][0],
        dir[0][1] + dir[1][1],
        dir[0][2] + dir[1][2],
    ]);
    let mut most = 0f32;
    for v in [half, dir[0], dir[1]] {
        let a2 = dot(v, dir[2]).max(0.0);
        let a1 = dot(v, dir[1]).max(0.0);
        let a0 = dot(v, dir[0]).max(0.0);
        let s: [f32; 3] =
            std::array::from_fn(|k| col[2][k] * a2 + (col[1][k] * a1 + col[0][k] * a0));
        let m = s[0].max(s[1]).max(s[2]);
        most = most.max(m);
    }
    if most > 1.2 {
        let k = f(f64::from(1.2f32) / f64::from(most) * 0.8999999761581421 + 0.10000000149011612);
        for c in col.iter_mut().take(2) {
            *c = [c[0] * k, c[1] * k, c[2] * k, 0.0];
        }
    }
    let k = f(r.unit() * 0.25 + 0.699999988079071);
    for c in col.iter_mut().take(2) {
        for v in c.iter_mut().take(3) {
            *v *= k;
        }
    }
    (col, dir)
}

/// The rock's noise translations (0x407e90) and the background's rotations
/// and translations (0x426b50).
pub fn blob_translations(r: &mut Rand) -> [[f32; 3]; 3] {
    std::array::from_fn(|_| {
        let (x, y, z) = (unit(r), unit(r), unit(r));
        [x, y, z]
    })
}

pub fn bkg_xforms(r: &mut Rand) -> ([[f32; 3]; 3], [[f32; 3]; 3]) {
    let mut rot = [[0f32; 3]; 3];
    let mut trans = [[0f32; 3]; 3];
    for i in 0..3 {
        let (x, y, z) = (r.unit(), r.unit(), r.unit());
        rot[i] = [
            f(x * 6.28000020980835),
            f(y * 6.28000020980835),
            f(z * 6.28000020980835),
        ];
        let (x, y, z) = (r.unit(), r.unit(), r.unit());
        trans[i] = [f(x * 10.0 - 5.0), f(y * 10.0 - 5.0), f(z * 10.0 - 5.0)];
    }
    (rot, trans)
}
