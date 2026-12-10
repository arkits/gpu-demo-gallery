//! Spline traffic and the autopilot path from the x64 player.
//!
//! Every car rides its own uniform cubic B-spline. Each frame the flock
//! (0x14035e710) consumes the collision results queued on the previous frame,
//! grows each spline by the first clear candidate (0x14035bb00), trims points
//! behind the car (0x14035ab10), queues new candidates (0x1403597b0), and moves
//! the car along its spline (0x140358d20). Cars that fall behind the camera
//! respawn ahead of it (0x1403583c0, 0x140357510, 0x140356d50). The autopilot
//! camera rides the first spline, which never respawns.

use glam::Vec3;

// startup.txt values. `g_splineSpacingMult 40 40 40` fails to parse because
// the variable takes one float, so the default of 1 stays in effect.
const EXTRA_SPLINES: usize = 400;
const LEAD_DISTANCE: f32 = 500.0;
const SPAWN_DISTANCE_THRESHOLD: f32 = 200.0;
const HISTORY_MULT: f32 = 2.0;
const MAX_SEARCHES_PER_FRAME: usize = 100;
const MAX_AVOIDANCE: f32 = 15.0;
const SPLINE_PATH_HEIGHT_MAX: f32 = 0.75;
const AUTOCAM_SPACING: Vec3 = Vec3::new(40.0, 30.0, 40.0);
const AUTOCAM_SPEED: f32 = 40.0;
const AUTOCAM_HISTORY: u32 = 50;
const AUTOCAM_BACKTRACK: u32 = 5;
const AUTOCAM_HEIGHT_MIN: f32 = 0.1;
const AUTOCAM_HEIGHT_MAX: f32 = 0.5;
const AUTOCAM_TURNINESS: f32 = 0.2;
// Binary defaults for the variables startup.txt leaves alone.
const SPEED_MULT: f32 = 1.0;
const SPACING_MULT: f32 = 1.0;
const TURNINESS_MULT: f32 = 1.0;
const FEELER_MULT: f32 = 1.0;
const RANDOM_RAYS: usize = 3;
const AUTOCAM_FEELER: f32 = 2.0;

/// Answers whether a segment from `a` to `b` passes through a building box.
pub trait Collider {
    fn segment_hits(&self, a: Vec3, b: Vec3) -> bool;
}

/// The C runtime `rand()` that seeds each spline's generator.
struct CrtRand(u32);

impl CrtRand {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(214_013).wrapping_add(2_531_011);
        (self.0 >> 16) & 0x7fff
    }
}

struct SplineRandom(u32);

impl SplineRandom {
    /// 0x1402b1d60, scaled as the callers do: `(state << 2) / 2^32`.
    fn unit(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(0x41c6_4e6d).wrapping_add(0x3039);
        (f64::from(self.0 << 2) / 4_294_967_296.0) as f32
    }
}

pub struct Spline {
    points: Vec<Vec3>,
    random: SplineRandom,
    target: Vec3,
    pub car: Vec3,
    param: f32,
    fresh: bool,
    speed: f32,
    turniness: f32,
    spacing: Vec3,
    candidates: Vec<Vec3>,
    hits: Vec<bool>,
    heading: Vec3,
    head: Vec3,
    min_height: f32,
    max_height: f32,
    pub car_direction: Vec3,
    avoidance: f32,
    autocam: bool,
    history: u32,
    feeler: f32,
    backtrack: u32,
    backtrack_extra: u32,
    successes: u32,
}

impl Spline {
    fn new(seed: u32, min_height: f32, max_height: f32) -> Self {
        Self {
            points: Vec::new(),
            random: SplineRandom(seed),
            target: Vec3::ZERO,
            car: Vec3::ZERO,
            param: 0.0,
            fresh: false,
            speed: 18.0,
            turniness: 0.5,
            spacing: Vec3::new(36.0, 12.0, 36.0),
            candidates: Vec::new(),
            hits: Vec::new(),
            heading: Vec3::X,
            head: Vec3::ZERO,
            min_height,
            max_height,
            car_direction: Vec3::X,
            avoidance: 1.0,
            autocam: false,
            history: 5,
            feeler: 2.0,
            backtrack: 10,
            backtrack_extra: 0,
            successes: 0,
        }
    }

