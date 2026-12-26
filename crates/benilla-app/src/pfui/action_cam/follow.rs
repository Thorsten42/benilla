//! The follow camera (3.80.2's `0x141b59770`). With `CameraFollowOnStick` the camera turns as if a
//! stick joined it to the character: the character moves, the camera stays and turns to look at the
//! new pivot, and its pitch eases to 15 degrees down plus the slope of the movement. With
//! `CameraFollowTarget` it turns toward the locked target instead. Both are off by default. The step
//! runs after the camera's yaw and pitch channels and before the seat (`player::camera`).
//!
//! The reference's camera yaw is relative to the character's facing, so a turn of the character
//! carries the camera; here both yaws are the world's, and the character's share goes to both. A
//! snap of the character leaves the camera where it is, which the reference reaches a frame later by
//! turning its camera back.
//!
//! The adjust delay's ease from 0 belongs to a gamepad's camera stick, which benilla has none of.
//!
//! Follows ClassicAPI's `camera/AutoFollow.cpp`.

use bevy::prelude::*;

use super::view::{pitch_of, wrap, yaw_of};
use super::{Frame, EPSILON, FALLING};

/// 3.80.2's threshold for one frame's movement, squared.
const MOVE_SQ: f32 = 1.0e-4;
/// Below it the ease-in is instant.
const EASE_IN_MIN: f32 = 4.768_371_6e-7;
/// 1 over 88 degrees: a steep view weakens the yaw's turn.
const STEEP_SCALE: f32 = 0.651_088_4;
/// A turn of the character smaller than this goes to the camera.
const FACING_MIN: f32 = 9.536_743e-7;
/// The smoothed movement's rate, a second.
const MOVE_RATE: f32 = 5.0;
/// The ease a newly locked target starts from.
const NEW_LOCK_EASE: f32 = 0.75;
const FORWARD_OR_BACK: u32 = 0x3;
const STRAFE: u32 = 0xc;
/// 15 and 45 degrees.
const NEAR_BEHIND: f32 = 0.261_799_4;
const BEHIND: f32 = std::f32::consts::FRAC_PI_4;

/// A transport under the camera's subject: its guid, place and facing.
pub(crate) type Deck = (u64, Vec3, f32);

/// The selected unit when it is locked (`Target::Reason::IsLoose` false), by the soft-target feed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Lock {
    pub(crate) guid: u64,
    pub(crate) at: Vec3,
    /// The player or its pet fights.
    pub(crate) in_combat: bool,
    /// `PvpContext` of the player or `PvpUnit` of the unit.
    pub(crate) pvp: bool,
}

/// What the controller knows of the body this frame.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Body {
    /// Seconds.
    pub(crate) now: f64,
    /// The mouse turned the camera this frame (`MouseTurn`).
    pub(crate) adjusted: bool,
    /// `MayTurn` (`0x5145b0`) of our own body, which the camera follows.
    pub(crate) may_turn: bool,
    pub(crate) deck: Option<Deck>,
}

/// The camera as the step finds it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Stance {
    pub(crate) feet: Vec3,
    pub(crate) yaw: f32,
    /// The view's pitch below horizontal, the smart pivot's bias in it.
    pub(crate) pitch_down: f32,
    pub(crate) pitch_bounds: (f32, f32),
    pub(crate) face_yaw: f32,
    pub(crate) flip_yaw: f32,
    pub(crate) target_distance: f32,
    /// Mouselook, or a yaw or pitch channel in flight.
    pub(crate) busy: bool,
    /// Mouselook, strafing, moving or autorun is commanded.
    pub(crate) driven: bool,
    /// A turn key is held with no mouselook.
    pub(crate) turn_keys: bool,
    pub(crate) move_flags: u32,
}

/// What the step turns: the camera's yaw and pitch, and the character's facing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Turn {
    pub(crate) yaw: f32,
    pub(crate) pitch_down: f32,
    pub(crate) facing: f32,
}

/// The finished frame before, which this one is measured against.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Seen {
    pub(crate) feet: Vec3,
    pub(crate) pivot: Vec3,
    pub(crate) eye: Vec3,
    pub(crate) forward: Vec3,
    pub(crate) deck: Option<Deck>,
}

