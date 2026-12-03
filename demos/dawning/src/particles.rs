//! The particle systems (`.rps`, PS_RTSystem): the entity's spark trail, the smoke of the
//! waterfall and of the crash, the rockfall, the water from the drainpipes.
//!
//! A file is a Configuration holding a System of pairs, each a Particle (how one looks and
//! falls) with its ParticleEmitter (when, where and how fast they come). Addresses are
//! `dawning.exe`'s; `[I]` marks what was inferred.

use std::collections::HashMap;

use crate::Error;
use crate::image::Image;
use crate::prism::{M3, mul};

const DEG: f32 = 0.017_453_292;

/// The C runtime's `rand`, which the program draws every chance from.
#[derive(Clone)]
pub struct Rand(u32);

impl Rand {
    fn next(&mut self) -> i32 {
        self.0 = self.0.wrapping_mul(214_013).wrapping_add(2_531_011);
        ((self.0 >> 16) & 0x7fff) as i32
    }
    /// 0 to 1 (`0x44d92c`).
    fn unit(&mut self) -> f32 {
        self.next() as f32 * 3.051_851e-5
    }
    /// -1 to 1 (`0x44d928`).
    fn signed(&mut self) -> f32 {
        self.next() as f32 * 6.103_888e-5 - 1.0
    }
    /// A direction, every one as likely (`0x427580`).
    fn direction(&mut self) -> [f32; 3] {
        loop {
            let v = [self.signed(), self.signed(), self.signed()];
            let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            if l != 0.0 {
                return v.map(|c| c / l);
            }
        }
    }
}

/// The file's stream: every number is behind a byte that says what it is.
struct Rd<'a> {
    d: &'a [u8],
    p: usize,
}

impl Rd<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], Error> {
        let s = self
            .d
            .get(self.p..self.p + n)
            .ok_or("particle file ends early")?;
        self.p += n;
        Ok(s)
    }
    fn int(&mut self) -> Result<i32, Error> {
        match self.take(1)?[0] {
            1..=3 => Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap())),
            t => Err(format!("particle file: tag {t} where a number should be").into()),
        }
    }
    fn float(&mut self) -> Result<f32, Error> {
        match self.take(1)?[0] {
            9 => Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap())),
            t => Err(format!("particle file: tag {t} where a float should be").into()),
        }
    }
    fn floats<const N: usize>(&mut self) -> Result<[f32; N], Error> {
        let mut out = [0.0; N];
        for v in &mut out {
            *v = self.float()?;
        }
        Ok(out)
    }
    fn string(&mut self) -> Result<String, Error> {
        if self.take(1)?[0] != 0xd {
            return Err("particle file: no name where one should be".into());
        }
        let n = self.int()?.max(0) as usize;
        Ok(self.take(n)?.iter().map(|&c| c as char).collect())
    }
    fn head(&mut self, magic: i32, version: i32, what: &str) -> Result<(), Error> {
        if (self.int()?, self.int()?) != (magic, version) {
            return Err(format!("particle file: not a {what}").into());
        }
        Ok(())
    }
    /// An image as its file (`0x42d080`): the name, the length, the bytes. A picture met
    /// before comes as its name alone.
    fn image(&mut self) -> Result<(String, Option<Image>), Error> {
        let name = self.string()?;
        let n = self.int()?.max(0) as usize;
        if n == 0 {
            return Ok((name, None));
        }
        let d = self.take(n)?;
        let image = crate::image::read(&name, d)?;
        Ok((name, Some(image)))
    }
}

/// PS_Graph (`0x42aed0`): `dims` values at each of `n` samples over 0 to 1.
#[derive(Clone, Debug)]
pub struct Graph {
    n: usize,
    /// By dimension, n + 1 values: the last one once more.
    values: Vec<Vec<f32>>,
}

impl Graph {
    fn read(r: &mut Rd) -> Result<Self, Error> {
        r.head(0x71, 3, "graph")?;
        let (dims, n) = (r.int()?.max(0) as usize, r.int()?.max(1) as usize);
        let mut values = vec![vec![0.0; n + 1]; dims];
        for i in 0..n {
            for v in values.iter_mut() {
                v[i] = r.float()?;
            }
        }
        for v in &mut values {
            v[n] = v[n - 1];
        }
        Ok(Self { n, values })
    }

