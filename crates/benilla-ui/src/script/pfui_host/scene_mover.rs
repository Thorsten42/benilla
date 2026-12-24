//! ClassicAPI's mover for a `ModelScene` actor (`SetMovementEnabled`): the client's `CMovement`
//! fields and functions a scene body takes, one client function per function here, with the
//! client's arithmetic order and precision (sums as `f64`, stores as `f32`). The body lives in the
//! host ([`crate::script::Model::scene_bodies`]); `model_scene.lua` drives it and reads it back.
//!
//! Deviation: a scene shows no world model and no terrain (D9's written deviation), so the facet
//! query every substep makes fails as the DLL's does in a scene without either (`QueryGroundFacets`
//! answers false), and the resolution layer below it (the walk, the fall step, the swimmer's free
//! move and the contact sweep, `0x006367B0`, `0x00635B00`, `0x00634640`, `0x00632BA0`) is never
//! reached: [`Body::resolve`] is the failing query's branch alone. The body falls from rest where
//! it is put and never lands, a path is followed only by the spline step's warp check (the point
//! taken once it runs 60 yards a second ahead, so about a yard a hop) and the 3-yard snap, and no
//! substep reports a landing or an arrival.
//!
//! Follows ClassicAPI's `model/SceneMover.cpp`.

use benilla_collision::gravity_fall::{fall_displacement, gravity_integrate, Cm};

/// `[0x801360]`: 0.001, the milliseconds-to-seconds factor.
const MS_TO_SEC: f32 = f32::from_bits(0x3a83_126f);
const THOUSAND: f32 = 1000.0;
const HALF: f32 = 0.5;
const ONE: f32 = 1.0;
/// `[0x8026bc]`: 2^-20.
const TINY: f32 = f32::from_bits(0x3580_0000);
/// `[0x8029d4]`: 2^-22, the speed setters' and the parallel test.
const SPEED_TINY: f32 = f32::from_bits(0x3480_0000);
const PARALLEL: f32 = SPEED_TINY;
/// `[0x7ff9d0]`: 1/36.
const THIRTY_SIXTH: f32 = f32::from_bits(0x3ce3_8e39);
/// `[0xcf5d00]`: 2π, which a static initializer stores.
const TWO_PI: f32 = f32::from_bits(0x40c9_0fdb);
const HALF_PI: f32 = f32::from_bits(0x3fc9_0fdb);
const NEG_HALF_PI: f32 = f32::from_bits(0xbfc9_0fdb);
/// `[0x8089ac]`-style 0.75 and `[0x80c5c0]` 0.4.
const THREE_QUARTERS: f32 = 0.75;
const TWO_FIFTHS: f32 = f32::from_bits(0x3ecc_cccd);
/// `[0x81da5c]`: −1/g.
const NEG_INV_G: f32 = f32::from_bits(0xbd54_536a);
/// `[0x87d894]`, `[0x87d898]`: the fall's cap, and the cap under flag `0x20000000`.
const TERMINAL: f32 = f32::from_bits(0x4270_978e);
const TERMINAL_SLOW: f32 = 7.0;
/// The jump's launch speeds, immediates (`0x007C626F`), down positive.
const JUMP_SPEED: f32 = f32::from_bits(0xc0fe_93d8);
const SWIM_JUMP_SPEED: f32 = f32::from_bits(0xc111_8c48);
/// `[0x80c5bc]` 3 yards squared, `[0x80c734]` 60 yards a second squared, `[0x80c450]` (1/36)².
const SNAP_SQ: f32 = 9.0;
const WARP_SPEED_SQ: f32 = 3600.0;
const REACHED_SQ: f32 = f32::from_bits(0x3a4a_4588);
/// `[0x803568]` 1/6, the shortest path; `[0x80306c]` 4, the path speed's cap over the run speed.
const SIXTH: f32 = f32::from_bits(0x3e2a_aaab);
const FOUR: f32 = 4.0;
/// The position check's cell (`0x00616BF0`): its centre, an immediate, and `[0x80c738]` its span.
const CELL_CENTRE: f32 = f32::from_bits(0x4685_5555);
const CELL_SPAN: f32 = f32::from_bits(0x4705_5355);
/// √½, the diagonal.
const ROOT_HALF: f32 = f32::from_bits(0x3f35_04f3);
const DEFAULT_RADIUS: f32 = f32::from_bits(0x3eaa_aaab);
const DEFAULT_HEIGHT: f32 = f32::from_bits(0x4001_c71c);

/// The speeds a server's create block gives a character (vmangos' `baseMoveSpeed`).
const WALK_SPEED: f32 = 2.5;
const RUN_SPEED: f32 = 7.0;
const RUN_BACK_SPEED: f32 = 4.5;
const SWIM_SPEED: f32 = 4.722222;
const SWIM_BACK_SPEED: f32 = 2.5;
const TURN_RATE: f32 = 3.141594;

/// The longest window one tick integrates (`0x00616642`); the client reports the rest skipped.
const MAX_WINDOW_MS: u32 = 250;
/// A bound on the substep passes the client does not have: each of its passes uses time or
/// changes the flags, so it never loops long; this keeps a fault here from hanging the game.
const MAX_PASSES: usize = 64;

pub const FLAG_FORWARD: u32 = 0x1;
pub const FLAG_BACKWARD: u32 = 0x2;
pub const FLAG_STRAFE_LEFT: u32 = 0x4;
pub const FLAG_STRAFE_RIGHT: u32 = 0x8;
pub const FLAG_TURN_LEFT: u32 = 0x10;
pub const FLAG_TURN_RIGHT: u32 = 0x20;
pub const FLAG_PITCH_UP: u32 = 0x40;
pub const FLAG_PITCH_DOWN: u32 = 0x80;
pub const FLAG_WALK: u32 = 0x100;
pub const FLAG_FALLING: u32 = 0x2000;
pub const FLAG_FALLING_FAR: u32 = 0x4000;
/// The deferred stop: a landing stops the move (`ApplyLatches` `0x0061AB20`).
pub const FLAG_STOP_ON_LAND: u32 = 0x8000;
pub const FLAG_SWIMMING: u32 = 0x20_0000;
pub const FLAG_ON_STEP: u32 = 0x400_0000;

/// Spline flags (`+0x18`).
const SPLINE_ARRIVED: u32 = 0x1;
const SPLINE_DONE: u32 = 0x4;
const SPLINE_RUN: u32 = 0x100;
const SPLINE_FINAL_ANGLE: u32 = 0x4_0000;
const SPLINE_HELD: u32 = 0x8000_0000;

#[inline]
fn d(x: f32) -> f64 {
    f64::from(x)
}

/// The spline record (`0x00630C40`, `CMovement+0xA4`), the fields a ground move uses, and its
/// Catmull-Rom curve in mode 0: straight chords between the control points.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spline {
    facing_angle: f32,
    flags: u32,
    start: u32,
    elapsed: i32,
    duration: u32,
    length: f32,
    points: Vec<[f32; 3]>,
    segments: Vec<f32>,
    end: [f32; 3],
}

