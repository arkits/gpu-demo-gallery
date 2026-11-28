//! Splinters blown out of the hull (`FUN_0042a120`, `FUN_004294e0`, `FUN_004297c0`):
//! each splinter mesh is a cloth of particles at its vertices (scaled by 2) held by
//! its triangles' edges, kicked away from the hit and fallen until under −200.
use glam::Vec3;

use crate::ocean::Rand;

/// The bodies' gravity (`FUN_00429f70`: +0x10).
const GRAVITY: Vec3 = Vec3::new(0.0, -300.0, 0.0);

pub struct Body {
    rest: Vec<Vec3>,
    pub pos: Vec<Vec3>,
    prev: Vec<Vec3>,
    force: Vec<Vec3>,
    inv_mass: Vec<f32>,
    /// Particle pairs, rest length and its square (`FUN_00428b70`).
    edges: Vec<(usize, usize, f32, f32)>,
    /// +0x10: 1 until the first hit sets it to 0.
    damping: f32,
    pub active: bool,
}

impl Body {
    /// `FUN_0042a120`: `points` are the mesh's vertices, `tris` its triangle list.
    pub fn new(points: &[Vec3], tris: &[u32], rand: &mut Rand) -> Self {
        let rest: Vec<Vec3> = points.iter().map(|p| *p * 2.0).collect();
        // FUN_004287b0: inverse mass 1 / (mass + 0 · rand), mass 2 (FUN_004291b0).
        let inv_mass = rest
            .iter()
            .map(|_| {
                let _ = rand.next();
                0.5
            })
            .collect();
        let mut edges = Vec::new();
        for t in tris.chunks_exact(3) {
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                let (a, b) = (a as usize, b as usize);
                let l = rest[a].distance(rest[b]);
                edges.push((a, b, l, l * l));
            }
        }
        let n = rest.len();
        let mut body = Self {
            pos: rest.clone(),
            prev: rest.clone(),
            rest,
            force: vec![Vec3::ZERO; n],
            inv_mass,
            edges,
            damping: 1.0,
            active: false,
        };
        // FUN_004296b0: put away under the sea.
        body.place(Vec3::new(0.0, -1000.0, 0.0));
        body
    }

    /// `FUN_004293f0` then `FUN_00429470`: the rest shape moved to `at`.
    fn place(&mut self, at: Vec3) {
        for i in 0..self.rest.len() {
            self.pos[i] = self.rest[i] + at;
            self.prev[i] = self.pos[i];
        }
    }

    /// `FUN_004294e0`: blown out from just below `at`, then one step of 1/30 s.
    pub fn hit(&mut self, at: Vec3, rand: &mut Rand) {
        self.place(at);
        self.active = true;
        let k = 3.051_757_8e-5;
        let (ry, rx, rz) = (rand.next() as f32, rand.next() as f32, rand.next() as f32);
        let centre = Vec3::new(
            rx * 30.0 * k - 15.0 + at.x,
            ry * -5.0 * k - 5.0 + at.y,
            rz * 30.0 * k - 15.0 + at.z,
        );
        // FUN_00428c20: every third particle, 60000 times 0.4 to 1.
        for i in (0..self.pos.len()).step_by(3) {
            let d = self.pos[i] - centre;
            let push = (rand.next() as f32 * (1.0 - 0.4) * k + 0.4) * 60000.0;
            self.force[i] += d / d.length() * push;
        }
        self.damping = 0.0;
        self.step(0.033_33);
    }

    /// `FUN_00428ac0` (Verlet with damping exp(−dt·damping)) and one pass of
    /// `FUN_00428980` over the edges.
    pub fn step(&mut self, dt: f32) {
        let keep = (-(dt as f64) * self.damping as f64).exp() as f32;
        for i in 0..self.pos.len() {
            if self.inv_mass[i] > 0.0 {
                self.force[i] += GRAVITY;
                let p = self.pos[i];
                self.pos[i] =
                    p + ((p - self.prev[i]) + self.force[i] * self.inv_mass[i] * dt * dt) * keep;
                self.force[i] = Vec3::ZERO;
                self.prev[i] = p;
            }
        }
        for &(a, b, rest, rest2) in &self.edges {
            let d = self.pos[a] - self.pos[b];
            let l2 = d.length_squared();
            if (l2 - rest2).abs() > 0.01 {
                let l = l2.sqrt();
                let (wa, wb) = (self.inv_mass[a], self.inv_mass[b]);
                let k = ((wa + wb) / l) * (l - rest);
                self.pos[a] -= d * k * wa;
                self.pos[b] += d * k * wb;
            }
        }
    }

    /// `FUN_004295d0`: done once every particle is under −200.
    pub fn settle(&mut self) {
        if self.active && !self.pos.iter().any(|p| p.y > -200.0) {
            self.active = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hit_flies_then_sinks() {
        let pts = [Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::new(1.0, 1.0, 0.0)];
        let mut r = Rand::new(1);
        let mut b = Body::new(&pts, &[0, 1, 2, 1, 3, 2], &mut r);
        assert!(b.pos.iter().all(|p| p.y < -900.0));
        b.hit(Vec3::new(0.0, 20.0, 0.0), &mut r);
        assert!(b.active);
        let mut frames = 0;
        while b.active && frames < 60 * 120 {
            b.step(1.0 / 60.0);
            b.settle();
            frames += 1;
        }
        assert!(!b.active, "{:?}", b.pos);
        assert!(frames > 30, "{frames}");
    }
}