    /// `0x42b1d0`: between the two samples around `t`.
    fn at(&self, t: f32, dim: usize) -> f32 {
        let Some(v) = self.values.get(dim) else {
            return 0.0;
        };
        let n = self.n as f32;
        let i = (t * n).floor();
        let f = (t - i / n) * n;
        let i = (i.max(0.0) as usize).min(self.n);
        f * v[(i + 1).min(self.n)] + (1.0 - f) * v[i]
    }

    /// `0x42b3f0`: the graph holds a least and a most; somewhere between them.
    fn between(&self, t: f32, rand: &mut Rand) -> f32 {
        let (a, b) = (self.at(t, 0), self.at(t, 1));
        (b - a) * rand.unit() + a
    }

    /// `0x42b250`: the area under one dimension from `t0` to `t1`. The whole samples in
    /// between are taken one too early, as the program takes them.
    fn area(&self, t0: f32, t1: f32, dim: usize) -> f32 {
        let Some(v) = self.values.get(dim) else {
            return 0.0;
        };
        let n = self.n as f32;
        let at = |i: usize| v[i.min(self.n)];
        let split = |t: f32| {
            let i = (t * n).floor();
            ((i.max(0.0) as usize).min(self.n), (t - i / n) * n)
        };
        let ((i0, f0), (i1, f1)) = (split(t0), split(t1));
        if i0 == i1 {
            let f = (f1 + f0) * 0.5;
            return (f * at(i0 + 1) + (1.0 - f) * at(i0)) * (t1 - t0);
        }
        let f = (f0 + 1.0) * 0.5;
        let mut sum = (f * at(i0 + 1) + (1.0 - f) * at(i0)) / n * (1.0 - f0);
        for i in i0..i1.saturating_sub(1) {
            sum += (at(i + 1) + at(i)) / n * 0.5;
        }
        sum + (f1 * 0.5 * at(i1 + 1) + (1.0 - f1 * 0.5) * at(i1)) / n * f1
    }

    /// `0x42b430`.
    fn area_between(&self, t0: f32, t1: f32, rand: &mut Rand) -> f32 {
        let (a, b) = (self.area(t0, t1, 0), self.area(t0, t1, 1));
        (b - a) * rand.unit() + a
    }
}

/// PS_Element (`0x42b4b0`): how a particle falls and slows.
#[derive(Clone, Debug)]
struct Element {
    gravity: f32,
    /// Drag by speed: 0 not at all, 1 in proportion, 2 by its square.
    drag_speed: i32,
    /// Drag by size: 1 in proportion, 2 by its square. [I: the particle's field +4 is
    /// taken for its size.]
    drag_size: i32,
    drag: f32,
}

impl Element {
    fn read(r: &mut Rd) -> Result<Self, Error> {
        r.head(0x20, 3, "particle element")?;
        Ok(Self {
            gravity: r.float()?,
            drag_speed: r.int()?,
            drag_size: r.int()?,
            drag: r.float()?,
        })
    }
}

/// How the pictures are laid over the frame (`0x42c140`'s three materials).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A colour picture and one for its alpha.
    Alpha,
    Added,
    Multiplied,
}

/// PS_Particle (`0x42c7d0`).
#[derive(Clone, Debug)]
struct Look {
    element: Element,
    /// 0: the pictures run at `rate` a second, round and round; 1: once over the life.
    frame_mode: i32,
    rate: f32,
    /// Start each particle at a picture of its own.
    random_start: bool,
    /// The turn it starts at, in degrees, somewhere between the two.
    turn: [f32; 2],
    size: Graph,
    spin: Graph,
    /// Sets of pictures (a particle keeps to one), as indices into the system's images.
    sets: Vec<Vec<usize>>,
}

/// PS_ParticleEmitter over PS_Emitter (`0x42d170`, `0x42b850`).
#[derive(Clone, Debug)]
struct Source {
    rate: Graph,
    speed: Graph,
    life: Graph,
    velocity: [f32; 3],
    velocity_spread: [f32; 3],
    position: [f32; 3],
    /// Seconds it runs, give or take.
    duration: [f32; 2],
    /// Particles appear this far from the position: within the first, or between both.
    radius: [f32; 2],
    size: Graph,
    spin: Graph,
    light: Option<Glow>,
}

