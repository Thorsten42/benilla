//! ActionCam's collision steps after 1.12's boom: indirect visibility and the eye-offset sweep.
//!
//! After its boom, 3.80.2's solver (`CGCamera_SolveCollision`) looks for the camera around an
//! obstacle when `cameraIndirectVisibility` is on (`CGCamera_ProbeIndirectVisibility`), and
//! sweeps the part of the over-shoulder offset its boom took away, with head movement's offset,
//! sideways from the eye. benilla's boom is one sweep from the head to the shouldered seat, which
//! shortens boom and shoulder alike (3.80.2's steps 1 and 4); these are its steps 3 and 5.
//!
//! Follows ClassicAPI's `camera/Collision.cpp`.

use bevy::math::Vec3;

use super::Frame;

const MIN_EXTENT: f32 = 0.001;
const MIN_OFFSET_SQ: f32 = 1.000_000_1e-6;
/// `0x3e4ccd0d`.
const PROBE_MARGIN: f32 = 0.2;
const PROBE_MIN_UP: f32 = 2.5;
const PROBE_LOW: f32 = 0.833_333_3;
/// A probe must beat the solve by a yard.
const PROBE_GAIN: f32 = 1.0;
/// 1.12's camera back-off (`0x808a00`), a ninth of a yard.
pub(crate) const BACKOFF: f32 = 1.0 / 9.0;

/// One camera sweep from a point along a movement: the distance to the first hit, `None` when
/// the movement is clear.
pub(crate) type Sweep<'a> = &'a dyn Fn(Vec3, Vec3) -> Option<f32>;

/// The probe's two legs for one start point (`FUN_141b5d8e0`): from `top` to `start` (pulled back
/// short of a hit), then from there to `eye` and a margin past it. The trial eye's distance from
/// `top` when both are clear.
fn probe(sweep: Sweep, top: Vec3, mut start: Vec3, eye: Vec3) -> Option<f32> {
    let v = start - top;
    let length = v.length();
    if length < MIN_EXTENT {
        return None;
    }
    let dir = v / length;
    if let Some(reach) = sweep(top, v) {
        if reach <= PROBE_MARGIN {
            return None;
        }
        start = top + dir * (reach - PROBE_MARGIN);
    }
    let w = eye - start;
    let leg = w.length();
    if leg < MIN_EXTENT {
        return None;
    }
    if sweep(start, w + w / leg * PROBE_MARGIN).is_some() {
        return None;
    }
    Some((eye - top).length())
}

/// Where the indirect-visibility probes look from, for one frame.
pub(crate) struct Around {
    /// The subject's feet.
    pub(crate) feet: Vec3,
    /// The pivot height above the feet.
    pub(crate) height: f32,
    /// The trial eye at the live distance, with the shoulder.
    pub(crate) eye: Vec3,
    /// The camera's left and up rows.
    pub(crate) left: Vec3,
    pub(crate) up: Vec3,
    /// The wheel's live distance and the one the boom solved.
    pub(crate) live: f32,
    pub(crate) solved: f32,
}

/// `CGCamera_ProbeIndirectVisibility`: after a boom hit, four probes start beside the subject
/// (above, left, right, low); the first with both legs clear whose distance beats the solved one
/// by a yard sets the distance. `None` when the switch is off or no probe gets through.
pub(crate) fn indirect_visibility(frame: &Frame, sweep: Sweep, at: &Around) -> Option<f32> {
    let settings = &frame.settings;
    if !settings.indirect_visibility || at.live - at.solved < PROBE_GAIN {
        return None;
    }
    let offset = settings.indirect_offset;
    let side = offset + frame.scale;
    let top = at.feet + Vec3::Y * at.height;
    // Deviation: 1.12's vertical head-room probe (`0x50e6bd`), whose bit skips the upward probe
    // under a ceiling, is not built, so the upward probe always runs; its first leg stops at the
    // ceiling anyway.
    for i in 0..4 {
        let start = match i {
            0 => at.feet + at.up * offset + Vec3::Y * at.height.max(PROBE_MIN_UP),
            1 => at.feet + at.left * side,
            2 => at.feet - at.left * side,
            _ if at.height > PROBE_LOW => at.feet + Vec3::Y * PROBE_LOW,
            _ => continue,
        };
        if let Some(distance) = probe(sweep, top, start, at.eye) {
            if at.solved + PROBE_GAIN < distance {
                return Some(distance);
            }
        }
    }
    None
}