/// `CMovement`, the fields a scene body uses (offsets from `0x00616FA0`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Body {
    pub position: [f32; 3],
    pub facing: f32,
    pub pitch: f32,
    pub flags: u32,
    anchor: [f32; 3],
    anchor_facing: f32,
    anchor_pitch: f32,
    elapsed: u32,
    direction: [f32; 3],
    heading: [f32; 2],
    pitch_basis: [f32; 2],
    fall_time: u32,
    fall_start_z: f32,
    pub speed: f32,
    pub walk_speed: f32,
    pub run_speed: f32,
    pub run_back_speed: f32,
    pub swim_speed: f32,
    pub swim_back_speed: f32,
    pub turn_rate: f32,
    /// The fall's start speed, down positive (`+0xA0`).
    pub fall_speed: f32,
    spline: Option<Spline>,
    pub radius: f32,
    pub height: f32,
    splash_depth: f32,
    step_ratio: f32,
    /// The movement manager's tick the body was moved to.
    clock: u32,
}

/// The speeds a server changes (`SetMovementSpeed`'s names).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Speed {
    Walk,
    Run,
    RunBack,
    Swim,
    SwimBack,
    Turn,
}

impl Speed {
    /// The script's name for the speed.
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "walk" => Self::Walk,
            "run" => Self::Run,
            "runBack" => Self::RunBack,
            "swim" => Self::Swim,
            "swimBack" => Self::SwimBack,
            "turn" => Self::Turn,
            _ => return None,
        })
    }
}

impl Body {
    /// The constructor (`0x00616FA0`, `0x007C4850`) at `p` facing `facing`, at the tick `now`, with
    /// the speeds a server's create block gives a character.
    pub fn new(p: [f32; 3], facing: f32, now: u32) -> Self {
        let mut b = Self {
            position: p,
            anchor: p,
            facing,
            anchor_facing: facing,
            pitch_basis: [1.0, 0.0],
            fall_start_z: p[2],
            walk_speed: WALK_SPEED,
            run_speed: RUN_SPEED,
            run_back_speed: RUN_BACK_SPEED,
            swim_speed: SWIM_SPEED,
            swim_back_speed: SWIM_BACK_SPEED,
            turn_rate: TURN_RATE,
            radius: DEFAULT_RADIUS,
            height: DEFAULT_HEIGHT,
            step_ratio: 1.0,
            clock: now,
            ..Self::default()
        };
        b.direction_from_bits(false);
        b
    }

    fn live(&self) -> bool {
        self.spline
            .as_ref()
            .is_some_and(|s| s.flags & SPLINE_DONE == 0)
    }

    /// The current speed (`0x007C4C90`); a live spline's is its length over its duration.
    fn select_speed(&self, walk: bool) -> f32 {
        if self.flags & 0xF == 0 {
            return 0.0;
        }
        if self.live() {
            let s = self.spline.as_ref().expect("live");
            return (d(s.length) / f64::from(s.duration as i32) * d(THOUSAND)) as f32;
        }
        if self.flags & FLAG_SWIMMING != 0 {
            if self.flags & FLAG_BACKWARD != 0 {
                return if self.swim_back_speed <= self.swim_speed {
                    self.swim_back_speed
                } else {
                    self.swim_speed
                };
            }
            return self.swim_speed;
        }
        if self.flags & FLAG_WALK != 0 || walk {
            return if self.run_speed > self.walk_speed {
                self.walk_speed
            } else {
                self.run_speed
            };
        }
        if self.flags & FLAG_BACKWARD != 0 {
            return if self.run_back_speed <= self.run_speed {
                self.run_back_speed
            } else {
                self.run_speed
            };
        }
        self.run_speed
    }

    /// `0x007C5C20`.
    fn refresh_speed(&mut self, force: bool) {
        if self.flags & FLAG_FALLING != 0 && !force {
            return;
        }
        self.speed = self.select_speed(force);
    }

    /// The turn rate (`0x007C5C50`), unrounded.
    fn turn_rate_now(&self) -> f64 {
        let mut rate = 0.0;
        if self.flags & FLAG_TURN_LEFT != 0 {
            rate = d(self.turn_rate);
        } else if self.flags & FLAG_TURN_RIGHT != 0 {
            rate = -d(self.turn_rate);
        }
        if self.flags & 0x200F != 0 {
            rate *= 0.75;
        }
        rate
    }

    /// The pitch rate (`0x007C5C90`), unrounded.
    fn pitch_rate_now(&self) -> f64 {
        let mut rate = 0.0;
        if self.flags & FLAG_PITCH_UP != 0 {
            rate = d(self.turn_rate);
        } else if self.flags & FLAG_PITCH_DOWN != 0 {
            rate = -d(self.turn_rate);
        }
        if self.flags & 0x200F != 0 {
            rate *= d(THREE_QUARTERS);
        }
        rate
    }

    /// The heading basis (`0x007C5880`).
    fn basis(&mut self) {
        let f = d(self.anchor_facing);
        self.heading = [f.cos() as f32, f.sin() as f32];
        let p = self.anchor_pitch;
        if self.flags & FLAG_SWIMMING != 0 && p.abs() >= TINY {
            self.pitch_basis = [d(p).cos() as f32, d(p).sin() as f32];
            self.direction = [
                (d(self.heading[0]) * d(self.pitch_basis[0])) as f32,
                (d(self.heading[1]) * d(self.pitch_basis[0])) as f32,
                self.pitch_basis[1],
            ];
        } else {
            self.direction = [self.heading[0], self.heading[1], 0.0];
            self.pitch_basis = [1.0, 0.0];
        }
    }

    /// The direction from the held bits (`0x007C5A20`).
    fn direction_from_bits(&mut self, force: bool) {
        if self.flags & FLAG_FALLING != 0 && !force {
            return;
        }
        self.basis();
        let [hx, hy] = self.heading;
        let side = if self.flags & FLAG_STRAFE_LEFT != 0 {
            [-hy, hx]
        } else if self.flags & FLAG_STRAFE_RIGHT != 0 {
            [hy, -hx]
        } else {
            [0.0, 0.0]
        };
        if self.flags & 0x3 != 0 && self.flags & 0xC != 0 {
            let k = if self.flags & FLAG_BACKWARD != 0 {
                -1.0
            } else {
                1.0
            };
            let dd = self.direction.map(|c| c * k);
            let h = [hx * k, hy * k];
            let sum = [
                (d(side[0]) + d(dd[0])) as f32,
                (d(dd[1]) + d(side[1])) as f32,
                dd[2],
                (d(h[0]) + d(side[0])) as f32,
                (d(h[1]) + d(side[1])) as f32,
            ];
            let r = d(ROOT_HALF);
            self.direction = [
                (d(sum[0]) * r) as f32,
                (d(sum[1]) * r) as f32,
                (d(sum[2]) * r) as f32,
            ];
            self.heading = [(d(sum[3]) * r) as f32, (d(sum[4]) * r) as f32];
        } else if self.flags & 0x3 != 0 {
            if self.flags & FLAG_BACKWARD != 0 {
                self.direction = self.direction.map(|c| -c);
                self.heading = [-hx, -hy];
            }
        } else if self.flags & 0xC != 0 {
            self.direction = [side[0], side[1], 0.0];
            self.heading = side;
        }
    }

    /// `CMovement::UpdateAnchors` (`0x007C5CD0`).
    fn anchor_now(&mut self, force: bool) {
        self.anchor = self.position;
        self.anchor_facing = self.facing;
        self.anchor_pitch = self.pitch;
        self.elapsed = 0;
        self.direction_from_bits(force);
    }

