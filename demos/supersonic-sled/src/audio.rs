//! The sled's sound: the files the sound manager loads (`0x507470`) with their
//! `Sound_dataParams` (volume, min distance, max distance) from the DEMO_PARAMS sliders,
//! attenuated like FMOD's inverse 3D roll-off from the sled to the camera.
//!
//! Which loop sounds when is reconstructed from the sounds' names and the sled state
//! (the engine starts with bell, head block and exhaust when it lights; base and
//! crackle loops follow thrust; track and wind loops follow speed; gear accents at the
//! controller's low and high speeds; a boom at the speed of sound) [I].

use crate::sliders::Sliders;

pub struct Def {
    pub file: &'static str,
    pub param: &'static str,
    pub looped: bool,
    /// Heard at the sled (3D) rather than everywhere.
    pub at_sled: bool,
}

pub const SOUNDS: &[Def] = &[
    Def {
        file: "audio/desert background 30sec v1005.wav",
        param: "ambient",
        looped: true,
        at_sled: false,
    },
    Def {
        file: "audio/bird call, hawk v1005.wav",
        param: "calls",
        looped: false,
        at_sled: false,
    },
    Def {
        file: "audio/bird call, wren v1005.wav",
        param: "calls",
        looped: false,
        at_sled: false,
    },
    Def {
        file: "audio/bird call, crow v1005.wav",
        param: "calls",
        looped: false,
        at_sled: false,
    },
    Def {
        file: "audio/rocketsled/rocketsled start_engine bell v1008.wav",
        param: "sledStartBell",
        looped: false,
        at_sled: true,
    },
    Def {
        file: "audio/rocketsled/rocketsled start_top exhaust v1008.wav",
        param: "sledStartExhaust",
        looped: false,
        at_sled: true,
    },
    Def {
        file: "audio/rocketsled/rocketsled start_head block v1008.wav",
        param: "sledStartBlock",
        looped: false,
        at_sled: true,
    },
    Def {
        file: "audio/rocketsled/rocketsled idle_engine bell loop v1008.wav",
        param: "sledIdleBell",
        looped: true,
        at_sled: true,
    },
    Def {
        file: "audio/rocketsled/rocketsled idle_exhaust loop v1008.wav",
        param: "sledIdleExhaust",
        looped: true,
        at_sled: true,
    },
    Def {
        file: "audio/rocketsled/rocketsled_base loop v1020.wav",
        param: "sledThrust0",
        looped: true,
        at_sled: true,
    },
    Def {
        file: "audio/rocketsled/rocketsled_crackle loop v1020.wav",
        param: "sledThrust1",
        looped: true,
        at_sled: true,
    },
    Def {
        file: "audio/rocketsled/metal track creak start v1005.wav",
        param: "trackStart",
        looped: false,
        at_sled: true,
    },
    Def {
        file: "audio/rocketsled/sled track metal loop v1.wav",
        param: "trackLoop",
        looped: true,
        at_sled: true,
    },
    Def {
        file: "audio/rocketsled/whistling wind loop v1020.wav",
        param: "windLoop",
        looped: true,
        at_sled: true,
    },
    Def {
        file: "audio/rocketsled/sled brake loop v20100201.wav",
        param: "brakeLoop",
        looped: true,
        at_sled: true,
    },
    Def {
        file: "audio/rocketsled/sonic boom 1 v20100126.wav",
        param: "sonicBoom",
        looped: false,
        at_sled: true,
    },
    Def {
        file: "audio/rocketsled/sled med gear accent v20100201.wav",
        param: "medGear",
        looped: false,
        at_sled: true,
    },
    Def {
        file: "audio/rocketsled/sled high gear accent v20100201.wav",
        param: "highGear",
        looped: false,
        at_sled: true,
    },
    // The bridge collapse (`0x506a30`), played at (0, -90, 6558).
    Def {
        file: "audio/collision/Bridge Collapse General v0928.wav",
        param: "bridgeFall",
        looped: false,
        at_sled: true,
    },
];

const AMBIENT: usize = 0;
const BIRDS: [usize; 3] = [1, 2, 3];
const START: [usize; 3] = [4, 5, 6];
const IDLE: [usize; 2] = [7, 8];
const BASE: usize = 9;
const CRACKLE: usize = 10;
const TRACK_START: usize = 11;
const TRACK: usize = 12;
const WIND: usize = 13;
const BRAKE: usize = 14;
const BOOM: usize = 15;
const MED: usize = 16;
const HIGH: usize = 17;
const BRIDGE_FALL: usize = 18;
/// Where the bridge collapse sounds (`0x506a30`).
pub const BRIDGE_FALL_AT: [f32; 3] = [0.0, -90.0, 6558.0];

/// What the platform should play this frame.
#[derive(Default, Clone)]
pub struct Out {
    /// Loop gains and playback rates, by sound index (0 for one-shots).
    pub gain: Vec<f32>,
    pub rate: Vec<f32>,
    /// One-shots started this frame: (sound, gain).
    pub start: Vec<(usize, f32)>,
}

