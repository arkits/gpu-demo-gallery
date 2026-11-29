//! Which thin slices of rock to build each frame (0x4058a0), following the
//! camera's look-at height. Field, ambient occlusion and floater volumes are a
//! ring of `depth` slices; triangles go to `ring / 12` thick-slice buffers.
use crate::field::Field;

/// Wrapping index as the demo computes it (for negatives: add a few rings).
pub fn wrap(s: i32, n: i32) -> i32 {
    let v = if s < 0 { n * (-s / n + 4) + s } else { s };
    v % n
}

/// 0x4055d0: the generation of a thick slice: which pass through the ring.
pub fn generation(s: i32, ring: i32) -> i32 {
    let w = wrap(s, ring);
    let lap = if s < 0 {
        -(((-1 - s) + ring) / ring)
    } else {
        s / ring
    };
    lap * (ring + 11) / 12 + w / 12
}

/// One thin slice slot of the volumes (manager + 0x698 + slot * 0x34).
#[derive(Clone, Debug)]
pub struct Slot {
    /// Built flags: 0 field, 1 ambo, 4/5/6 floater passes.
    pub done: [bool; 10],
    pub pillars: [[f32; 2]; 4],
    pub slice: i32,
    pub ypos: f32,
}

impl Default for Slot {
    fn default() -> Self {
        Self {
            done: [false; 10],
            pillars: [[0.0; 2]; 4],
            slice: -9999999,
            ypos: 0.0,
        }
    }
}

pub struct FieldJob {
    pub rt: u32,
    pub ypos: f32,
    pub pillars: [[f32; 2]; 4],
}

pub struct SliceJob {
    pub rt: u32,
    pub ypos: f32,
}

pub struct RockJob {
    pub y0: f32,
    pub y1: f32,
}

/// What to render this frame, in the scene's pass order.
#[derive(Default)]
pub struct Work {
    pub field: Vec<FieldJob>,
    /// ambo, then floater passes 1-3.
    pub passes: [Vec<SliceJob>; 4],
    /// The thick slice receiving triangles, whether to empty it first, and the
    /// thin slices to add.
    pub thick: Option<(usize, bool)>,
    pub rock: Vec<RockJob>,
}

pub struct Slices {
    pub grid: i32,
    /// MC ring (240) and volume depth (288).
    pub ring: i32,
    pub depth: i32,
    /// demo+0xfc: world height of the volume.
    pub height: f32,
    /// demo+0xf0: world height of the ring.
    pub ring_height: f32,
    cur: i32,
    lo: i32,
    hi: i32,
    pub slots: Vec<Slot>,
    gens: Vec<i32>,
    /// World y range in each thick slice (for culling).
    pub ymin: Vec<f32>,
    pub ymax: Vec<f32>,
    last_thick: i32,
}

impl Slices {
    pub fn new(grid: i32, ring: i32, depth: i32) -> Self {
        // x87 arithmetic in double precision, stored as float.
        let height = ((f64::from(depth) * 2.0) / f64::from(grid - 1)) as f32;
        let ring_height = ((f64::from(ring) * 2.0) / f64::from(grid - 1)) as f32;
        let thick = ((ring + 11) / 12) as usize;
        let mut s = Self {
            grid,
            ring,
            depth,
            height,
            ring_height,
            cur: 0,
            lo: 0,
            hi: 0,
            slots: vec![Slot::default(); depth as usize],
            gens: vec![0; 256],
            ymin: vec![0.0; thick],
            ymax: vec![0.0; thick],
            last_thick: 0,
        };
        s.reset();
        s
    }

    /// 0x404530's tail: forget every built slice (new rock).
    pub fn reset(&mut self) {
        for s in &mut self.slots {
            *s = Slot::default();
        }
        self.cur = 0;
        self.lo = -99998;
        self.hi = -99999;
        for g in &mut self.gens {
            *g = -99999999;
        }
    }

    pub fn ypos(&self, s: i32) -> f32 {
        ((f64::from(s) / f64::from(self.depth)) * f64::from(self.height)) as f32
    }

    /// 0x478dd0 through the slot cache.
    fn touch(&mut self, s: i32, field: &Field) {
        let slot = wrap(s, self.depth) as usize;
        let y = self.ypos(s);
        let st = &mut self.slots[slot];
        if st.slice != s {
            st.slice = s;
            st.done = [false; 10];
            st.ypos = y;
            st.pillars = field.pillar_centres(s);
        }
    }