    /// The facing at `t` seconds (`0x007C4F30`).
    fn integrate_facing(&mut self, t: f32) {
        let omega = self.turn_rate_now() as f32;
        let r = (d(omega) * d(t) + d(self.anchor_facing)) % d(TWO_PI);
        self.facing = if r < 0.0 { r + d(TWO_PI) } else { r } as f32;
    }

    /// The pitch at `t` seconds (`0x007C4F80`), held to ±π/2; NaN holds at π/2.
    fn integrate_pitch(&mut self, t: f32) {
        let theta = self.pitch_rate_now() * d(t) + d(self.anchor_pitch);
        self.pitch = if theta < d(NEG_HALF_PI) {
            NEG_HALF_PI
        } else if theta < d(HALF_PI) {
            theta as f32
        } else {
            HALF_PI
        };
    }

    /// The pitch's clamp in the arcs (`0x007C51B1`, `0x007C5024`).
    fn clamp_time(&self, theta: f64, inverse: f32, delta: &mut f32) -> f32 {
        if theta > d(HALF_PI) {
            *delta = (d(HALF_PI) - d(self.anchor_pitch)) as f32;
            return ((theta - d(HALF_PI)) * d(inverse)) as f32;
        }
        if theta < d(NEG_HALF_PI) {
            *delta = (d(NEG_HALF_PI) - d(self.anchor_pitch)) as f32;
            return ((theta + d(HALF_PI)) * d(inverse)) as f32;
        }
        0.0
    }

    /// The arcs' last step (`0x007C5265`, `0x007C5127`).
    fn clamp_climb(&self, z: f64, tau: f32, delta: f32, speed: f32) -> f32 {
        if tau.abs() < TINY {
            return z as f32;
        }
        let climb = d(tau) * d(speed);
        if ((d(delta) + d(self.anchor_pitch)) - d(HALF_PI)).abs() < d(TINY) {
            return (climb + z) as f32;
        }
        (z - climb) as f32
    }

    /// The straight line (`0x007C4ED0`).
    fn straight(&self, t: f32) -> [f32; 3] {
        let s = d(self.speed);
        [
            ((d(t) * d(self.direction[0])) * s) as f32,
            ((d(t) * d(self.direction[1])) * s) as f32,
            (d((d(t) * d(self.direction[2])) as f32) * s) as f32,
        ]
    }

    /// The turn arc (`0x007C52C0`).
    fn turn_arc(&self, t: f32) -> [f32; 3] {
        let s = d(self.speed);
        let omega = self.turn_rate_now();
        let radius = (s / omega) as f32;
        let phi = (omega * d(t)) as f32;
        let sin_phi = d(phi).sin() as f32;
        let cos_phi = d(phi).cos() as f32;
        let a = d(sin_phi) * d(radius);
        let c = d(radius) - d(cos_phi) * d(radius);
        let (hx, hy) = (d(self.heading[0]), d(self.heading[1]));
        [
            ((a * hx - c * hy) * d(self.pitch_basis[0])) as f32,
            ((c * hx + a * hy) * d(self.pitch_basis[0])) as f32,
            ((s * d(self.pitch_basis[1])) * d(t)) as f32,
        ]
    }

    /// The pitch arc (`0x007C5180`).
    fn pitch_arc(&self, t: f32) -> [f32; 3] {
        let s = self.speed;
        let p = self.pitch_rate_now();
        let inverse = d(ONE) / p;
        let rv = (inverse * d(s)) as f32;
        let pt = p * d(t);
        let mut delta = pt as f32;
        let tau = self.clamp_time(pt + d(self.anchor_pitch), inverse as f32, &mut delta);
        let sin_d = d(delta).sin() as f32;
        let cos_d = d(delta).cos() as f32;
        let h = d(sin_d) * d(rv);
        let v = d(rv) - d(cos_d) * d(rv);
        let along = h * d(self.pitch_basis[0]) - v * d(self.pitch_basis[1]);
        let z = v * d(self.pitch_basis[0]) + h * d(self.pitch_basis[1]);
        [
            (along * d(self.heading[0])) as f32,
            (along * d(self.heading[1])) as f32,
            self.clamp_climb(z, tau, delta, s),
        ]
    }

    /// The turn and pitch arc (`0x007C4FD0`).
    fn turn_pitch_arc(&self, t: f32) -> [f32; 3] {
        let s = self.speed;
        let omega = self.turn_rate_now() as f32;
        let p = self.pitch_rate_now();
        let rh = (d(s) / d(omega)) as f32;
        let inverse = d(ONE) / p;
        let rv = (inverse * d(s)) as f32;
        let pt = p * d(t);
        let mut delta = pt as f32;
        let tau = self.clamp_time(pt + d(self.anchor_pitch), inverse as f32, &mut delta);
        let phi = ((d(t) - d(tau)) * d(omega)) as f32;
        let sin_p = d(phi).sin() as f32;
        let cos_p = d(phi).cos() as f32;
        let sin_d = d(delta).sin() as f32;
        let cos_d = d(delta).cos() as f32;
        let a = (d(sin_d) * d(rv) + d(sin_p) * d(rh)) * d(HALF);
        let across = d(cos_p) * d(rh) - d(rh);
        let c = (d(rv) - d(cos_d) * d(rv)) as f32;
        let x = (a * d(self.heading[0]) - across * d(self.heading[1])) as f32;
        let y = across * d(self.heading[0]) + a * d(self.heading[1]);
        let z = d(c) * d(self.pitch_basis[0]) + d(x) * d(self.pitch_basis[1]);
        [
            (d(x) * d(self.pitch_basis[0]) - d(c) * d(self.pitch_basis[1])) as f32,
            y as f32,
            self.clamp_climb(z, tau, delta, s),
        ]
    }

    /// The displacement over `ms` since the anchors (`0x007C5360`); `None` while turning or
    /// pitching in place.
    fn displacement(&mut self, ms: u32) -> Option<[f32; 3]> {
        if ms == 0 {
            return None;
        }
        let t = (d(ms as f32) * d(MS_TO_SEC)) as f32;
        let mut mode = 0;
        if self.flags & 0x30 != 0 {
            self.integrate_facing(t);
            if self.flags & FLAG_FALLING == 0 {
                mode |= 2;
            }
        }
        if self.flags & 0xC0 != 0 {
            self.integrate_pitch(t);
            mode |= 8;
        }
        if self.flags & 0x3 != 0 {
            mode |= 1;
        }
        if self.flags & 0xC != 0 {
            mode |= 4;
        }
        match mode {
            0 => Some([0.0; 3]),
            1 | 4 | 5 | 12 => Some(self.straight(t)),
            3 | 6 | 7 | 14 => Some(self.turn_arc(t)),
            9 | 13 => Some(self.pitch_arc(t)),
            11 | 15 => Some(self.turn_pitch_arc(t)),
            _ => None,
        }
    }

    /// The gravity fields `benilla_collision`'s fall law reads.
    fn gravity(&self) -> Cm {
        Cm {
            flags: self.flags,
            fall_time_ms: self.fall_time,
            fall_vel: self.fall_speed,
            field_18: self.position[2],
            field_7c: self.fall_start_z,
            terminal_land: TERMINAL,
            terminal_swim: TERMINAL_SLOW,
        }
    }

    /// `GetFallDistance` at `ms` (`0x007C5F00`).
    fn fall_distance_ms(&self, ms: u32) -> f64 {
        fall_displacement(&self.gravity(), (f64::from(ms) * d(MS_TO_SEC)) as f32)
    }