/// The point light of an emitter: its colour (three values, 0 to 255) and how far it
/// reaches over the emitter's time, and its brightness.
#[derive(Clone, Debug)]
struct Glow {
    color: Graph,
    reach: Graph,
    brightness: f32,
}

/// An emitter's light as it is now, in the world.
pub struct Lit {
    pub position: [f32; 3],
    pub color: [f32; 3],
    pub reach: f32,
    pub brightness: f32,
}

/// A file.
#[derive(Clone, Debug)]
pub struct Definition {
    /// How many particles there can be at once.
    pool: usize,
    /// Particles stay in the system's own frame; otherwise they are let go into the world
    /// where they appear (configuration +0x18).
    attached: bool,
    /// With every particle in use: 0 none appears, 1 the oldest goes, 2 any one goes.
    when_full: i32,
    pairs: Vec<(Look, Source)>,
    pub images: Vec<Image>,
    /// The kind of each image.
    pub kinds: Vec<Kind>,
}

impl Definition {
    /// `known` keeps every picture by its name: the program shares them between files
    /// (`0x42dab0`).
    pub fn read(d: &[u8], known: &mut HashMap<String, Image>) -> Result<Self, Error> {
        let mut r = Rd { d, p: 0 };
        r.head(0x60, 3, "particle system")?;
        let pool = r.int()?.max(0) as usize;
        r.float()?;
        r.int()?;
        r.float()?;
        r.int()?;
        let attached = r.int()? != 0;
        let when_full = r.int()?;
        r.head(0x31, 1, "particle system")?;
        Element::read(&mut r)?;
        let mut images = Vec::new();
        let mut kinds = Vec::new();
        let mut pairs = Vec::new();
        for _ in 0..r.int()? {
            r.head(0x30, 3, "particle")?;
            let element = Element::read(&mut r)?;
            let frame_mode = r.int()?;
            let rate = r.float()?;
            let random_start = r.int()? != 0;
            r.int()?;
            let turn = r.floats()?;
            let (size, spin) = (Graph::read(&mut r)?, Graph::read(&mut r)?);
            let per = r.int()?.max(0);
            let kind = match r.int()? {
                0 => Kind::Alpha,
                1 => Kind::Added,
                _ => Kind::Multiplied,
            };
            let mut sets = Vec::new();
            for _ in 0..r.int()? {
                let mut set = Vec::new();
                for _ in 0..r.int()?.max(0) * per {
                    let (name, image) = r.image()?;
                    let alpha = if kind == Kind::Alpha {
                        r.image()?.1
                    } else {
                        None
                    };
                    if let Some(image) = image {
                        known.entry(name.clone()).or_insert(match alpha {
                            Some(alpha) => image.with_alpha(&alpha),
                            None => image,
                        });
                    }
                    let image = known
                        .get(&name)
                        .ok_or_else(|| format!("particle file: no picture {name}"))?;
                    set.push(images.len());
                    images.push(image.clone());
                    kinds.push(kind);
                }
                sets.push(set);
            }
            let look = Look {
                element,
                frame_mode,
                rate,
                random_start,
                turn,
                size,
                spin,
                sets,
            };
            r.head(0x40, 1, "particle emitter")?;
            r.head(0x21, 2, "emitter")?;
            let (rate, speed, life) = (
                Graph::read(&mut r)?,
                Graph::read(&mut r)?,
                Graph::read(&mut r)?,
            );
            let velocity = r.floats()?;
            let velocity_spread = r.floats()?;
            let position = r.floats()?;
            r.float()?;
            let duration = r.floats()?;
            r.float()?;
            r.int()?;
            r.int()?;
            r.floats::<6>()?;
            let radius = r.floats()?;
            let (size, spin) = (Graph::read(&mut r)?, Graph::read(&mut r)?);
            // `0x42d170`: the light it can carry.
            let lit = r.int()? != 0;
            let glow = Glow {
                color: Graph::read(&mut r)?,
                reach: Graph::read(&mut r)?,
                brightness: r.float()?,
            };
            pairs.push((
                look,
                Source {
                    rate,
                    speed,
                    life,
                    velocity,
                    velocity_spread,
                    position,
                    duration,
                    radius,
                    size,
                    spin,
                    light: lit.then_some(glow),
                },
            ));
        }
        Ok(Self {
            pool,
            attached,
            when_full,
            pairs,
            images,
            kinds,
        })
    }
}