    fn mult(&self, value: f32) -> f32 {
        if self.autocam { 1.0 } else { value }
    }

    fn spacing(&self) -> Vec3 {
        self.spacing * self.mult(SPACING_MULT)
    }

    fn feeler(&self) -> f32 {
        self.feeler * self.mult(FEELER_MULT)
    }

    /// Parameter advance per second (0x1403571b0).
    fn rate(&self) -> f32 {
        let step = self.spacing.length() * self.mult(SPACING_MULT) / self.feeler();
        self.mult(SPEED_MULT) / step * self.speed / self.points.len() as f32
    }

    /// 0x1402b2420: uniform cubic B-spline with clamped end points.
    fn eval(&self, t: f32) -> Vec3 {
        let n = self.points.len();
        if n == 0 {
            return Vec3::ZERO;
        }
        let s = t * (n as f32 + 1.0);
        let i = s.floor();
        let f = s - i;
        let point = |j: i64| self.points[(j - 2).clamp(0, n as i64 - 1) as usize];
        let i = i as i64;
        let g = 1.0 - f;
        let f2 = f * f;
        let f3 = f2 * f;
        point(i) * (g * g * g / 6.0)
            + point(i + 1) * ((f3 * 3.0 - f2 * 6.0 + 4.0) / 6.0)
            + point(i + 2) * ((f3 * -3.0 + f2 * 3.0 + f * 3.0 + 1.0) / 6.0)
            + point(i + 3) * (f3 / 6.0)
    }

    fn unit3(&mut self, y_scale: f32, y_bias: f32) -> Vec3 {
        let z = self.random.unit() * 2.0 - 1.0;
        let y = self.random.unit() * y_scale + y_bias;
        let x = self.random.unit() * 2.0 - 1.0;
        Vec3::new(x, y, z)
    }

    /// 0x140357510: a point 250 to 750 units out in front of the camera.
    fn spawn_point(&mut self, eye: Vec3, forward: Vec3) -> Vec3 {
        let distance = LEAD_DISTANCE * (self.random.unit() + 0.5);
        let mut offset = Vec3::ZERO;
        for _ in 0..10 {
            let mut d = self.unit3(0.6, -0.3).normalize();
            if d.dot(forward) < 0.0 {
                d = -d;
            }
            offset = d * distance;
            let y = eye.y + offset.y;
            let in_band = y > self.min_height && y < self.max_height;
            // The original also accepts points outside the field of view, but
            // the squared spawn distance always clears the threshold first.
            let far = offset.length_squared() > SPAWN_DISTANCE_THRESHOLD;
            if far && in_band {
                break;
            }
        }
        eye + offset
    }

    /// 0x140356d50: a target up to the lead distance in front of the camera.
    fn target_point(&mut self, eye: Vec3, forward: Vec3) -> Vec3 {
        let mut d = self.unit3(1.0, -0.5);
        if d.dot(forward) < 0.0 {
            d = -d;
        }
        eye + d * (LEAD_DISTANCE * self.random.unit())
    }

    /// 0x1403583c0 with no explicit pose. The original seeds four control
    /// points at the spawn point because it offsets them by the zero vector.
    fn respawn(&mut self, eye: Vec3, forward: Vec3) {
        let spawn = self.spawn_point(eye, forward);
        self.target = self.target_point(eye, forward);
        self.car = spawn;
        self.head = spawn;
        let heading = (self.target - spawn).normalize_or_zero();
        self.heading = heading;
        self.car_direction = heading;
        self.candidates.clear();
        self.hits.clear();
        self.points.clear();
        self.points.extend([spawn; 4]);
        self.param = 0.5;
        self.avoidance = 1.0;
        self.fresh = true;
    }