#[derive(Debug)]
pub(crate) struct Follow {
    last: Option<Seen>,
    /// The smoothed movement, `None` until the step's first frame.
    smoothed: Option<Vec3>,
    ease: f32,
    /// Inside the adjust delay.
    resuming: bool,
    /// The character snapped to the camera last frame.
    snapped: bool,
    lock: u64,
    adjusted: Option<f64>,
}

impl Default for Follow {
    fn default() -> Self {
        Self {
            last: None,
            smoothed: None,
            ease: 1.0,
            resuming: false,
            snapped: false,
            lock: 0,
            adjusted: None,
        }
    }
}

/// `0x142a5c180`.
fn approach(from: f32, to: f32, rate: f32, dt: f32) -> f32 {
    to - (-rate * dt).exp() * (to - from)
}

/// The share of a rate the zoom leaves: less from farther out.
fn by_distance(distance: f32) -> f32 {
    1.0 - distance.clamp(0.0, 50.0) * 0.015
}

/// One frame of the step past its gates.
struct Step<'a> {
    frame: &'a Frame,
    at: &'a Stance,
    locked: bool,
    /// The character snapped last frame.
    snapped: bool,
    travel: Vec3,
    /// Last frame's camera to its pivot.
    to_pivot: Vec3,
    forward: Vec3,
    /// The deck's turn since last frame.
    deck_turn: f32,
    dt: f32,
}

impl Follow {
    fn reset(&mut self) {
        *self = Self {
            last: self.last,
            adjusted: self.adjusted,
            ..Self::default()
        };
    }

    /// `AutoFollow::Record`: the finished frame, `None` under far sight.
    pub(super) fn record(&mut self, seen: Option<Seen>) {
        self.last = seen;
    }

    /// `AutoFollow::Update`.
    pub(super) fn step(&mut self, frame: &Frame, at: &Stance, dt: f32) -> Turn {
        let (s, body) = (&frame.settings, &frame.body);
        if body.adjusted {
            self.adjusted = Some(body.now);
        }
        let on = s.follow_on_stick || s.follow_target;
        let last = match self.last {
            Some(last) if on && !at.busy && at.target_distance.abs() >= EPSILON => last,
            _ => {
                self.reset();
                return Turn::default();
            }
        };
        let snapped = std::mem::take(&mut self.snapped);
        let lock = self.locked(frame);
        let (place, yaw) = body.deck.map_or((Vec3::ZERO, 0.0), |(_, p, y)| (p, y));
        // A changed deck stands in for last frame's, which leaves that frame its plain movement.
        let (place_then, yaw_then) = last
            .deck
            .filter(|then| body.deck.is_some_and(|now| now.0 == then.0))
            .map_or((place, yaw), |(_, p, y)| (p, y));
        let travel = match lock {
            // Toward the target at pivot height: one yard long from 2 yards out, shorter inside.
            Some(to) => {
                let v = to + (last.pivot - last.feet) - at.feet;
                let d = v.length();
                if d > EPSILON {
                    v * if d >= 2.0 { d.recip() } else { 0.5 }
                } else {
                    Vec3::ZERO
                }
            }
            // The deck's own movement is none of ours; nearer than 4 yards it counts less.
            None if s.follow_on_stick => {
                let near = (at.target_distance * 0.25).min(1.0);
                ((at.feet - place) - (last.feet - place_then)) * near
            }
            None => Vec3::ZERO,
        };
        let delay = f64::from(s.follow_adjust_delay.max(0.0));
        if self.adjusted.is_some_and(|at| body.now < at + delay) {
            self.resuming |= self.smoothed.is_none();
        } else if self.ease < 1.0 {
            self.ease = if s.follow_ease_in <= EASE_IN_MIN {
                1.0
            } else {
                (self.ease + dt / s.follow_ease_in).clamp(0.0, 1.0)
            };
        }
        let Some(before) = self.smoothed else {
            self.smoothed = Some(travel);
            return Turn::default();
        };
        let smoothed = travel - (travel - before) * (-MOVE_RATE * dt).exp();
        self.smoothed = Some(smoothed);
        if travel.length_squared() <= MOVE_SQ {
            self.resuming = false;
            return Turn::default();
        }
        let step = Step {
            frame,
            at,
            locked: lock.is_some(),
            snapped,
            travel,
            to_pivot: last.pivot - last.eye,
            forward: last.forward,
            deck_turn: yaw - yaw_then,
            dt,
        };
        let mut turn = Turn::default();
        self.turn_yaw(&step, &mut turn);
        self.turn_pitch(&step, smoothed, &mut turn);
        turn
    }