#[derive(Clone, Debug)]
struct Particle {
    pair: usize,
    age: f32,
    life: f32,
    position: [f32; 3],
    velocity: [f32; 3],
    size_scale: f32,
    spin_scale: f32,
    turn: f32,
    set: usize,
    first_picture: i32,
    // As last looked at (`0x427b00`).
    image: usize,
    size: f32,
    angle: f32,
}

#[derive(Clone, Debug)]
struct Emitter {
    pair: usize,
    time: f32,
    duration: f32,
    /// The part of a particle not yet let out.
    carry: f32,
    /// Its light while it is lit: colour and reach.
    glow: Option<([f32; 3], f32)>,
}

/// What to draw of one particle: where (in the world), how large, turned how far, which of
/// the definition's images.
pub struct Sprite {
    pub position: [f32; 3],
    pub size: f32,
    pub angle: f32,
    pub image: usize,
}

/// A system at work.
#[derive(Clone)]
pub struct System {
    /// In the order they appeared: the first is the oldest.
    particles: Vec<Particle>,
    emitters: Vec<Emitter>,
    /// Where the system is: its rows and its place.
    pub rows: M3,
    pub place: [f32; 3],
    rand: Rand,
}

/// The gravity the script loader hands every system (`0x40a1d0`).
const GRAVITY: f32 = 9.81;

impl System {
    pub fn new(seed: u32) -> Self {
        Self {
            particles: Vec::new(),
            emitters: Vec::new(),
            rows: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            place: [0.0; 3],
            rand: Rand(seed),
        }
    }

    /// `0x428d30`: no particles, and every emitter from its start.
    pub fn restart(&mut self, def: &Definition) {
        self.particles.clear();
        self.emitters.clear();
        for (pair, (look, source)) in def.pairs.iter().enumerate() {
            if look.sets.is_empty() {
                continue;
            }
            // `0x427490`.
            let duration = self.rand.signed() * source.duration[1] + source.duration[0];
            self.emitters.push(Emitter {
                pair,
                time: 0.0,
                duration,
                carry: 0.5,
                glow: None,
            });
        }
    }

    /// `0x428820`: the particles there are, then the emitters.
    pub fn step(&mut self, def: &Definition, dt: f32) {
        let dt = dt.max(0.0);
        let mut i = 0;
        while i < self.particles.len() {
            if advance(&mut self.particles[i], def, dt) {
                i += 1;
            } else {
                self.particles.remove(i);
            }
        }
        for e in 0..self.emitters.len() {
            self.emit(def, e, dt);
        }
        // An emitter that has run its time is taken away (`0x428900`).
        self.emitters
            .retain(|e| e.duration > 0.0 && e.time / e.duration < 1.0);
    }