    /// 0x14035bb00: append the first clear candidate or back up.
    fn consume(&mut self) {
        let reach = self.spacing().length_squared() * 1.5;
        let mut accepted = false;
        for (i, &candidate) in self.candidates.iter().enumerate() {
            if (candidate - self.head).length_squared() > reach {
                continue;
            }
            let out_of_band = candidate.y < self.min_height || candidate.y > self.max_height;
            let hit = self.hits.get(i).copied().unwrap_or(false);
            if (hit || out_of_band) && self.avoidance < MAX_AVOIDANCE {
                continue;
            }
            let mut candidate = candidate;
            if out_of_band {
                // Not clamp(): a free camera far below the city drops
                // max_height under the 10.0 floor and clamp panics on that.
                candidate.y = candidate.y.max(self.min_height).min(self.max_height);
            }
            let last = self.points.last().copied().unwrap_or(self.head);
            let step = candidate - last;
            let point = last + step / self.feeler();
            self.head = point;
            self.heading = step.normalize_or_zero();
            self.points.push(point);
            let n = self.points.len() as f32;
            self.param = self.param * n / (n + 1.0);
            accepted = true;
            break;
        }
        if accepted {
            self.avoidance = 1.0;
            self.successes += 1;
            return;
        }
        self.avoidance += 1.0;
        let n = self.points.len();
        let ahead = (((1.0 - (self.param + self.rate())) * (n as f32 + 1.0) - 2.0).max(0.0)) as i32;
        if self.backtrack < self.successes {
            self.backtrack_extra = 0;
        } else {
            self.backtrack_extra += 1;
        }
        let limit = self.backtrack + self.backtrack_extra;
        let remove = ((ahead - 1).max(0) as u32).min(limit);
        self.drop_tail(remove);
        self.successes = 0;
        self.head = self.points.last().copied().unwrap_or(self.car);
    }

    /// 0x14035a9c0: remove points ahead of the car, keeping at least seven.
    fn drop_tail(&mut self, remove: u32) {
        let n = self.points.len();
        let remove = (n.saturating_sub(7)).min(remove as usize);
        if remove == 0 {
            return;
        }
        self.points.truncate(n - remove);
        self.param = self.param * (n as f32 + 1.0) / ((n - remove) as f32 + 1.0);
    }

    /// 0x14035ab10: drop control points the car has already passed.
    fn trim_behind(&mut self) {
        let n = self.points.len();
        let behind = (self.param * (n as f32 + 1.0) - 2.0).max(0.0) as usize;
        if behind == 0 {
            return;
        }
        let behind = behind.min(n);
        self.points.drain(..behind);
        self.param = (self.param * (n as f32 + 1.0) - behind as f32) / ((n - behind) as f32 + 1.0);
    }

    /// 0x1403597b0 candidate generation. Returns false when the frame's search
    /// budget is already used.
    fn search(&mut self, eye: Vec3, forward: Vec3, queued: usize) -> bool {
        self.candidates.clear();
        self.hits.clear();
        if !self.autocam && queued >= MAX_SEARCHES_PER_FRAME {
            return false;
        }
        if !self.autocam {
            let to_car = (self.car - eye).normalize_or_zero();
            if forward.dot(to_car) < 0.0 {
                self.respawn(eye, forward);
            }
        }
        let history = (self.history as f32 * self.mult(HISTORY_MULT)) as usize;
        if self.points.len() >= history {
            return true;
        }
        for _ in 0..RANDOM_RAYS {
            let mut ray = {
                let z = self.random.unit() * 2.0 - 1.0;
                let y = self.random.unit() * 2.0 - 1.0;
                let x = self.random.unit() * 2.0 - 1.0;
                Vec3::new(x, y, z).normalize()
            };
            if self.heading.dot(ray) < 0.0 {
                ray = -ray;
            }
            if !self.autocam {
                ray += (self.target - self.head) * 0.02;
            }
            let scale = self.turniness * self.mult(TURNINESS_MULT) * self.random.unit();
            let direction = (self.heading + ray * scale * self.avoidance).normalize();
            let mut candidate = self.head + direction * self.spacing();
            if candidate.y < self.min_height {
                candidate.y = self.min_height + 1.0;
            }
            if candidate.y > self.max_height {
                candidate.y = self.max_height - 1.0;
            }
            self.candidates.push(candidate);
        }
        true
    }