    /// `GetApexTime` (`0x007C5DA0`).
    fn apex_time(&self) -> f64 {
        if self.flags & FLAG_FALLING != 0 {
            d(self.fall_speed) * d(NEG_INV_G)
        } else {
            0.0
        }
    }

    /// Starting a fall (`0x007C61F0`).
    fn start_fall(&mut self, v: f32) {
        self.anchor_now(false);
        self.flags = (self.flags & 0xFBDF_FFFF) | FLAG_FALLING;
        self.fall_time = 0;
        self.fall_start_z = self.position[2];
        self.fall_speed = v;
    }

    /// Landing (`0x007C6290`).
    fn land(&mut self) {
        if self.flags & FLAG_FALLING == 0 {
            return;
        }
        self.flags &= 0xFFFF_9FFF;
        self.anchor_now(false);
        self.refresh_speed(false);
    }

    /// `0x007C6C00`.
    fn stop_move_now(&mut self) {
        self.flags &= 0xFFFF_7FFC;
        self.refresh_speed(false);
        self.anchor_now(false);
    }

    /// `0x007C6CE0`.
    fn stop_strafe_now(&mut self) {
        self.flags &= 0xFFFE_FFF3;
        self.refresh_speed(false);
        self.anchor_now(false);
    }

    /// The deferred direction latches (`0x0061AB20`), applied at a landing.
    fn apply_latches(&mut self) -> u32 {
        let entry = self.flags;
        if self.flags & FLAG_STOP_ON_LAND != 0 {
            self.stop_move_now();
        }
        if self.flags & 0x1_0000 != 0 {
            self.stop_strafe_now();
        }
        if self.flags & 0x6_0000 != 0 {
            self.start_move(self.flags & 0x2_0000 != 0);
        }
        if self.flags & 0x18_0000 != 0 {
            self.start_strafe(self.flags & 0x8_0000 != 0);
        }
        self.flags &= 0xFFE0_7FFF;
        (self.flags ^ entry) & 0xF
    }

    // ---- the spline (0x00453300 to 0x00454820, 0x007C5490, 0x00616AF0 to 0x00616D60) ----

    /// `CMovement::FollowSpline` (`0x007C5490`): the spline's point less the anchor at `now`, its
    /// direction and facing; without a direction bit it returns `flags & 0x200F` and writes nothing.
    fn follow_spline(&mut self, now: u32, out: &mut [f32; 3]) -> u32 {
        if self.flags & 0x3 == 0 {
            return self.flags & 0x200F;
        }
        let swimming = self.flags & FLAG_SWIMMING != 0;
        let mut tangent = self.direction;
        let s = self.spline.as_mut().expect("a live spline");
        if s.flags & SPLINE_HELD != 0 {
            return 1;
        }
        s.elapsed = now.wrapping_sub(s.start) as i32;
        let u = if s.duration == 0 {
            1.0
        } else if s.elapsed < 0 {
            0.0
        } else if (s.elapsed as u32) < s.duration {
            (f64::from(s.elapsed) / f64::from(s.duration as i32)) as f32
        } else {
            s.flags |= SPLINE_ARRIVED;
            1.0
        };
        let point = spline_frame(s, u, &mut tangent);
        let facing = d(tangent[1]).atan2(d(tangent[0]));
        self.facing = if facing < 0.0 {
            (facing + d(TWO_PI)) as f32
        } else {
            facing as f32
        };
        self.direction = tangent;
        if swimming {
            self.pitch = d(tangent[2]).asin() as f32;
        }
        *out = std::array::from_fn(|i| (d(point[i]) - d(self.anchor[i])) as f32);
        1
    }

    /// `CMovement::GetSplineStep` (`0x00616AF0`): the spline's displacement, or the point taken
    /// at once past 3 yards or 60 yards a second, which ends the step (0).
    fn spline_step(&mut self, end: u32, length: u32, delta: &mut [f32; 3]) -> u32 {
        if self.follow_spline(end, delta) == 0 {
            return 0;
        }
        if self.flags & 0x200F == 0 {
            return 1;
        }
        let target: [f32; 3] = std::array::from_fn(|i| (d(self.anchor[i]) + d(delta[i])) as f32);
        let dx = d(target[0]) - d(self.position[0]);
        let dy = d(target[1]) - d(self.position[1]);
        let dist = dy * dy + dx * dx;
        let t = f64::from(length) * d(MS_TO_SEC);
        // Greater, or NaN, takes the point (`0x00616B88`, `0x00616B95`).
        if dist / (t * t) <= d(WARP_SPEED_SQ) && dist <= d(SNAP_SQ) {
            return 1;
        }
        self.position = target;
        if self.flags & FLAG_FALLING != 0 {
            self.fall_start_z =
                (self.fall_distance_ms(self.fall_time) + d(self.position[2])) as f32;
        }
        0
    }

    /// `CMovement::SnapIfFar` (`0x00616D60`): to `p` 3 yards away or more, or NaN, ending a fall.
    fn snap_if_far(&mut self, p: [f32; 3]) {
        let dx = d(p[0]) - d(self.position[0]);
        let dy = d(p[1]) - d(self.position[1]);
        let dz = d(p[2]) - d(self.position[2]);
        if (dz * dz + dx * dx) + dy * dy < d(SNAP_SQ) {
            return;
        }
        self.position = p;
        self.land();
    }

    /// `CompleteSpline` (`0x00619DE0`) for the active mover: done and freed.
    fn complete_spline(&mut self) {
        if let Some(s) = self.spline.as_mut() {
            s.flags |= SPLINE_DONE;
        }
        self.clear_spline();
    }

    /// `CMovement::StopAllMotion` (`0x0061AA70`).
    fn stop_all_motion(&mut self) {
        self.land();
        self.flags &= 0xFBE0_7FFF;
        self.stop_turn();
        self.stop_pitch();
        if self.flags & 0xC != 0 {
            self.stop_strafe_now();
        }
        self.stop_move_now();
        self.flags &= 0xFFFF_9FFF;
    }

    /// `CMovement::ResolveDisplacement` (`0x00634040`), the failing query's branch: the swept box's
    /// facet query (`0x00633840`) finds no ground, so the substep gives its time back and uses all
    /// of it, and nothing moves (see the module's deviation).
    fn resolve(&mut self, ms: u32) -> u32 {
        if ms == 0 || self.flags & 0x200F == 0 {
            return 0;
        }
        self.elapsed = self.elapsed.wrapping_sub(ms);
        ms
    }

    /// The position check (`0x00616BF0`).
    fn position_valid(&self) -> bool {
        if !self.position.iter().all(|c| c.is_finite()) {
            return false;
        }
        let y = d(CELL_CENTRE) - d(self.position[1]);
        if !(2.0..d(CELL_SPAN)).contains(&y) {
            return false;
        }
        let x = (d(CELL_CENTRE) - d(self.position[0])) as f32;
        (2.0..CELL_SPAN).contains(&x)
    }