    /// `LockedTarget`: the locked target's place, in combat and out of PvP unless the settings say
    /// otherwise.
    fn locked(&mut self, frame: &Frame) -> Option<Vec3> {
        let s = &frame.settings;
        let lock = frame.lock.filter(|lock| {
            s.follow_target
                && (lock.in_combat || !s.follow_target_combat)
                && (!lock.pvp || s.follow_target_pvp)
        });
        match lock {
            Some(lock) => {
                if self.lock != lock.guid {
                    self.ease = NEW_LOCK_EASE;
                }
                self.lock = lock.guid;
            }
            None => self.lock = 0,
        }
        lock.map(|lock| lock.at)
    }

    /// `FollowYaw`.
    fn turn_yaw(&mut self, f: &Step, turn: &mut Turn) {
        let (s, at) = (&f.frame.settings, f.at);
        let speed = s.follow_yaw_speed;
        if speed <= 0.0 || f.travel.xz().length_squared() <= MOVE_SQ {
            return;
        }
        let strength = if f.locked {
            2.0
        } else {
            let along = f.forward.dot(f.travel / f.travel.length()).abs();
            1.5 * (1.0 - along) + 4.0 * along
        };
        let ahead = f.to_pivot + f.travel * (strength * speed).clamp(0.0, 100.0);
        let steep = (pitch_of(ahead).abs() * STEEP_SCALE).min(1.0);
        let mut delta = wrap(yaw_of(ahead) - yaw_of(f.to_pivot) - f.deck_turn);
        delta *= (1.0 - steep) * self.ease;
        if self.resuming && (self.ease - 1.0).abs() < EPSILON && delta.abs() < EPSILON {
            self.resuming = false;
        }
        if self.ease.abs() < EPSILON {
            return;
        }
        if f.frame.body.may_turn && at.driven {
            let behind = at.yaw - at.face_yaw;
            let mut off = wrap(behind + at.flip_yaw);
            let snap = s.follow_snap_angle.to_radians();
            let forward_or_back = at.move_flags & FORWARD_OR_BACK != 0;
            let moves = forward_or_back || at.move_flags & STRAFE != 0;
            if f.snapped || self.resuming || snap <= 0.0 || off.abs() <= snap || !moves {
                if delta * off >= 0.0 {
                    // Near the facing the camera eases back behind the character.
                    if off.abs() < NEAR_BEHIND || (off.abs() < BEHIND && forward_or_back) {
                        let rate = (by_distance(at.target_distance) * speed).max(0.0);
                        let from = wrap(behind);
                        turn.yaw += wrap(approach(from, 0.0, rate, f.dt) - from);
                    }
                } else {
                    // Turning back toward the facing, the camera takes it first.
                    let t = if off.abs() <= delta.abs() {
                        -off
                    } else {
                        delta
                    };
                    turn.yaw += t;
                    delta -= t;
                    off += t;
                }
                // The rest turns the character, which carries the camera, when no turn key fights
                // it.
                if delta.abs() >= FACING_MIN && off.abs() < BEHIND && !at.turn_keys {
                    turn.facing += delta;
                    turn.yaw += delta;
                    delta = 0.0;
                }
            } else {
                // Moving and too far off, the character snaps to the camera.
                turn.facing += off + delta;
                self.snapped = (off + delta).abs() >= EPSILON;
            }
        }
        if delta.abs() >= EPSILON {
            turn.yaw += delta;
        }
    }