    /// `0x427d50`.
    fn emit(&mut self, def: &Definition, e: usize, dt: f32) {
        let Emitter {
            pair,
            time,
            duration,
            ..
        } = self.emitters[e];
        let (look, source) = &def.pairs[pair];
        // `0x4274f0`: the emitter's own clock, 0 to 1 over its duration.
        let pace = 1.0 / duration;
        let t0 = time * pace;
        self.emitters[e].time = time + dt;
        let mut t1 = (time + dt) * pace;
        if t1 > 1.0 && t0 < 1.0 {
            t1 = 1.0;
        }
        let span = t1 - t0;
        // The light, at the end of `0x427d50`: its colour and reach halfway through the
        // step, and none once no channel reaches 1.
        self.emitters[e].glow = source.light.as_ref().filter(|_| t0 < 1.0).and_then(|g| {
            let t = span * 0.5 + t0;
            let color = [0, 1, 2].map(|c| g.color.at(t, c));
            color
                .iter()
                .any(|&c| c >= 1.0)
                .then(|| (color, g.reach.at(t, 0)))
        });
        if t0.is_nan() || t0 >= 1.0 {
            return;
        }
        // `0x427540`.
        let due =
            source.rate.area_between(t0, t1, &mut self.rand) * duration + self.emitters[e].carry;
        let count = due.floor();
        self.emitters[e].carry = due - count;
        let count = count.max(0.0) as usize;
        let each = if count == 0 { 0.0 } else { 1.0 / count as f32 };
        let mut part = 0.0;
        for _ in 0..count {
            let at = part * span + t0;
            part += each;
            if self.particles.len() >= def.pool {
                match def.when_full {
                    1 if def.pool > 0 => _ = self.particles.remove(0),
                    2 if def.pool > 0 => {
                        let k = self.rand.next() as usize % self.particles.len();
                        self.particles.remove(k);
                    }
                    _ => continue,
                }
            }
            let life = source.life.between(at, &mut self.rand);
            // `0x427580`: around the emitter's position.
            let d = self.rand.direction();
            let far = if self.rand.signed() < 0.0 {
                (source.radius[1] - source.radius[0]) * self.rand.unit() + source.radius[0]
            } else {
                self.rand.unit() * source.radius[0]
            };
            let mut position = [0, 1, 2].map(|c| d[c] * far + source.position[c]);
            // `0x4277a0`: any way at the graph's speed, plus the emitter's own push.
            let d = self.rand.direction();
            let speed = source.speed.between(at, &mut self.rand);
            let mut velocity = [0.0; 3];
            for c in 0..3 {
                velocity[c] = self.rand.signed() * source.velocity_spread[c]
                    + source.velocity[c]
                    + d[c] * speed;
            }
            if !def.attached {
                position = add(mul(position, &self.rows), self.place);
                velocity = mul(velocity, &self.rows);
            }
            let size_scale = source.size.between(at, &mut self.rand);
            let spin_scale = source.spin.between(at, &mut self.rand);
            // `0x427a00`.
            let turn = ((look.turn[1] - look.turn[0]) * self.rand.unit() + look.turn[0]) * DEG;
            let set = self.rand.next() as usize % look.sets.len();
            let first_picture = if look.random_start {
                self.rand.next()
            } else {
                0
            };
            let mut p = Particle {
                pair,
                age: 0.0,
                life,
                position,
                velocity,
                size_scale,
                spin_scale,
                turn,
                set,
                first_picture,
                image: 0,
                size: 0.0,
                angle: 0.0,
            };
            look_at(&mut p, look);
            // It has been out for its share of the step already.
            if advance(&mut p, def, (part - each) * dt) {
                self.particles.push(p);
            }
        }
    }

    pub fn sprites<'a>(&'a self, def: &'a Definition) -> impl Iterator<Item = Sprite> + 'a {
        self.particles.iter().map(move |p| Sprite {
            position: if def.attached {
                add(mul(p.position, &self.rows), self.place)
            } else {
                p.position
            },
            size: p.size,
            angle: p.angle,
            image: p.image,
        })
    }

    pub fn count(&self) -> usize {
        self.particles.len()
    }