pub struct Mixer {
    params: Vec<[f32; 3]>,
    engine: bool,
    moving: bool,
    prev_speed: f32,
    bird_timer: f32,
    rng: u32,
    pub muted: bool,
    pub out: Out,
}

pub struct State {
    pub engine_on: bool,
    pub thrust_frac: f32,
    pub speed: f32,
    pub braking: bool,
    pub low_speed: f32,
    pub high_speed: f32,
    /// Distance from the camera to the sled.
    pub distance: f32,
    /// The bridge started to go this frame: the camera's distance to the collapse sound.
    pub bridge_fall: Option<f32>,
}

impl Mixer {
    pub fn new(sliders: &Sliders) -> Mixer {
        let params = SOUNDS
            .iter()
            .map(|d| {
                let v = sliders.get(&format!("Sound_dataParams/{}", d.param));
                if v == [0.0; 4] {
                    [1.0, 10.0, 2000.0]
                } else {
                    [v[0], v[1].max(0.01), v[2]]
                }
            })
            .collect();
        Mixer {
            params,
            engine: false,
            moving: false,
            prev_speed: 0.0,
            bird_timer: 6.0,
            rng: 3,
            muted: false,
            out: Out {
                gain: vec![0.0; SOUNDS.len()],
                rate: vec![1.0; SOUNDS.len()],
                start: Vec::new(),
            },
        }
    }

    pub fn reset(&mut self) {
        self.engine = false;
        self.moving = false;
        self.prev_speed = 0.0;
    }

    fn level(&self, i: usize, distance: f32) -> f32 {
        let [v, min, max] = self.params[i];
        if !SOUNDS[i].at_sled {
            return v;
        }
        // FMOD inverse roll-off: full inside the minimum distance, none past the maximum.
        let d = distance.max(min);
        if d >= max {
            return 0.0;
        }
        v * (min / d)
    }

    pub fn update(&mut self, dt: f32, s: &State) {
        let o = &mut self.out;
        o.start.clear();
        for g in &mut o.gain {
            *g = 0.0;
        }
        let lv = |m: &Mixer, i| m.level(i, s.distance);
        let mut gain = vec![0.0; SOUNDS.len()];
        let mut rate = vec![1.0; SOUNDS.len()];
        let mut start = Vec::new();
        gain[AMBIENT] = lv(self, AMBIENT);
        if s.engine_on && !self.engine {
            for i in START {
                start.push((i, lv(self, i)));
            }
        }
        self.engine = s.engine_on;
        if self.engine {
            let idle = 1.0 - s.thrust_frac.clamp(0.0, 1.0);
            for i in IDLE {
                gain[i] = lv(self, i) * idle;
            }
            gain[BASE] = lv(self, BASE) * s.thrust_frac;
            gain[CRACKLE] = lv(self, CRACKLE) * s.thrust_frac * s.thrust_frac;
            rate[BASE] = 0.8 + 0.4 * s.thrust_frac;
            rate[CRACKLE] = rate[BASE];
        }
        if s.speed > 1.0 && !self.moving {
            start.push((TRACK_START, lv(self, TRACK_START)));
        }
        self.moving = s.speed > 1.0;
        let sp = (s.speed / s.high_speed.max(1.0)).clamp(0.0, 1.0);
        gain[TRACK] = lv(self, TRACK) * (s.speed / 50.0).clamp(0.0, 1.0);
        rate[TRACK] = 0.7 + 0.6 * sp;
        gain[WIND] = lv(self, WIND) * sp;
        rate[WIND] = 0.8 + 0.4 * sp;
        if s.braking && s.speed > 1.0 {
            gain[BRAKE] = lv(self, BRAKE);
        }
        let crossed = |x: f32| self.prev_speed < x && s.speed >= x;
        if crossed(s.low_speed) {
            start.push((MED, lv(self, MED)));
        }
        if crossed(s.high_speed) {
            start.push((HIGH, lv(self, HIGH)));
        }
        if crossed(343.0) {
            start.push((BOOM, lv(self, BOOM)));
        }
        if let Some(d) = s.bridge_fall {
            start.push((BRIDGE_FALL, self.level(BRIDGE_FALL, d)));
        }
        self.prev_speed = s.speed;
        self.bird_timer -= dt;
        if self.bird_timer <= 0.0 {
            self.rng = self.rng.wrapping_mul(214013).wrapping_add(2531011);
            let r = (self.rng >> 16) as usize;
            start.push((BIRDS[r % 3], lv(self, BIRDS[0])));
            self.bird_timer = 8.0 + (r % 1000) as f32 * 0.012;
        }
        if self.muted {
            gain.iter_mut().for_each(|g| *g = 0.0);
            start.clear();
        }
        self.out = Out { gain, rate, start };
    }
}