    /// `FollowPitch`: toward the offset plus the slope of the smoothed movement, off while falling.
    fn turn_pitch(&self, f: &Step, mut smoothed: Vec3, turn: &mut Turn) {
        let (s, at) = (&f.frame.settings, f.at);
        if s.reduce_unexpected {
            smoothed.y = 0.0;
        }
        let speed = s.follow_pitch_speed * self.ease;
        if speed <= 0.0 || smoothed.length_squared() <= MOVE_SQ {
            return;
        }
        if at.move_flags & FALLING != 0 && f.frame.fall_speed <= crate::player::TERMINAL_VELOCITY {
            return;
        }
        // Rising toward the camera looks down less.
        let toward = smoothed.xz().dot(f.to_pivot.xz()) < 0.0;
        let sign = if smoothed.y > 0.0 && toward {
            -1.0
        } else {
            1.0
        };
        let (a, b) = at.pitch_bounds;
        let goal = (pitch_of(smoothed) * s.follow_pitch_strength.clamp(0.0, 1.0) * sign
            + s.follow_pitch_offset.to_radians())
        .clamp(a.min(b), a.max(b));
        let error = wrap(goal - at.pitch_down);
        if error.abs() <= s.follow_pitch_dead_zone.clamp(0.0, 180.0).to_radians() {
            return;
        }
        let strength = if error > 0.0 && goal > 0.0 { 4.0 } else { 3.0 };
        let rate = (strength * by_distance(at.target_distance) * speed).max(0.0);
        turn.pitch_down += wrap(approach(at.pitch_down, goal, rate, f.dt) - at.pitch_down);
    }
}

#[cfg(test)]
mod tests {
    use super::super::Settings;
    use super::*;

    const DT: f32 = 1.0 / 60.0;
    const HEIGHT: f32 = 2.0;
    const BOOM: f32 = 10.0;

    /// A camera 10 yd behind a body, driven frame by frame as the seat drives it.
    struct World {
        follow: Follow,
        frame: Frame,
        at: Stance,
        face: f32,
    }

    impl World {
        fn new(settings: Settings) -> Self {
            let mut frame = Frame {
                settings,
                ..Frame::default()
            };
            frame.body.may_turn = true;
            Self {
                follow: Follow::default(),
                frame,
                at: Stance {
                    feet: Vec3::ZERO,
                    yaw: 0.0,
                    pitch_down: 0.0,
                    pitch_bounds: (-1.5, 1.5),
                    face_yaw: 0.0,
                    flip_yaw: 0.0,
                    target_distance: BOOM,
                    busy: false,
                    driven: true,
                    turn_keys: false,
                    move_flags: 0x1,
                },
                face: 0.0,
            }
        }

        /// One frame in which the body moved by `by`.
        fn go(&mut self, by: Vec3) -> Turn {
            self.at.feet += by;
            self.at.face_yaw = self.face;
            let turn = self.follow.step(&self.frame, &self.at, DT);
            self.at.yaw += turn.yaw;
            self.at.pitch_down += turn.pitch_down;
            self.face += turn.facing;
            let pivot = self.at.feet + Vec3::Y * HEIGHT;
            let view = Quat::from_euler(EulerRot::YXZ, self.at.yaw, -self.at.pitch_down, 0.0);
            let forward = view * Vec3::NEG_Z;
            self.follow.record(Some(Seen {
                feet: self.at.feet,
                pivot,
                eye: pivot - forward * BOOM,
                forward,
                deck: self.frame.body.deck,
            }));
            self.frame.body.now += f64::from(DT);
            turn
        }

        fn many(&mut self, frames: usize, by: Vec3) {
            for _ in 0..frames {
                self.go(by);
            }
        }
    }

    fn on_stick() -> Settings {
        Settings {
            follow_on_stick: true,
            ..Settings::default()
        }
    }

    /// 7 yards a second.
    const RUN: f32 = 7.0 * DT;

    #[test]
    fn off_it_turns_nothing() {
        let mut w = World::new(Settings::default());
        w.many(30, Vec3::new(RUN, 0.0, 0.0));
        assert_eq!((w.at.yaw, w.at.pitch_down, w.face), (0.0, 0.0, 0.0));
    }

    /// Running straight away from the camera turns no yaw and settles the pitch near the offset;
    /// the dead zone keeps the last five degrees.
    #[test]
    fn a_straight_run_lowers_the_view_alone() {
        let mut w = World::new(on_stick());
        w.many(240, Vec3::new(0.0, 0.0, -RUN));
        assert!(w.at.yaw.abs() < 1.0e-4, "{}", w.at.yaw);
        let down = w.at.pitch_down.to_degrees();
        assert!((9.9..=10.5).contains(&down), "{down}");
        // Falling holds it.
        w.at.move_flags = FALLING;
        w.at.pitch_down = 0.0;
        w.many(30, Vec3::new(0.0, 0.0, -RUN));
        assert_eq!(w.at.pitch_down, 0.0);
    }