    /// The substeps of one step (`0x00616DE0`) ending at the tick `end`: by the live spline, else by
    /// the motion since the anchors (`0x00616CB0`). After them a body 3 yards or more off its spline
    /// goes to the spline's point.
    fn integrate(&mut self, end: u32, length: u32) {
        if !self.position_valid() || length == 0 {
            return;
        }
        let mut done = 0u32;
        let mut on_spline = [0.0f32; 3];
        for _ in 0..MAX_PASSES {
            if self.flags & 0x20FF == 0 {
                break;
            }
            let r = length - done;
            self.elapsed = self.elapsed.wrapping_add(r);
            let mut delta = [0.0f32; 3];
            if self.live() {
                if self.spline_step(end, r, &mut delta) == 0 {
                    return;
                }
                on_spline = std::array::from_fn(|i| (d(delta[i]) + d(self.anchor[i])) as f32);
            } else if self.displacement(self.elapsed).is_none() {
                // Turning or pitching in place: no substep.
                return;
            }
            done += self.resolve(r);
            if done >= length {
                break;
            }
        }
        if self.position_valid() && self.live() {
            self.snap_if_far(on_spline);
        }
    }

    /// `CMovement::SetCollisionSize` (`0x006174B0`).
    pub fn set_collision_size(&mut self, width: f32, height: f32, scale: f32, display_scale: f32) {
        self.step_ratio = if display_scale.abs() < PARALLEL {
            1.0
        } else {
            (d(scale) / d(display_scale)) as f32
        };
        self.radius = (d(width) * d(scale) * d(HALF)) as f32;
        self.height = (d(height) * d(scale)) as f32;
    }

    /// The movement manager's tick (`0x00616800`, `0x00616620`) up to `now`; true when time passed.
    pub fn tick(&mut self, now: u32) -> bool {
        if now.wrapping_sub(self.clock) as i32 <= 0 {
            return false;
        }
        let window = (now.wrapping_sub(self.clock)).min(MAX_WINDOW_MS);
        self.clock = now;
        if self.flags & 0x20FF != 0 {
            self.integrate(now, window);
        }
        true
    }

    /// Holds a paused actor's body still up to `now` (a scene extension): the clock and the
    /// spline's start slide forward by the time held.
    pub fn hold(&mut self, now: u32) {
        let held = now.wrapping_sub(self.clock) as i32;
        if held <= 0 {
            return;
        }
        self.clock = now;
        if let Some(s) = self.spline.as_mut() {
            s.start = s.start.wrapping_add(held as u32);
        }
    }

    /// The position reset (`0x007C69A0`): put down at `p` facing `facing`, at rest.
    pub fn reset(&mut self, p: [f32; 3], facing: f32) {
        self.position = p;
        self.facing = facing;
        self.pitch = 0.0;
        self.flags &= 0xFBC0_7F00;
        self.land();
        self.anchor_now(false);
        self.refresh_speed(false);
        if self.live() {
            self.clear_spline();
        }
    }

    /// `SetFacing` (`0x007C6F30`).
    pub fn set_facing(&mut self, facing: f32) {
        if (d(facing) - d(self.facing)).abs() >= d(TINY) {
            self.facing = facing;
            if self.flags & FLAG_FALLING == 0 {
                self.anchor_now(false);
            }
        }
        self.flags &= !0x30;
    }

    /// The fall gate (`0x007C61C0`): a fall from rest unless in the air, swimming or rooted.
    pub fn fall_gate(&mut self) -> bool {
        if self.flags & 0x20_3800 != 0 {
            return false;
        }
        self.start_fall(0.0);
        true
    }

    /// `0x007C6AE0`.
    pub fn start_move(&mut self, forward: bool) -> bool {
        self.flags &= 0xFFF9_7FFF;
        let falling = self.flags & FLAG_FALLING != 0;
        if falling && self.flags & 0xF != 0 {
            if forward {
                if self.flags & FLAG_FORWARD == 0 {
                    self.flags |= 0x2_0000;
                }
            } else if self.flags & FLAG_BACKWARD == 0 {
                self.flags |= 0x4_0000;
            }
            return false;
        }
        self.flags = if forward {
            (self.flags & !FLAG_BACKWARD) | FLAG_FORWARD
        } else {
            (self.flags & !FLAG_FORWARD) | FLAG_BACKWARD
        };
        self.anchor_now(falling);
        self.refresh_speed(falling);
        true
    }

    /// `0x007C6BA0`.
    pub fn stop_move(&mut self) -> bool {
        if self.flags & 0x3 == 0 {
            self.flags &= 0xFFF9_FFFF;
            return false;
        }
        if self.flags & FLAG_ON_STEP != 0 {
            self.flags &= !FLAG_ON_STEP;
            self.fall_gate();
        }
        if self.flags & FLAG_FALLING != 0 {
            self.flags = (self.flags & 0xFFF9_FFFF) | FLAG_STOP_ON_LAND;
            return false;
        }
        self.stop_move_now();
        true
    }

    /// `0x007C6C50`.
    pub fn start_strafe(&mut self, left: bool) -> bool {
        self.flags &= 0xFFE6_FFFF;
        let falling = self.flags & FLAG_FALLING != 0;
        if falling && self.flags & 0xF != 0 {
            if left {
                if self.flags & FLAG_STRAFE_LEFT == 0 {
                    self.flags |= 0x8_0000;
                }
            } else if self.flags & FLAG_STRAFE_RIGHT == 0 {
                self.flags |= 0x10_0000;
            }
            return false;
        }
        self.flags = if left {
            (self.flags & !FLAG_STRAFE_RIGHT) | FLAG_STRAFE_LEFT
        } else {
            (self.flags & !FLAG_STRAFE_LEFT) | FLAG_STRAFE_RIGHT
        };
        self.anchor_now(falling);
        self.refresh_speed(falling);
        true
    }

    /// `0x007C6D30`.
    pub fn stop_strafe(&mut self) -> bool {
        if self.flags & 0xC == 0 {
            self.flags &= 0xFFE7_FFFF;
            return false;
        }
        if self.flags & FLAG_ON_STEP != 0 {
            self.flags &= !FLAG_ON_STEP;
            self.fall_gate();
        }
        if self.flags & FLAG_FALLING != 0 {
            self.flags = (self.flags & 0xFFE7_FFFF) | 0x1_0000;
            return false;
        }
        self.stop_strafe_now();
        true
    }

    /// `0x007C6D90`.
    pub fn start_turn(&mut self, left: bool) {
        self.flags = if left {
            (self.flags & !FLAG_TURN_RIGHT) | FLAG_TURN_LEFT
        } else {
            (self.flags & !FLAG_TURN_LEFT) | FLAG_TURN_RIGHT
        };
        self.anchor_now(false);
    }

    /// `0x007C6DD0`.
    pub fn stop_turn(&mut self) -> bool {
        if self.flags & 0x30 == 0 {
            return false;
        }
        self.flags &= !0x30;
        self.anchor_now(false);
        true
    }

    /// `0x007C6DF0`, only while swimming.
    pub fn start_pitch(&mut self, up: bool) {
        if self.flags & FLAG_SWIMMING == 0 {
            return;
        }
        self.flags = if up {
            (self.flags & !FLAG_PITCH_DOWN) | FLAG_PITCH_UP
        } else {
            (self.flags & !FLAG_PITCH_UP) | FLAG_PITCH_DOWN
        };
        self.anchor_now(false);
    }

    /// `0x007C6E30`.
    pub fn stop_pitch(&mut self) -> bool {
        if self.flags & 0xC0 == 0 {
            return false;
        }
        self.flags &= !0xC0;
        self.anchor_now(false);
        true
    }