    /// 0x140358d20: move the car and aim it along the spline.
    fn advance(&mut self, dt: f32) {
        let rate = self.rate();
        self.param = (self.param + rate * dt).clamp(0.0, 1.0);
        let ahead = (self.param + rate).clamp(0.0, 1.0);
        self.car = self.eval(self.param);
        let delta = self.eval(ahead) - self.car;
        let length = delta.length();
        if length > 0.0001 {
            self.car_direction = delta / length;
        }
    }
}

pub struct Traffic {
    pub splines: Vec<Spline>,
    start: usize,
    offset: Vec3,
    bounds_min: Vec3,
    bounds_max: Vec3,
    pending: bool,
}

impl Traffic {
    /// 0x140387cb0 sizes the flock from the L-system extents, then 0x1403843d0
    /// creates the autocam spline and `g_extraSplines` traffic splines.
    pub fn new(extent_min: Vec3, extent_max: Vec3, eye: Vec3, forward: Vec3) -> Self {
        let size = extent_max - extent_min;
        let bounds_min = Vec3::new(extent_min.x - size.x, extent_min.y, extent_min.z - size.z);
        let bounds_max = Vec3::new(
            extent_max.x + size.x,
            extent_max.y * SPLINE_PATH_HEIGHT_MAX,
            extent_max.z + size.z,
        );
        let mut rand = CrtRand(1);
        let mut splines = Vec::with_capacity(EXTRA_SPLINES + 1);
        for i in 0..=EXTRA_SPLINES {
            let seed = rand.next() / 2;
            let mut spline = Spline::new(seed, bounds_min.y, bounds_max.y);
            spline.respawn(eye, forward);
            if i == 0 {
                spline.autocam = true;
            }
            splines.push(spline);
        }
        let mut traffic = Self {
            splines,
            start: 0,
            offset: Vec3::ZERO,
            bounds_min,
            bounds_max,
            pending: false,
        };
        traffic.configure_autocam();
        traffic
    }

    /// 0x140388b00 copies the autocam variables into the first spline.
    fn configure_autocam(&mut self) {
        let low = self.bounds_min.y;
        let high = self.bounds_max.y;
        let autocam = &mut self.splines[0];
        autocam.turniness = AUTOCAM_TURNINESS;
        autocam.speed = AUTOCAM_SPEED;
        autocam.spacing = AUTOCAM_SPACING;
        autocam.history = AUTOCAM_HISTORY;
        autocam.feeler = AUTOCAM_FEELER;
        autocam.backtrack = AUTOCAM_BACKTRACK;
        autocam.min_height = (low + (high - low) * AUTOCAM_HEIGHT_MIN).max(10.0);
        autocam.max_height = low + (high - low) * AUTOCAM_HEIGHT_MAX;
    }

    /// 0x14035e1c0: restart the autocam spline at a camera pose, then move
    /// its car by 0.01 seconds.
    pub fn reset_autocam(&mut self, position: Vec3, heading: Vec3) {
        let autocam = &mut self.splines[0];
        autocam.target = autocam.target_point(position, heading);
        autocam.car = position;
        autocam.heading = heading;
        autocam.car_direction = heading;
        autocam.candidates.clear();
        autocam.hits.clear();
        autocam.points.clear();
        autocam
            .points
            .extend((0..4).map(|i| position + heading * i as f32));
        autocam.head = position + heading * 3.0;
        autocam.param = 0.5;
        autocam.avoidance = 1.0;
        autocam.fresh = true;
        autocam.advance(0.01);
    }