    /// Strafing to the right swings the camera to the right of its old heading, and the character
    /// with it.
    #[test]
    fn a_strafe_turns_camera_and_character() {
        let mut w = World::new(on_stick());
        w.at.move_flags = 0x8;
        w.many(60, Vec3::new(RUN, 0.0, 0.0));
        assert!(w.at.yaw < -0.2, "{}", w.at.yaw);
        assert!((w.at.yaw - w.face).abs() < 0.05, "{} {}", w.at.yaw, w.face);
    }

    /// With the camera a quarter turn off, a moving character snaps to it once and the view holds.
    #[test]
    fn a_character_far_off_snaps_to_the_camera() {
        let mut w = World::new(on_stick());
        w.at.yaw = std::f32::consts::FRAC_PI_2;
        w.go(Vec3::ZERO);
        w.go(Vec3::ZERO);
        let away = Quat::from_rotation_y(w.at.yaw) * Vec3::NEG_Z * RUN;
        let turn = w.go(away);
        assert!((turn.facing - std::f32::consts::FRAC_PI_2).abs() < 0.02);
        assert!(turn.yaw.abs() < 0.02, "{turn:?}");
        let turn = w.go(away);
        assert!(turn.facing.abs() < 0.02, "{turn:?}");
    }

    /// A deck that carries the body and turns with it turns nothing.
    #[test]
    fn a_deck_carries_the_body_with_no_turn() {
        let mut w = World::new(on_stick());
        for n in 0..60 {
            let place = Vec3::new(0.5 * n as f32, 0.0, 0.0);
            w.frame.body.deck = Some((7, place, 0.0));
            w.at.feet = place + Vec3::new(1.0, 5.0, 0.0);
            assert_eq!(w.go(Vec3::ZERO), Turn::default(), "frame {n}");
        }
    }

    /// The locked target pulls the view round while the player fights, and not in PvP by default.
    #[test]
    fn a_locked_target_is_followed_in_combat() {
        let settings = Settings {
            follow_target: true,
            ..Settings::default()
        };
        let lock = Lock {
            guid: 9,
            at: Vec3::new(20.0, 0.0, 0.0),
            in_combat: true,
            pvp: false,
        };
        let turned = |lock: Lock, settings: Settings| {
            let mut w = World::new(settings);
            w.at.driven = false;
            w.frame.lock = Some(lock);
            w.many(120, Vec3::ZERO);
            w.at.yaw
        };
        let quarter = -std::f32::consts::FRAC_PI_2;
        assert!((turned(lock, settings) - quarter).abs() < 0.1);
        let calm = Lock {
            in_combat: false,
            ..lock
        };
        assert_eq!(turned(calm, settings), 0.0);
        let always = Settings {
            follow_target_combat: false,
            ..settings
        };
        assert!(turned(calm, always) < -1.0);
        assert_eq!(turned(Lock { pvp: true, ..lock }, settings), 0.0);
        let pvp = Settings {
            follow_target_pvp: true,
            ..settings
        };
        assert!(turned(Lock { pvp: true, ..lock }, pvp) < -1.0);
    }

    /// Mouselook and a channel in flight end the step, and it starts afresh after them.
    #[test]
    fn a_busy_camera_starts_it_afresh() {
        let mut w = World::new(on_stick());
        w.at.move_flags = 0x8;
        w.many(10, Vec3::new(RUN, 0.0, 0.0));
        w.at.busy = true;
        w.frame.body.adjusted = true;
        assert_eq!(w.go(Vec3::new(RUN, 0.0, 0.0)), Turn::default());
        w.frame.body.adjusted = false;
        w.at.busy = false;
        assert_eq!(w.go(Vec3::new(RUN, 0.0, 0.0)), Turn::default());
        assert!(w.follow.resuming, "inside the adjust delay");
        assert_ne!(w.go(Vec3::new(RUN, 0.0, 0.0)), Turn::default());
    }
}