/// 3.80.2's step 5: the eye offset (the shoulder the boom took away plus head movement's offset)
/// swept from the eye, extended by the back-off, which comes off again after the sweep.
pub(crate) fn sweep_eye_offset(sweep: Sweep, eye: Vec3, offset: Vec3) -> Vec3 {
    let length_sq = offset.length_squared();
    if length_sq <= MIN_OFFSET_SQ {
        return offset;
    }
    let length = length_sq.sqrt();
    let mut extent = length + BACKOFF;
    let mut v = offset * (extent / length);
    if let Some(hit) = sweep(eye, v) {
        let t = (hit / extent).clamp(0.0, 1.0);
        v *= t;
        extent *= t;
    }
    if extent <= MIN_EXTENT {
        Vec3::ZERO
    } else {
        v * ((extent - BACKOFF).max(0.0) / extent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(on: bool) -> Frame {
        let mut f = Frame::default();
        f.settings.indirect_visibility = on;
        f.scale = 1.0;
        f
    }

    /// A wall in the plane `z = 0` between the eye (z > 0) and the subject (z < 0), from
    /// `x = -1` to `x = 1` and up to `y = 3`: a pillar the side probes go round.
    fn pillar(from: Vec3, movement: Vec3) -> Option<f32> {
        let to = from + movement;
        if (from.z < 0.0) == (to.z < 0.0) {
            return None;
        }
        let t = -from.z / movement.z;
        let p = from + movement * t;
        (p.x.abs() <= 1.0 && p.y <= 3.0).then(|| t * movement.length())
    }

    fn around() -> Around {
        Around {
            feet: Vec3::new(0.0, 0.0, -2.0),
            height: 1.8,
            eye: Vec3::new(0.0, 1.8, 10.0),
            left: Vec3::NEG_X,
            up: Vec3::Y,
            live: 12.0,
            solved: 1.5,
        }
    }

    #[test]
    fn the_switch_off_keeps_the_solved_distance() {
        assert_eq!(indirect_visibility(&frame(false), &pillar, &around()), None);
    }

    #[test]
    fn a_probe_around_the_pillar_restores_the_distance() {
        let d = indirect_visibility(&frame(true), &pillar, &around()).expect("a probe gets round");
        assert!((d - 12.0).abs() < 1.0e-4, "{d}");
    }

    #[test]
    fn a_wall_with_no_way_round_keeps_the_solved_distance() {
        let wall = |from: Vec3, movement: Vec3| {
            let to = from + movement;
            ((from.z < 0.0) != (to.z < 0.0)).then(|| -from.z / movement.z * movement.length())
        };
        assert_eq!(indirect_visibility(&frame(true), &wall, &around()), None);
    }

    #[test]
    fn the_eye_offset_stops_short_of_a_wall() {
        // A wall at x = 0.5 to the eye's side; the offset reaches one yard that way.
        let wall = |from: Vec3, movement: Vec3| {
            let to = from + movement;
            (from.x < 0.5 && to.x >= 0.5).then(|| (0.5 - from.x) / movement.x * movement.length())
        };
        let kept = sweep_eye_offset(&wall, Vec3::ZERO, Vec3::X);
        assert!((kept.x - (0.5 - BACKOFF)).abs() < 1.0e-5, "{kept:?}");
        let clear = sweep_eye_offset(&|_, _| None, Vec3::ZERO, Vec3::X);
        assert!((clear.x - 1.0).abs() < 1.0e-5, "{clear:?}");
    }
}