    pub fn autocam(&self) -> &Spline {
        &self.splines[0]
    }

    pub fn update(
        &mut self,
        eye: Vec3,
        forward: Vec3,
        dt: f32,
        collider: &(impl Collider + ?Sized),
    ) {
        self.configure_autocam();
        let count = self.splines.len();
        if self.pending {
            for k in 0..count {
                let spline = &mut self.splines[(k + self.start) % count];
                if !spline.candidates.is_empty() && !spline.fresh {
                    spline.consume();
                }
                spline.fresh = false;
                if spline.points.len() >= 4 {
                    spline.trim_behind();
                }
            }
        }
        let mut queued = 0;
        let mut next_start = None;
        for k in 0..count {
            let index = (k + self.start) % count;
            let spline = &mut self.splines[index];
            if !spline.search(eye, forward, queued) && next_start.is_none() {
                next_start = Some(index);
            }
            // Splines test the segment from their head to each candidate.
            let head = spline.head;
            spline.hits = spline
                .candidates
                .iter()
                .map(|&c| collider.segment_hits(head, c))
                .collect();
            queued += spline.candidates.len();
        }
        if let Some(start) = next_start {
            self.start = start;
        }
        // The flock only consumes results when the last search queued any.
        self.pending = queued > 0;
        for spline in &mut self.splines {
            if !spline.autocam {
                spline.min_height = (self.bounds_min.y + self.offset.y).max(10.0);
                spline.max_height = self.bounds_max.y + self.offset.y;
            }
            if spline.points.len() >= 4 {
                spline.advance(dt);
            }
        }
        self.offset = eye;
    }
}

/// World-space boxes of one district's placed parts, binned on a coarse XZ
/// grid. The original walks the district octree (0x140361f20) instead.
pub struct Boxes {
    boxes: Vec<(Vec3, Vec3)>,
    min: Vec3,
    max: Vec3,
    columns: usize,
    rows: usize,
    cells: Vec<Vec<u32>>,
}

const CELL: f32 = 32.0;