    /// `0x007C6230` with check 1.
    pub fn jump(&mut self) -> bool {
        if self.flags & 0x4000_0000 != 0 || self.flags & 0x3000 != 0 {
            return false;
        }
        let v = if self.flags & FLAG_SWIMMING != 0 {
            SWIM_JUMP_SPEED
        } else {
            JUMP_SPEED
        };
        self.start_fall(v);
        true
    }

    /// `SetRunMode` (`0x007C71C0`).
    pub fn set_run_mode(&mut self, run: bool) {
        if run {
            self.flags &= !FLAG_WALK;
        } else {
            self.flags |= FLAG_WALK;
        }
        self.anchor_now(false);
        self.refresh_speed(false);
    }

    fn speed_field_mut(&mut self, which: Speed) -> &mut f32 {
        match which {
            Speed::Walk => &mut self.walk_speed,
            Speed::Run => &mut self.run_speed,
            Speed::RunBack => &mut self.run_back_speed,
            Speed::Swim => &mut self.swim_speed,
            Speed::SwimBack => &mut self.swim_back_speed,
            Speed::Turn => &mut self.turn_rate,
        }
    }

    /// `CMovement`'s speed setters (`0x007C6FF0` to `0x007C7170`): `value` unless within 2^-22 of
    /// the field (a NaN stores), then the anchors and, but the turn rate, the speed. True when it
    /// stored.
    pub fn set_speed(&mut self, which: Speed, value: f32) -> bool {
        let field = self.speed_field_mut(which);
        if (d(value) - d(*field)).abs() < d(SPEED_TINY) {
            return false;
        }
        *field = value;
        self.anchor_now(false);
        if which != Speed::Turn {
            self.refresh_speed(false);
        }
        true
    }

    pub fn speed_of(&self, which: Speed) -> f32 {
        match which {
            Speed::Walk => self.walk_speed,
            Speed::Run => self.run_speed,
            Speed::RunBack => self.run_back_speed,
            Speed::Swim => self.swim_speed,
            Speed::SwimBack => self.swim_back_speed,
            Speed::Turn => self.turn_rate,
        }
    }

    /// `ClearSpline` (`0x007C6310`).
    pub fn clear_spline(&mut self) {
        if self.spline.take().is_some() {
            self.refresh_speed(false);
        }
    }

    /// Whether the body follows a spline (`+0xA4` set, its flag `0x4` clear).
    pub fn on_spline(&self) -> bool {
        self.live()
    }

    /// `InitSpline` (`0x007C62C0`).
    fn init_spline(&mut self, p: [f32; 3]) {
        let s = self.spline.get_or_insert_with(Spline::default);
        s.flags = 0;
        s.end = p;
    }

    /// `CMovement::StartSplinePath` (`0x006187A0`): every motion stops; unless rooted the spline
    /// starts at the tick, its run mode from flag `0x100`, and the body moves forward.
    fn start_spline_path(&mut self, points: Vec<[f32; 3]>, duration: u32, flags: u32) -> bool {
        self.stop_all_motion();
        if self.flags & 0x1000 != 0 {
            return false;
        }
        let last = *points.last().expect("a path has points");
        self.init_spline(last);
        let clock = self.clock;
        let s = self.spline.as_mut().expect("just made");
        s.flags = flags;
        s.start = clock;
        s.elapsed = 0;
        s.duration = duration;
        set_path(s, points);
        self.set_run_mode(flags & SPLINE_RUN != 0);
        self.start_move(true);
        if let Some(s) = self.spline.as_mut() {
            s.end = last;
        }
        true
    }

    /// `CMovement::FlushAndStopSpline` (`0x00618750`): stopped where it stands, the spline ending
    /// at `p` finished and completed.
    fn stop_spline_at(&mut self, p: [f32; 3]) {
        self.stop_all_motion();
        self.init_spline(p);
        let end = {
            let s = self.spline.as_mut().expect("just made");
            s.points.clear();
            s.segments.clear();
            s.end
        };
        self.snap_if_far(end);
        if let Some(s) = self.spline.as_mut() {
            s.elapsed = s.duration as i32;
            s.flags |= SPLINE_ARRIVED;
        }
        self.complete_spline();
    }

    /// `SetWorldFacing` (`0x007C6EB0`) with no transport: wrapped once into `[0, 2π]`.
    fn set_world_facing(&mut self, facing: f32) {
        if facing <= TWO_PI {
            let f = if facing < 0.0 {
                (d(TWO_PI) + d(facing)) as f32
            } else {
                facing
            };
            self.set_facing(f);
            return;
        }
        self.set_facing((d(facing) - d(TWO_PI)) as f32);
    }

    /// A server's move to `to` along the ground (`CGUnit_C::OnMonsterMove` `0x006018F0`, mover
    /// side): a path from where the body stands at its own speed, ending at `facing` when given.
    /// True when the body set off; false when it stopped where it stands, which the client
    /// reports as the spline done at once.
    pub fn move_to(&mut self, to: [f32; 3], facing: Option<f32>) -> bool {
        let flags = if self.flags & FLAG_WALK != 0 {
            0
        } else {
            SPLINE_RUN
        };
        let server_speed = if self.flags & FLAG_SWIMMING != 0 {
            self.swim_speed
        } else if self.flags & FLAG_WALK != 0 {
            self.walk_speed
        } else {
            self.run_speed
        };
        // The path (`0x00601D41`): the start, and the end unless within 1/36 yard of it.
        let mut path = vec![self.position];
        {
            let dx = d(to[0]) - d(self.position[0]);
            let dy = d(to[1]) - d(self.position[1]);
            let dz = d(to[2]) - d(self.position[2]);
            if (dx * dx + dz * dz) + dy * dy > d(REACHED_SQ) {
                path.push(to);
            }
        }
        if path.len() > 1 {
            // The guards (`0x00601E66` to `0x00601ECA`): the last point again, and before the
            // first the second reflected through it.
            let (p, q) = (path[0], path[1]);
            let dz = (d(q[2]) - d(p[2])) as f32;
            let mut points = vec![[
                (d(p[0]) - (d(q[0]) - d(p[0]))) as f32,
                (d(p[1]) - (d(q[1]) - d(p[1]))) as f32,
                (d(p[2]) - d(dz)) as f32,
            ]];
            points.extend_from_slice(&path);
            points.push(*path.last().expect("two points"));
            // The length (`0x00601EF4`), summed from the last chord.
            let mut length = 0.0f64;
            let mut i = points.len() - 2;
            while i > 1 {
                let (lo, hi) = (points[i - 1], points[i]);
                let (dx, dy, dz2) = (
                    d(hi[0]) - d(lo[0]),
                    d(hi[1]) - d(lo[1]),
                    d(hi[2]) - d(lo[2]),
                );
                length += ((dx * dx + dz2 * dz2) + dy * dy).sqrt();
                i -= 1;
            }
            if length > d(SIXTH) {
                let sent = if server_speed > 0.0 {
                    (length / d(server_speed) * d(THOUSAND)) as u32
                } else {
                    0
                };
                // The speed (`0x00601F3D`): the path's own when slower than four times the run.
                let mut speed = d(self.run_speed) * d(FOUR);
                if sent != 0 {
                    let path_speed = length / (f64::from(sent) * d(MS_TO_SEC));
                    if path_speed < speed {
                        speed = d(path_speed as f32);
                    }
                }
                if speed > d(TINY) {
                    // The duration (`0x00601F9F` to `0x00601FCC`), 1 ms at least.
                    let ms = round_nearest(((length / speed) * d(THOUSAND)) as f32);
                    let duration = if ms <= 1 { 1 } else { ms as u32 };
                    if self.start_spline_path(points, duration, flags) {
                        if let (Some(f), Some(s)) = (facing, self.spline.as_mut()) {
                            // SetSplineFacingAngle (`0x006188A0`).
                            s.flags |= SPLINE_FINAL_ANGLE;
                            s.facing_angle = f;
                        }
                        return true;
                    }
                }
            }
        }
        // No path (`0x0060205E`): the facing now, and the spline done at once.
        if let Some(f) = facing {
            self.set_world_facing(f);
        }
        self.stop_spline_at(to);
        false
    }