    /// One frame of building. `limit`: 3, 1 in slow motion, 16 while the
    /// picture is black.
    pub fn update(&mut self, look_y: f32, limit: i32, floaters: bool, field: &Field) -> Work {
        let mut work = Work::default();
        let ring = self.ring;
        let center = (f64::from(look_y) / f64::from(self.ring_height) * f64::from(ring)) as i32;
        let lo_want = center - (ring - 12) / 2;
        let hi_want = center - 1 + (ring - 12) / 2;
        if self.hi < lo_want || hi_want < self.lo {
            let mid = (lo_want + hi_want) / 2;
            self.lo = mid + 1;
            self.hi = mid;
        }
        let mut dir = 0;
        let mut built = 0;
        loop {
            let up = (hi_want - self.hi).max(0);
            let down = (self.lo - lo_want).max(0);
            if up == 0 && down == 0 {
                break;
            }
            let mut new_hi = self.hi;
            let mut new_lo = self.lo;
            let mut go_up = down < up;
            if dir != 0 {
                go_up = dir > 0;
            }
            let (next_lo, next_hi);
            if !go_up {
                self.cur = self.lo - 1;
                next_lo = new_lo - 1;
                if new_lo - 2 + ring <= new_hi {
                    new_hi = new_lo - 2 + ring;
                }
                next_hi = new_hi;
                dir = -1;
            } else {
                self.cur = self.hi + 1;
                next_hi = new_hi + 1;
                if new_lo <= next_hi - ring + 1 {
                    new_lo = next_hi - ring + 1;
                }
                next_lo = new_lo;
                dir = 1;
            }
            let cur = self.cur;
            for s in cur - 24..=cur + 24 {
                self.touch(s, field);
            }
            let in_ring = wrap(cur, ring);
            let thick = in_ring / 12;
            let gen_new = generation(cur, ring);
            if built > 0 && self.last_thick != thick {
                break;
            }
            self.hi = next_hi;
            self.lo = next_lo;
            for s in cur - 24..=cur + 24 {
                let slot = wrap(s, self.depth) as usize;
                if !self.slots[slot].done[0] {
                    self.slots[slot].done[0] = true;
                    let st = &self.slots[slot];
                    work.field.push(FieldJob {
                        rt: slot as u32,
                        ypos: self.ypos(s),
                        pillars: st.pillars,
                    });
                }
            }
            let passes: &[(usize, i32)] = if floaters {
                &[(1, 4), (4, 16), (5, 9), (6, 2)]
            } else {
                &[(1, 4)]
            };
            for (k, &(flag, e)) in passes.iter().enumerate() {
                for s in cur - e..=cur + e {
                    let slot = wrap(s, self.depth) as usize;
                    if !self.slots[slot].done[flag] {
                        self.slots[slot].done[flag] = true;
                        work.passes[k].push(SliceJob {
                            rt: slot as u32,
                            ypos: self.ypos(s),
                        });
                    }
                }
            }
            // Triangles for slice `cur`, into thick slice `thick`.
            let y0 = self.ypos(cur);
            let y1 = self.ypos(cur + 1);
            work.rock.push(RockJob { y0, y1 });
            let t = thick as usize;
            let fresh = self.gens[t] != gen_new;
            if built == 0 {
                work.thick = Some((t, fresh));
                if fresh {
                    if cur == self.lo {
                        let mut s = self.hi;
                        while self.lo < s {
                            if wrap(s, ring) / 12 != thick {
                                break;
                            }
                            self.hi -= 1;
                            s -= 1;
                        }
                    } else if cur == self.hi {
                        let mut s = self.lo;
                        while s < self.hi {
                            if wrap(s, ring) / 12 != thick {
                                break;
                            }
                            self.lo += 1;
                            s += 1;
                        }
                    }
                }
            }
            self.gens[t] = gen_new;
            let top = (f64::from(self.height) / f64::from(self.depth) + f64::from(y0)) as f32;
            if fresh {
                self.ymin[t] = y0;
                self.ymax[t] = top;
            } else {
                self.ymin[t] = self.ymin[t].min(y0);
                self.ymax[t] = self.ymax[t].max(top);
            }
            self.last_thick = thick;
            built += 1;
            self.cur += 1;
            if built >= limit {
                break;
            }
        }
        work
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_the_ring_around_the_camera() {
        let f = Field::new(96);
        let mut s = Slices::new(96, 240, 288);
        let mut n = 0;
        for _ in 0..400 {
            let w = s.update(0.5, 16, true, &f);
            n += w.rock.len();
            if w.rock.is_empty() {
                break;
            }
        }
        // Emptying a thick slice for a new pass drops the slices it held.
        assert!(n >= 228);
        // At least the 228 wanted, never more than the ring holds.
        assert!(s.hi - s.lo + 1 >= 228 && s.hi - s.lo + 1 < 240);
    }
}