impl Boxes {
    pub fn new(boxes: Vec<(Vec3, Vec3)>) -> Self {
        let (min, max) = boxes.iter().fold(
            (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
            |(lo, hi), &(a, b)| (lo.min(a), hi.max(b)),
        );
        if boxes.is_empty() {
            return Self {
                boxes,
                min: Vec3::ZERO,
                max: Vec3::ZERO,
                columns: 0,
                rows: 0,
                cells: Vec::new(),
            };
        }
        let columns = (((max.x - min.x) / CELL).floor() as usize + 1).min(256);
        let rows = (((max.z - min.z) / CELL).floor() as usize + 1).min(256);
        let mut cells = vec![Vec::new(); columns * rows];
        let mut grid = Self {
            boxes: Vec::new(),
            min,
            max,
            columns,
            rows,
            cells: Vec::new(),
        };
        for (i, &(a, b)) in boxes.iter().enumerate() {
            let (x0, z0) = grid.cell(a);
            let (x1, z1) = grid.cell(b);
            for z in z0..=z1 {
                for x in x0..=x1 {
                    cells[z * columns + x].push(i as u32);
                }
            }
        }
        grid.boxes = boxes;
        grid.cells = cells;
        grid
    }

    fn cell(&self, p: Vec3) -> (usize, usize) {
        let x = ((p.x - self.min.x) / CELL)
            .floor()
            .clamp(0.0, (self.columns - 1) as f32);
        let z = ((p.z - self.min.z) / CELL)
            .floor()
            .clamp(0.0, (self.rows - 1) as f32);
        (x as usize, z as usize)
    }

    pub fn segment_hits(&self, a: Vec3, b: Vec3) -> bool {
        if self.boxes.is_empty() {
            return false;
        }
        let lo = a.min(b);
        let hi = a.max(b);
        if hi.cmplt(self.min).any() || lo.cmpgt(self.max).any() {
            return false;
        }
        let (x0, z0) = self.cell(lo);
        let (x1, z1) = self.cell(hi);
        for z in z0..=z1 {
            for x in x0..=x1 {
                for &i in &self.cells[z * self.columns + x] {
                    let (min, max) = self.boxes[i as usize];
                    if segment_box(a, b, min, max) {
                        return true;
                    }
                }
            }
        }
        false
    }
}

/// Slab test for a segment against an axis-aligned box (0x1402e9530).
fn segment_box(a: Vec3, b: Vec3, min: Vec3, max: Vec3) -> bool {
    let d = b - a;
    let (mut enter, mut exit) = (0.0_f32, 1.0_f32);
    for axis in 0..3 {
        if d[axis].abs() < 1e-12 {
            if a[axis] < min[axis] || a[axis] > max[axis] {
                return false;
            }
            continue;
        }
        let inv = 1.0 / d[axis];
        let mut t0 = (min[axis] - a[axis]) * inv;
        let mut t1 = (max[axis] - a[axis]) * inv;
        if t0 > t1 {
            std::mem::swap(&mut t0, &mut t1);
        }
        enter = enter.max(t0);
        exit = exit.min(t1);
        if enter > exit {
            return false;
        }
    }
    true
}

impl Collider for [&Boxes] {
    fn segment_hits(&self, a: Vec3, b: Vec3) -> bool {
        self.iter().any(|boxes| boxes.segment_hits(a, b))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Open;
    impl Collider for Open {
        fn segment_hits(&self, _: Vec3, _: Vec3) -> bool {
            false
        }
    }

    #[test]
    fn crt_rand_matches_msvc_sequence() {
        let mut rand = CrtRand(1);
        assert_eq!([rand.next(), rand.next(), rand.next()], [41, 18467, 6334]);
    }

    #[test]
    fn spline_reproduces_control_points_at_rest() {
        let mut spline = Spline::new(1, 0.0, 100.0);
        spline.points = vec![Vec3::splat(3.0); 4];
        assert!(spline.eval(0.37).distance(Vec3::splat(3.0)) < 1e-5);
    }

    #[test]
    fn traffic_grows_paths_and_moves_cars_ahead_of_camera() {
        let eye = Vec3::new(0.0, 100.0, 0.0);
        let forward = Vec3::new(0.0, 0.0, -1.0);
        let mut traffic = Traffic::new(
            Vec3::new(-178.0, -5.0, -178.0),
            Vec3::splat(180.0),
            eye,
            forward,
        );
        let start: Vec<Vec3> = traffic.splines.iter().map(|s| s.car).collect();
        for _ in 0..600 {
            traffic.update(eye, forward, 1.0 / 60.0, &Open);
        }
        let moved = traffic
            .splines
            .iter()
            .zip(&start)
            .filter(|(s, p)| s.car.distance(**p) > 20.0)
            .count();
        assert!(moved > 250, "{moved} cars moved");
        // Splines spawned before the first update use the unclamped flock
        // bounds, so only later paths are held above the 10-unit floor.
        let low = traffic.splines[1..]
            .iter()
            .filter(|s| s.car.y < 0.0)
            .count();
        assert!(low < 40, "{low} cars below ground");
    }

    #[test]
    fn blocked_segments_are_rejected() {
        let boxes = Boxes::new(vec![(
            Vec3::new(-10.0, 0.0, -10.0),
            Vec3::new(10.0, 50.0, 10.0),
        )]);
        assert!(boxes.segment_hits(Vec3::new(-20.0, 5.0, 0.0), Vec3::new(20.0, 5.0, 0.0)));
        assert!(!boxes.segment_hits(Vec3::new(-20.0, 60.0, 0.0), Vec3::new(20.0, 60.0, 0.0)));
    }
}