    /// `IsRising` (`0x007C5DE0`): in the air, still short of the jump's apex.
    fn rising(&self) -> bool {
        if self.flags & FLAG_FALLING == 0 || self.fall_speed == 0.0 {
            return false;
        }
        let t = (f64::from(self.fall_time) * d(MS_TO_SEC)) as f32;
        self.apex_time() > d(t)
    }

    /// Swimming on (`0x007C6E50`).
    fn start_swimming(&mut self) {
        self.flags = (self.flags & !FLAG_ON_STEP) | FLAG_SWIMMING;
        self.anchor_now(false);
        self.land();
        self.refresh_speed(false);
    }

    /// Swimming off (`0x007C6E80`): level, then a fall from rest.
    fn stop_swimming(&mut self) {
        self.flags &= 0xFFDF_FF3F;
        self.anchor_pitch = 0.0;
        self.pitch = 0.0;
        self.fall_gate();
        self.refresh_speed(false);
    }

    /// A server's knockback, as the client launches it (`0x006179C0`): swimming ends, a fall
    /// starts at `speed_z` (down positive), the world direction `(cosine, sine)` becomes the
    /// heading and direction, forward with the stop-on-landing latch, at `speed_xy`.
    pub fn knock_back(&mut self, cosine: f32, sine: f32, speed_xy: f32, speed_z: f32) {
        if self.flags & FLAG_SWIMMING != 0 {
            self.stop_swimming();
        }
        self.start_fall(speed_z);
        self.heading = [cosine, sine];
        self.direction = [cosine, sine, 0.0];
        self.flags = (self.flags & !FLAG_BACKWARD) | FLAG_STOP_ON_LAND | FLAG_FORWARD;
        self.speed = speed_xy;
    }

    /// The unit's swim decision (`CGUnit_C::UpdateSwimState` `0x006030C0`) after a tick: `depth`
    /// is the liquid's surface less the feet's z, 0 out of liquid. True when the unit splashes.
    pub fn update_swim_state(&mut self, in_liquid: bool, depth: f32) -> bool {
        if self.flags & 0x400 != 0 {
            return false;
        }
        let enter = d(self.height) * d(THREE_QUARTERS);
        let leave = (enter - d(THIRTY_SIXTH)) as f32;
        if self.flags & FLAG_SWIMMING == 0 {
            if enter < d(depth) && !self.rising() {
                self.start_swimming();
                self.apply_latches();
            }
            let splash_at = d(self.height) * d(TWO_FIFTHS);
            let now = d(depth) > splash_at;
            let before = splash_at < d(self.splash_depth);
            self.splash_depth = depth;
            return now != before;
        }
        if !in_liquid || depth < leave || depth.is_nan() {
            self.stop_swimming();
        }
        false
    }

    /// The pitch the client poses a swimmer's model with (`0x00608560`, `0x0060A110`).
    pub fn model_pitch(&self) -> f32 {
        if self.flags & FLAG_SWIMMING == 0 || self.flags & 0x3 == 0 {
            return 0.0;
        }
        (d(TWO_PI) - d(self.pitch)) as f32
    }

    /// `GetCurrentFallSpeed` (`0x007C5D70`): the vertical speed now, down positive.
    pub fn fall_speed_now(&self) -> f32 {
        let t = (d(self.fall_time as f32) * d(MS_TO_SEC)) as f32;
        gravity_integrate(&self.gravity(), t)
    }

    /// `GetCurrentSpeed` (`0x007C4C90`, walk 0).
    pub fn current_speed(&self) -> f32 {
        self.select_speed(false)
    }
}

/// `__ftol` by `fistp` under round to nearest; out of range gives `0x80000000`.
fn round_nearest(x: f32) -> i32 {
    let r = d(x).round_ties_even();
    if !(-2_147_483_648.0..=2_147_483_647.0).contains(&r) {
        return i32::MIN;
    }
    r as i32
}

/// `LocateCatmullRomByLength` (`0x00454380`): the segment and the part of it at fraction `t`.
fn locate(s: &Spline, t: f32) -> (usize, f32) {
    let n = s.points.len() - 3;
    if n == 1 {
        return (0, t);
    }
    let at = d(s.length) * d(t);
    let mut running = 0.0f32;
    let mut i = 0;
    while i < n - 1 {
        let next = d(s.segments[i]) + d(running);
        if at < next {
            break;
        }
        i += 1;
        running = next as f32;
    }
    (i, ((at - d(running)) / d(s.segments[i])) as f32)
}

/// `EvaluateCurvePosition` (`0x004541B0`), mode 0: the chord's point at `f`.
fn chord_point(s: &Spline, seg: usize, f: f32) -> [f32; 3] {
    let (a, c) = (s.points[seg + 1], s.points[seg + 2]);
    let dx = d(c[0]) - d(a[0]);
    let dy = d(c[1]) - d(a[1]);
    let dz = (d(c[2]) - d(a[2])) as f32;
    let xf = (dx * d(f)) as f32;
    [
        (d(xf) + d(a[0])) as f32,
        (dy * d(f) + d(a[1])) as f32,
        (d(dz) * d(f) + d(a[2])) as f32,
    ]
}

/// The curve's points (`0x00453360`): with more than three, each segment's length and their sum.
fn set_path(s: &mut Spline, points: Vec<[f32; 3]>) {
    s.points = points;
    s.segments.clear();
    if s.points.len() <= 3 {
        return;
    }
    let n = s.points.len() - 3;
    s.segments = (0..n)
        .map(|i| {
            let (a, c) = (s.points[i + 1], s.points[i + 2]);
            let (dx, dy, dz) = (d(c[0]) - d(a[0]), d(c[1]) - d(a[1]), d(c[2]) - d(a[2]));
            ((dz * dz + dy * dy) + dx * dx).sqrt() as f32
        })
        .collect();
    s.length = s.segments.iter().map(|&l| d(l)).sum::<f64>() as f32;
}