    /// The lights of the emitters that are lit. A light is in the system's object
    /// (`0x427cd0`), at its emitter's place there.
    pub fn lights(&self, def: &Definition) -> Vec<Lit> {
        self.emitters
            .iter()
            .filter_map(|e| {
                let (color, reach) = e.glow?;
                let source = &def.pairs[e.pair].1;
                Some(Lit {
                    position: add(mul(source.position, &self.rows), self.place),
                    color,
                    reach,
                    brightness: source.light.as_ref()?.brightness,
                })
            })
            .collect()
    }
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// `0x427ab0`: older by `dt`; false once its life is over.
fn advance(p: &mut Particle, def: &Definition, dt: f32) -> bool {
    let look = &def.pairs[p.pair].0;
    p.age += dt;
    if p.age < p.life {
        let size = p.size;
        fall(p, &look.element, dt, size);
    }
    if p.age < p.life {
        look_at(p, look);
        true
    } else {
        false
    }
}

/// `0x426e30`: half a step at the old speed, the change of speed, half a step at the new.
/// Drag never turns a particle round: a speed it would reverse becomes none.
fn fall(p: &mut Particle, e: &Element, dt: f32, size: f32) {
    let v = p.velocity;
    let mid = [v[0], v[1] - dt * e.gravity * GRAVITY * 0.5, v[2]];
    let square = mid[0] * mid[0] + mid[1] * mid[1] + mid[2] * mid[2];
    let by_speed = match e.drag_speed {
        0 => 1.0,
        1 => square.sqrt(),
        2 => square,
        _ => dt,
    };
    let by_size = match e.drag_size {
        1 => size,
        2 => size * size,
        _ => 1.0,
    };
    let drag = e.drag * by_size * by_speed;
    if drag * dt > 1.0 && dt >= 0.001 {
        // Too strong for one step: in two.
        let first = (1.0 / (drag * 1.01)).max(dt * 0.5);
        fall(p, e, first, size);
        fall(p, e, dt - first, size);
        return;
    }
    let f = -(drag * dt);
    let change = [
        f * mid[0] * 0.5,
        (f * mid[1] - dt * e.gravity * GRAVITY) * 0.5,
        f * mid[2] * 0.5,
    ];
    for c in 0..3 {
        p.position[c] += p.velocity[c] * dt * 0.5;
        let (speed, by) = (p.velocity[c], change[c]);
        p.velocity[c] = if (speed > 0.0 && -by > speed) || (speed < 0.0 && speed > -by) {
            0.0
        } else {
            speed + by
        };
        p.position[c] += p.velocity[c] * dt * 0.5;
    }
}

/// `0x427b00`: the picture, the size and the turn for its age.
fn look_at(p: &mut Particle, look: &Look) {
    let a = p.age / p.life;
    let set = &look.sets[p.set];
    if set.is_empty() {
        return;
    }
    let picture = match look.frame_mode {
        0 => {
            let first = look.sets[0].len().max(1) as i32;
            ((p.age * look.rate + p.first_picture as f32) as i32).rem_euclid(first)
        }
        1 => ((set.len() as f32 - 1.0) * a) as i32,
        _ => 0,
    };
    p.image = set[(picture.max(0) as usize).min(set.len().saturating_sub(1))];
    p.size = look.size.at(a, 0) * p.size_scale;
    p.angle = look.spin.at(a, 0) * p.spin_scale * DEG + p.turn;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn graph(values: &[&[f32]]) -> Graph {
        let n = values[0].len();
        Graph {
            n,
            values: values
                .iter()
                .map(|v| {
                    let mut v = v.to_vec();
                    v.push(v[n - 1]);
                    v
                })
                .collect(),
        }
    }

    #[test]
    fn a_graph_is_read_between_its_samples() {
        let g = graph(&[&[0.0, 2.0, 4.0, 4.0]]);
        assert_eq!(g.at(0.0, 0), 0.0);
        assert_eq!(g.at(0.125, 0), 1.0);
        assert_eq!(g.at(0.5, 0), 4.0);
        assert_eq!(g.at(1.0, 0), 4.0);
    }

    #[test]
    fn the_area_within_one_sample_is_its_middle_times_the_width() {
        let g = graph(&[&[0.0, 4.0, 4.0, 4.0]]);
        // From 0 to 0.125 the graph rises from 0 to 2: its middle is 1.
        assert!((g.area(0.0, 0.125, 0) - 0.125).abs() < 1e-6);
        // A level stretch.
        assert!((g.area(0.5, 0.625, 0) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn drag_stops_a_particle_but_never_turns_it_round() {
        let e = Element {
            gravity: 0.0,
            drag_speed: 0,
            drag_size: 0,
            drag: 1.9,
        };
        let mut p = Particle {
            pair: 0,
            age: 0.0,
            life: 1.0,
            position: [0.0; 3],
            velocity: [10.0, 0.0, -10.0],
            size_scale: 1.0,
            spin_scale: 1.0,
            turn: 0.0,
            set: 0,
            first_picture: 0,
            image: 0,
            size: 1.0,
            angle: 0.0,
        };
        for _ in 0..200 {
            fall(&mut p, &e, 0.05, 1.0);
            assert!(p.velocity[0] >= 0.0 && p.velocity[2] <= 0.0);
        }
        assert!(p.velocity[0] < 0.01 && p.position[0] > 0.0);
    }

    #[test]
    fn gravity_pulls_at_half_the_handed_rate() {
        let e = Element {
            gravity: 1.0,
            drag_speed: 0,
            drag_size: 0,
            drag: 0.0,
        };
        let mut p = Particle {
            pair: 0,
            age: 0.0,
            life: 1.0,
            position: [0.0; 3],
            velocity: [0.0; 3],
            size_scale: 1.0,
            spin_scale: 1.0,
            turn: 0.0,
            set: 0,
            first_picture: 0,
            image: 0,
            size: 1.0,
            angle: 0.0,
        };
        fall(&mut p, &e, 1.0, 1.0);
        assert!((p.velocity[1] + GRAVITY * 0.5).abs() < 1e-5);
    }
}