/// The frame at `t` (`EvaluateSplineFrame` `0x00453480`), mode 0: the unit chord as the tangent
/// (left as given for a chord under 2^-22), and the point.
fn spline_frame(s: &Spline, t: f32, tangent: &mut [f32; 3]) -> [f32; 3] {
    let t = if t < 0.0 {
        0.0
    } else if t < 1.0 {
        t
    } else {
        1.0
    };
    let (seg, frac) = locate(s, t);
    let point = chord_point(s, seg, frac);
    let (a, c) = (s.points[seg + 1], s.points[seg + 2]);
    let mut chord = [
        (d(c[0]) - d(a[0])) as f32,
        (d(c[1]) - d(a[1])) as f32,
        (d(c[2]) - d(a[2])) as f32,
    ];
    let len =
        (d(chord[0]) * d(chord[0]) + d(chord[1]) * d(chord[1]) + d(chord[2]) * d(chord[2])).sqrt();
    if len.abs() >= d(PARALLEL) {
        let inv = d(ONE) / d(len as f32);
        chord = chord.map(|v| (d(v) * inv) as f32);
    }
    *tangent = chord;
    point
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body() -> Body {
        Body::new([0.0, 0.0, 0.0], 0.0, 1000)
    }

    #[test]
    fn a_new_body_has_a_characters_speeds_and_size() {
        let b = body();
        assert_eq!(
            (b.walk_speed, b.run_speed, b.run_back_speed),
            (2.5, 7.0, 4.5)
        );
        assert_eq!((b.swim_speed, b.swim_back_speed), (4.722222, 2.5));
        assert_eq!(b.turn_rate, 3.141594);
        assert_eq!(b.radius, f32::from_bits(0x3eaa_aaab));
        assert_eq!(b.flags, 0);
        assert_eq!(b.direction, [1.0, 0.0, 0.0]);
    }

    /// Put down with no ground under it, the body falls from rest and never lands: every tick's
    /// substep gives its time back.
    #[test]
    fn a_body_put_down_falls_and_stays_where_it_is() {
        let mut b = body();
        b.reset([1.0, 2.0, 3.0], 0.5);
        assert!(b.fall_gate());
        assert_ne!(b.flags & FLAG_FALLING, 0);
        for now in (1016..3000).step_by(16) {
            assert!(b.tick(now));
        }
        assert_eq!(b.position, [1.0, 2.0, 3.0]);
        assert_ne!(b.flags & FLAG_FALLING, 0);
        assert_eq!(b.fall_speed_now(), 0.0, "the fall clock never runs");
        assert!(!b.fall_gate(), "already in the air");
    }

    /// Moving while falling latches the direction for the landing; standing, it sets the bit.
    #[test]
    fn a_start_in_the_air_is_latched_and_on_the_ground_taken() {
        let mut b = body();
        assert!(b.start_move(true));
        assert_eq!(b.flags & 0xF, FLAG_FORWARD);
        assert_eq!(b.current_speed(), 7.0);
        b.set_run_mode(false);
        assert_eq!(b.current_speed(), 2.5);
        let mut air = body();
        air.fall_gate();
        assert!(air.start_strafe(true), "no direction yet: the strafe sets");
        assert!(!air.start_move(true), "a direction held: latched");
        assert_ne!(air.flags & 0x2_0000, 0);
        assert!(
            !air.stop_strafe(),
            "in the air: the stop waits for the landing"
        );
        assert_ne!(air.flags & 0x1_0000, 0);
    }

    /// Turning in place on the ground accumulates; while falling it never moves past one tick's
    /// turn, as the failed substep hands the time back.
    #[test]
    fn a_turn_on_the_ground_runs_and_in_the_air_holds() {
        let mut b = body();
        b.start_turn(true);
        for now in (1100..=2000).step_by(100) {
            b.tick(now);
        }
        assert!((b.facing - 3.141594).abs() < 1e-4, "{}", b.facing);
        let mut air = body();
        air.fall_gate();
        air.start_turn(true);
        for now in (1100..=2000).step_by(100) {
            air.tick(now);
        }
        assert!(air.facing < 0.3, "{}", air.facing);
    }

    /// A move to a point sets off along a spline (the fall ends), is taken forward in hops each
    /// time the point runs 60 yards a second ahead, and never arrives without ground.
    #[test]
    fn a_move_to_snaps_along_its_path() {
        let mut b = body();
        b.fall_gate();
        assert!(b.move_to([10.0, 0.0, 0.0], Some(1.0)));
        assert_eq!(b.flags & FLAG_FALLING, 0);
        assert!(b.on_spline());
        assert!(
            (b.current_speed() - 7.0).abs() < 0.01,
            "{}",
            b.current_speed()
        );
        let mut now = 1000;
        let mut xs = Vec::new();
        while now < 3500 {
            now += 16;
            b.tick(now);
            xs.push(b.position[0]);
        }
        assert_eq!(xs[0], 0.0);
        let hops: Vec<f32> = xs
            .windows(2)
            .map(|w| w[1] - w[0])
            .filter(|&h| h > 0.0)
            .collect();
        assert!(hops.iter().all(|&h| (0.9..1.1).contains(&h)), "{hops:?}");
        assert!(
            (8.5..10.0).contains(&b.position[0]),
            "no arrival: {}",
            b.position[0]
        );
        assert!(b.on_spline());
        assert!(
            (b.facing).abs() < 1e-6,
            "along the path, not the end facing"
        );
    }

    #[test]
    fn a_move_to_where_it_stands_finishes_at_once_with_the_facing() {
        let mut b = body();
        assert!(!b.move_to([0.0, 0.0, 0.01], Some(-1.0)));
        assert!(!b.on_spline());
        assert!((b.facing - (TWO_PI - 1.0)).abs() < 1e-6);
    }

    #[test]
    fn a_jump_and_a_knockback_launch_a_fall() {
        let mut b = body();
        assert!(b.jump());
        assert_eq!(b.fall_speed, JUMP_SPEED);
        assert!(!b.jump(), "already in the air");
        let mut k = body();
        k.knock_back(0.0, 1.0, 5.0, -8.0);
        assert_eq!(k.flags & 0xF, FLAG_FORWARD);
        assert_ne!(k.flags & FLAG_STOP_ON_LAND, 0);
        assert_eq!((k.speed, k.fall_speed), (5.0, -8.0));
        assert_eq!(k.fall_speed_now(), -8.0);
    }

    #[test]
    fn the_speed_setters_store_only_a_change() {
        let mut b = body();
        assert!(!b.set_speed(Speed::Run, 7.0));
        assert!(b.set_speed(Speed::Run, 9.0));
        assert_eq!(b.speed_of(Speed::Run), 9.0);
        assert!(b.set_speed(Speed::Turn, 1.0));
        assert_eq!(Speed::named("swimBack"), Some(Speed::SwimBack));
        assert_eq!(Speed::named("fly"), None);
    }

    #[test]
    fn a_held_body_slides_its_clock_and_spline() {
        let mut b = body();
        assert!(b.move_to([20.0, 0.0, 0.0], None));
        let start = b.spline.as_ref().unwrap().start;
        b.hold(1500);
        assert_eq!(b.spline.as_ref().unwrap().start, start + 500);
        assert!(!b.tick(1500), "no time passed");
    }

    #[test]
    fn the_pitch_commands_act_only_while_swimming() {
        let mut b = body();
        b.start_pitch(true);
        assert_eq!(b.flags & 0xC0, 0);
        assert!(!b.update_swim_state(false, 0.0));
        assert_eq!(b.flags & FLAG_SWIMMING, 0);
        assert!(
            b.update_swim_state(true, 5.0),
            "swims, and splashes past 2/5 of its height"
        );
        assert_ne!(b.flags & FLAG_SWIMMING, 0);
        b.start_pitch(true);
        assert_eq!(b.flags & 0xC0, FLAG_PITCH_UP);
        assert!(b.stop_pitch());
    }
}
