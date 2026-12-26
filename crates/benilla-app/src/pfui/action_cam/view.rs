//! ActionCam, second part: dynamic pitch, over-shoulder with its self fade, and target focus.
//! All three turn or move the view around 1.12's solve, as the DLL hooks it
//! (`camera/Follow.cpp`): before the boom sweep, the dynamic pitch's blend (and its look-up zoom,
//! which writes the live distance) and the over-shoulder offset, which moves the pivot sideways;
//! after the eye is placed, the dynamic pitch's turn, target focus's turn and the over-shoulder
//! self fade. The turns change the view only: the eye stays where the sweep put it.
//!
//! Angles here keep the DLL's convention: a pitch is positive looking down
//! (`GetVectorPitchAngle`), the negative of Bevy's; a yaw is measured in Bevy's convention, which
//! only ever enters as a difference.
//!
//! Follows ClassicAPI's `camera/DynamicPitch.cpp`, `camera/OverShoulder.cpp`,
//! `camera/TargetFocus.cpp` and `camera/Spring.h`.

use bevy::prelude::*;

use super::{Settings, EPSILON};

/// A value and its velocity, eased by [`smooth`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Spring {
    value: f32,
    velocity: f32,
}

impl Spring {
    const fn at(value: f32) -> Self {
        Self {
            value,
            velocity: 0.0,
        }
    }
}

/// 3.80.2's critically damped spring (`SmoothCriticallyDampedFloat` `0x142a5bbd0`): within 1e-5
/// of the target, or once a step crosses it, it snaps there with no velocity.
fn smooth(s: &mut Spring, target: f32, omega: f32, dt: f32) -> bool {
    let d = s.value - target;
    if 1.0e-5 < d.abs() {
        let k = omega * dt;
        let e = 1.0 / (k * k * 0.235 * k + 1.0 + k * k * 0.48 + k);
        let t = (d * omega + s.velocity) * dt;
        let value = (t + d) * e + target;
        s.velocity = (s.velocity - t * omega) * e;
        s.value = value;
        if 0.0 < (value - target) * d {
            return false;
        }
    }
    *s = Spring::at(target);
    true
}

/// Two values eased together (`SmoothCriticallyDampedVec2` `0x142a5bcd0`).
fn smooth2(a: &mut Spring, b: &mut Spring, ta: f32, tb: f32, omega: f32, dt: f32) -> bool {
    let (da, db) = (a.value - ta, b.value - tb);
    if 1.0e-5 < da.abs().max(db.abs()) {
        let k = omega * dt;
        let e = 1.0 / (k * k * 0.235 * k + 1.0 + k * k * 0.48 + k);
        let (sa, sb) = (
            (da * omega + a.velocity) * dt,
            (db * omega + b.velocity) * dt,
        );
        a.value = (sa + da) * e + ta;
        b.value = (sb + db) * e + tb;
        a.velocity = (a.velocity - sa * omega) * e;
        b.velocity = (b.velocity - sb * omega) * e;
        if 0.0 < (a.value - ta) * da + (b.value - tb) * db {
            return false;
        }
    }
    *a = Spring::at(ta);
    *b = Spring::at(tb);
    true
}

/// `GetVectorPitchAngle` (`0x142a567e0`): the angle below horizontal of a Bevy vector.
pub(super) fn pitch_of(v: Vec3) -> f32 {
    let length = v.length();
    if length == 0.0 {
        return 0.0;
    }
    (-v.y / length).clamp(-1.0, 1.0).asin()
}

/// A Bevy vector's yaw, as `Quat::from_rotation_y(yaw) * -Z` points.
pub(super) fn yaw_of(v: Vec3) -> f32 {
    (-v.x).atan2(-v.z)
}

/// `FUN_142a5c410`: an angle wrapped into -π..π.
pub(super) fn wrap(mut a: f32) -> f32 {
    use std::f32::consts::PI;
    while a > PI {
        a -= 2.0 * PI;
    }
    while a < -PI {
        a += 2.0 * PI;
    }
    a
}

fn clamp01(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}

/// 1.12's camera field of view `[cam+0x40]` (the constructor, `0x50a707`).
const CAM_FOV: f32 = std::f32::consts::FRAC_PI_2;
/// 1.12's fade hide distance `[0x808ABC]`, the self fade's.
pub(crate) const FADE_HIDDEN: f32 = 0.002_78;

/// The smallest turn 1.12's driver and 3.80.2 apply (`0x14415b630`, as the bias test).
const MIN_ROTATION: f32 = 0.001;
/// The pitch target focus aims above the focus's position, as a share of its box height.
pub(crate) const AIM_HEIGHT: f32 = 0.6;

/// The objects target focus can aim at, found by the soft-target feed once a frame: the open
/// window's object (1.12's interaction target, `0x00B4E2D0`) and the selected unit, each with its
/// guid and, when it resolves (and the unit can be attacked), its aim point in Bevy space.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct FocusFeed {
    pub(crate) interaction: Option<(u64, Option<Vec3>)>,
    /// The selection, unless it is the player.
    pub(crate) target: Option<(u64, Option<Vec3>)>,
    /// The player has selected itself (over-shoulder's "you target yourself").
    pub(crate) self_selected: bool,
}

/// The camera's side of the view features, read in the seat.
pub(crate) struct ViewIn<'a> {
    pub(crate) settings: &'a Settings,
    pub(crate) focus: &'a FocusFeed,
    pub(crate) dt: f32,
    /// The wheel's target distance `[cam+0x1e8]`.
    pub(crate) target_distance: f32,
    pub(crate) far_sight: bool,
    pub(crate) mounted: bool,
    /// `OBJECT_FIELD_SCALE_X` of the subject.
    pub(crate) scale: f32,
}

/// The view features' state, on the camera rig.
#[derive(Debug, Default)]
pub(crate) struct ViewState {
    pitch: DynamicPitch,
    shoulder: OverShoulder,
    focus: TargetFocus,
}

impl ViewState {
    /// Before the boom sweep (`SolveLimits_h`'s `UpdateBlend` and `OverShoulder::Update`):
    /// `view_yaw` is the view's yaw, `user_down` its pitch without the pivot bias and `bias_down`
    /// the bias, both positive looking down. May write the live distance (the look-up zoom).
    /// Returns the over-shoulder offset, which moves the pivot and the eye with it.
    pub(crate) fn before_solve(
        &mut self,
        i: &ViewIn,
        view_yaw: f32,
        user_down: f32,
        bias_down: f32,
        live: &mut f32,
    ) -> Vec3 {
        let shoulder_on = OverShoulder::active(i);
        self.pitch
            .update_blend(i, user_down + bias_down, bias_down, shoulder_on, live);
        let left = Quat::from_rotation_y(view_yaw) * Vec3::NEG_X;
        self.shoulder.update(i, shoulder_on, left)
    }

    /// After the eye (`Update_h`'s `DynamicPitch::Apply` and `TargetFocus::Apply`): the view's
    /// new yaw and pitch (positive looking down), or `None` when neither turns it.
    #[allow(clippy::too_many_arguments)] // the driver's locals the two steps read
    pub(crate) fn after_solve(
        &mut self,
        i: &ViewIn,
        view_yaw: f32,
        view_down: f32,
        bias_down: f32,
        solved_height: f32,
        live: f32,
        eye: Vec3,
        feet: Vec3,
        pivot: Vec3,
    ) -> Option<(f32, f32)> {
        let user_down = if bias_down.abs() >= MIN_ROTATION {
            view_down - bias_down
        } else {
            view_down
        };
        let delta = self.pitch.delta(i, solved_height, user_down);
        let mut down = view_down;
        let pitched = delta.abs() >= MIN_ROTATION;
        if pitched {
            down = (view_down + delta).clamp(-PITCH_LIMIT, PITCH_LIMIT);
        }
        let forward = Quat::from_euler(EulerRot::YXZ, view_yaw, -down, 0.0) * Vec3::NEG_Z;
        let turn = self.focus.apply(i, forward, live, eye, feet, pivot);
        match turn {
            Some((d_yaw, d_down)) => Some((view_yaw + d_yaw, down + d_down)),
            None if pitched => Some((view_yaw, down)),
            None => None,
        }
    }

    /// `PivotBiasAllowed_h`: dynamic pitch within its cutoff turns the smart pivot off.
    pub(crate) fn disables_smart_pivot(i: &ViewIn) -> bool {
        DynamicPitch::active(i) && i.target_distance < i.settings.pitch_cutoff
    }

    /// `OverShoulder::Fade`: the self fade while over-shoulder is on, as a byte over 255;
    /// `None` leaves 1.12's. `pitch_down` is `[cam+0xf4]`, `window` 1.12's fade distance and
    /// `hidden` its hide distance.
    pub(crate) fn fade(
        i: &ViewIn,
        eye: Vec3,
        feet: Vec3,
        nearclip: f32,
        pitch_down: f32,
        window: f32,
        hidden: f32,
    ) -> Option<f32> {
        if !OverShoulder::active(i) {
            return None;
        }
        let d = eye.distance(feet) - nearclip;
        let s = clamp01((pitch_down - FADE_PITCH) * FADE_PITCH_SCALE);
        let threshold = window * FADE_FAR * s + FADE_NEAR * (1.0 - s);
        let alpha: u32 = if d < threshold {
            if d <= hidden {
                0
            } else {
                ((1.0 - (std::f32::consts::PI * d / threshold).cos()) * 0.5 * 255.0) as u32
            }
        } else {
            255
        };
        Some(alpha as f32 / 255.0)
    }
}

const PAD_EPSILON: f32 = 9.536_743e-7;
const PAD_UNSET: f32 = 2.0;
const FOV_SHARE: f32 = 0.3;
/// 5 degrees.
const MAX_DELTA: f32 = 0.087_266_46;
const MAX_DOWN_SCALE: f32 = 0.9;
/// 88 degrees.
const PITCH_LIMIT: f32 = 1.535_889_7;
const BLEND_OMEGA: f32 = 20.0;
const PAD_OMEGA: f32 = 12.0;
/// -1/70 degrees.
const LOOK_UP_SCALE: f32 = -0.818_511_1;
const LOOK_UP_NEAR: f32 = 1.0;

/// `camera/DynamicPitch.cpp`: 3.80.2's pad target `+0x3dc`, blend `+0x3e0`, pad `+0x3e8` and the
/// look-up zoom bit.
#[derive(Debug)]
struct DynamicPitch {
    pad_target: f32,
    blend: Spring,
    pad: Spring,
    look_up_zoom: bool,
}

impl Default for DynamicPitch {
    fn default() -> Self {
        Self {
            pad_target: 1.0,
            blend: Spring::default(),
            pad: Spring::at(PAD_UNSET),
            look_up_zoom: false,
        }
    }
}

impl DynamicPitch {
    /// `CGCamera_IsDynamicPitchActive` (`0x141b66500`).
    fn active(i: &ViewIn) -> bool {
        let s = i.settings;
        !s.keep_centered
            && s.dynamic_pitch != 0.0
            && i.target_distance.abs() >= EPSILON
            && !i.far_sight
    }

    /// `CGCamera_UpdateDynamicPitchBlend` (`0x141bc7bf0`); `look` is the view's pitch with the
    /// bias, positive looking down.
    fn update_blend(
        &mut self,
        i: &ViewIn,
        look: f32,
        bias_down: f32,
        shoulder_on: bool,
        live: &mut f32,
    ) {
        let mut active = Self::active(i);
        // The subject is never null here.
        if !active && self.blend.value.abs() < EPSILON {
            self.pad = Spring::at(PAD_UNSET);
            return;
        }
        if self.pad_target <= 0.0 || 1.0 <= self.pad_target {
            active = false;
        }
        smooth(
            &mut self.blend,
            if active { 1.0 } else { 0.0 },
            BLEND_OMEGA,
            i.dt,
        );
        if self.blend.value.abs() < EPSILON {
            self.pad = Spring::at(PAD_UNSET);
            return;
        }
        let desired = i.target_distance;
        let small_bias = bias_down.abs() < MIN_ROTATION;
        if small_bias
            && desired < i.settings.pitch_cutoff
            && shoulder_on
            && look < 0.0
            && !i.mounted
        {
            let up = clamp01(look * LOOK_UP_SCALE);
            let keep = (1.0 - up) * (1.0 - up);
            *live = keep * desired + (1.0 - keep) * LOOK_UP_NEAR;
            self.look_up_zoom = true;
            return;
        }
        if self.look_up_zoom && small_bias {
            self.look_up_zoom = false;
            *live = desired;
        }
    }

    /// `CGCamera_ComputeDynamicPitchDelta` (`0x141bc7eb0`): `height` is the solved pivot height,
    /// `pitch` the user pitch, positive looking down.
    fn delta(&mut self, i: &ViewIn, height: f32, pitch: f32) -> f32 {
        let mut snap = false;
        if Self::active(i) {
            snap = (self.pad.value - self.pad_target).abs() < PAD_EPSILON;
            // `RefreshPad` with the subject present.
            self.pad_target = i.settings.fov_pad;
        }
        if self.blend.value.abs() < EPSILON {
            return 0.0;
        }
        if self.pad_target < 0.0 {
            self.pad_target = 1.0;
        }
        // Deviation: the field of view is 1.12's π/2 (`[cam+0x40]`); a spyglass's zoom, which
        // scales it, is not read.
        let share = CAM_FOV * FOV_SHARE;
        let distance = i.target_distance;
        let horizontal = distance * pitch.cos();
        let vertical = -distance * pitch.sin() - height;
        // The eye-to-feet vector's pitch; its yaw is not needed.
        let feet = {
            let length = (horizontal * horizontal + vertical * vertical).sqrt();
            if length == 0.0 {
                0.0
            } else {
                (-vertical / length).clamp(-1.0, 1.0).asin()
            }
        };
        if (self.pad.value - PAD_UNSET).abs() < EPSILON {
            let top = pitch + share;
            self.pad.value = if feet <= top {
                (top - feet) / share
            } else {
                0.0
            };
        }
        if !snap || i.dt + i.dt <= (self.pad_target - self.pad.value).abs() {
            smooth(&mut self.pad, self.pad_target, PAD_OMEGA, i.dt);
        } else {
            self.pad = Spring::at(self.pad_target);
        }
        let mut delta = MAX_DELTA;
        let edge = pitch + MAX_DELTA + (1.0 - self.pad.value) * share;
        if feet < edge {
            delta = feet - edge + MAX_DELTA;
        }
        let scale = i.settings.fov_pad_down;
        let mut down = if scale < 0.0 {
            0.0
        } else if scale < MAX_DOWN_SCALE {
            scale
        } else {
            MAX_DOWN_SCALE
        };
        down *= delta;
        let mut limit = PITCH_LIMIT;
        if pitch < 0.0 {
            limit = -PITCH_LIMIT;
            down = 0.0;
        }
        let t = clamp01(pitch / limit);
        let w = (1.0 - t) * (1.0 - t);
        (w * delta + (1.0 - w) * down) * self.blend.value
    }
}

const SHOULDER_OMEGA: f32 = 30.0;
const MOUNTED_SHARE: f32 = 0.1;
/// -60 degrees.
const FADE_PITCH: f32 = -std::f32::consts::FRAC_PI_3;
/// -1/28 degrees.
const FADE_PITCH_SCALE: f32 = -2.046_278;
const FADE_FAR: f32 = 2.5;
const FADE_NEAR: f32 = 0.1;

/// `camera/OverShoulder.cpp`: 3.80.2's `+0x3f0` and its velocity.
#[derive(Debug, Default)]
struct OverShoulder {
    current: Spring,
}

impl OverShoulder {
    fn active(i: &ViewIn) -> bool {
        let s = i.settings;
        !s.keep_centered
            && !s.reduce_unexpected
            && s.over_shoulder != 0.0
            && i.target_distance.abs() >= EPSILON
            && !i.far_sight
    }

    /// `CGCamera_ApplyOverShoulderOffset` (`0x141bc81b0`): the offset along the view's left.
    fn update(&mut self, i: &ViewIn, active: bool, left: Vec3) -> Vec3 {
        if !active && self.current.value.abs() < EPSILON {
            return Vec3::ZERO;
        }
        let mut shoulder = if active {
            i.settings.over_shoulder
        } else {
            0.0
        };
        if shoulder > 0.0 {
            // The subject is our body, so "target is the player" is the selection test alone.
            if i.focus.self_selected {
                shoulder = 0.0;
            } else if i.mounted {
                shoulder *= MOUNTED_SHARE;
            }
        }
        if shoulder.abs() >= EPSILON || self.current.value.abs() >= EPSILON {
            smooth(
                &mut self.current,
                -(i.scale * shoulder),
                SHOULDER_OMEGA,
                i.dt,
            );
        }
        // The value times the view's left: a positive setting eases to the right.
        left * self.current.value
    }
}

const HOLD_FLAG: u8 = 1;
const EASE_FLAG: u8 = 2;
const NEAR_DISTANCE: f32 = 50.0;
/// 1/30 yards.
const FAR_SCALE: f32 = 0.033_333_335;
/// 60 degrees.
const YAW_FREE: f32 = std::f32::consts::FRAC_PI_3;
/// 1/120 degrees.
const YAW_SCALE: f32 = 0.477_464_82;
/// 30 degrees.
const PITCH_FREE: f32 = std::f32::consts::FRAC_PI_6;
/// 1/58 degrees.
const PITCH_SCALE: f32 = 0.987_858_3;
const REACH_SCALE: f32 = 1.5;
const MIN_REACH: f32 = 5.0;
const MIN_AIM_SQ: f32 = 0.1;
/// 20 degrees.
const SOFT_YAW: f32 = 0.349_065_84;
const SOFT_YAW_SHARE: f32 = 0.3;
const PITCH_FOV: f32 = 0.15;
const YAW_FOV: f32 = 0.25;
const FOCUS_OMEGA: f32 = 20.0;
const RELEASE_OMEGA: f32 = 15.0;
/// 0.1 degree.
const SETTLE: f32 = 0.001_745_329_2;

/// `camera/TargetFocus.cpp`: 3.80.2's `+0xa8` bits, the focus guid `+0x408` and the turn
/// `+0x3f8`/`+0x3fc` with their velocities.
#[derive(Debug, Default)]
struct TargetFocus {
    flags: u8,
    guid: u64,
    pitch: Spring,
    yaw: Spring,
}

impl TargetFocus {
    /// `Focus`: the aim point, the guid tracked for the change test (the candidate's, even when
    /// it fails) and whether the interact strengths apply.
    fn focus(i: &ViewIn) -> (Option<Vec3>, u64, bool) {
        let s = i.settings;
        let mode = !i.far_sight && i.target_distance.abs() >= EPSILON;
        if s.focus_interact && mode {
            if let Some((guid, aim)) = i.focus.interaction.filter(|(g, _)| *g != 0) {
                return (aim, guid, true);
            }
        }
        if s.keep_centered || !s.focus_enemy || !mode {
            return (None, 0, false);
        }
        match i.focus.target {
            Some((guid, aim)) if guid != 0 => (aim, guid, false),
            _ => (None, 0, false),
        }
    }

    /// `CGCamera_ApplyTargetFocus` (`0x141bc83e0`): the view's turn (yaw, pitch down), or `None`.
    fn apply(
        &mut self,
        i: &ViewIn,
        forward: Vec3,
        live: f32,
        eye: Vec3,
        feet: Vec3,
        pivot: Vec3,
    ) -> Option<(f32, f32)> {
        let (aim, guid, interact) = Self::focus(i);
        if self.flags & HOLD_FLAG == 0 && aim.is_none() {
            return None;
        }
        let yaw0 = yaw_of(forward);
        let pitch0 = pitch_of(forward);
        let (mut goal_pitch, mut goal_yaw) = (0.0, 0.0);
        if let Some(p) = aim {
            self.flags |= HOLD_FLAG;
            let mut d = p - pivot;
            let range = p.distance(feet);
            let w_distance = if NEAR_DISTANCE < range {
                1.0 - clamp01((range - NEAR_DISTANCE) * FAR_SCALE)
            } else {
                1.0
            };
            let mut w_angle = 1.0 - clamp01((wrap(yaw_of(d) - yaw0).abs() - YAW_FREE) * YAW_SCALE);
            if PITCH_FREE < pitch0 {
                w_angle *= 1.0 - clamp01((pitch0 - PITCH_FREE) * PITCH_SCALE);
            }
            let reach = (live * REACH_SCALE).max(MIN_REACH);
            let length_sq = d.length_squared();
            if reach * reach < length_sq {
                d *= reach / length_sq.sqrt();
            }
            let v = pivot + d - eye;
            if v.length_squared() < MIN_AIM_SQ {
                return None;
            }
            let s = i.settings;
            let (sp, sy) = if interact {
                (s.interact_pitch, s.interact_yaw)
            } else {
                (s.enemy_pitch, s.enemy_yaw)
            };
            let dp = wrap(pitch_of(v) - pitch0) * clamp01(sp) * w_angle * w_distance;
            let mut dy = wrap(yaw_of(v) - yaw0) * clamp01(sy) * w_angle * w_distance;
            let mut yaw_size = dy.abs();
            let (pitch_sign, yaw_sign) = (sign(dp), sign(dy));
            if SOFT_YAW < yaw_size {
                yaw_size = (yaw_size - SOFT_YAW) * SOFT_YAW_SHARE + SOFT_YAW;
                dy = yaw_sign * yaw_size;
            }
            let mut pitch = dp + pitch0;
            let mut yaw = dy + yaw0;
            let fov = CAM_FOV;
            if fov * PITCH_FOV < dp.abs() {
                pitch -= (dp.abs() - fov * PITCH_FOV) * pitch_sign;
            }
            if fov * YAW_FOV < yaw_size {
                yaw -= (yaw_size - fov * YAW_FOV) * yaw_sign;
            }
            goal_pitch = pitch - pitch0;
            goal_yaw = yaw - yaw0;
        }
        if guid != self.guid {
            self.flags |= EASE_FLAG;
            self.guid = guid;
        }
        if self.flags & EASE_FLAG != 0 {
            let omega = if aim.is_some() {
                FOCUS_OMEGA
            } else {
                RELEASE_OMEGA
            };
            smooth2(
                &mut self.pitch,
                &mut self.yaw,
                goal_pitch,
                goal_yaw,
                omega,
                i.dt,
            );
            if (goal_pitch - self.pitch.value).abs() < SETTLE
                && (goal_yaw - self.yaw.value).abs() < SETTLE
            {
                self.flags &= !EASE_FLAG;
            }
        } else {
            self.pitch = Spring::at(goal_pitch);
            self.yaw = Spring::at(goal_yaw);
        }
        if EPSILON <= self.yaw.value * self.yaw.value + self.pitch.value * self.pitch.value {
            return Some((self.yaw.value, self.pitch.value));
        }
        if aim.is_none() {
            self.flags &= !(HOLD_FLAG | EASE_FLAG);
        }
        None
    }
}

fn sign(v: f32) -> f32 {
    if v > 0.0 {
        1.0
    } else if v < 0.0 {
        -1.0
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(edit: impl FnOnce(&mut Settings)) -> Settings {
        let mut s = Settings {
            keep_centered: false,
            ..Default::default()
        };
        edit(&mut s);
        s
    }

    fn input<'a>(s: &'a Settings, focus: &'a FocusFeed) -> ViewIn<'a> {
        ViewIn {
            settings: s,
            focus,
            dt: 1.0 / 60.0,
            target_distance: 8.0,
            far_sight: false,
            mounted: false,
            scale: 1.0,
        }
    }

    /// With the defaults nothing turns or moves: the stock camera.
    #[test]
    fn the_defaults_leave_the_view_alone() {
        let s = Settings::default();
        let focus = FocusFeed {
            target: Some((7, Some(Vec3::new(3.0, 1.0, -10.0)))),
            ..Default::default()
        };
        let i = input(&s, &focus);
        let mut v = ViewState::default();
        let mut live = 8.0;
        for _ in 0..30 {
            assert_eq!(v.before_solve(&i, 0.3, 0.2, 0.0, &mut live), Vec3::ZERO);
            assert_eq!(
                v.after_solve(&i, 0.3, 0.2, 0.0, 1.8, 8.0, Vec3::Y, Vec3::ZERO, Vec3::Y),
                None
            );
        }
        assert_eq!(live, 8.0);
        assert!(!ViewState::disables_smart_pivot(&i));
        assert_eq!(
            ViewState::fade(&i, Vec3::Y, Vec3::ZERO, 0.1, 0.0, 1.8315, 0.00278),
            None
        );
    }

    /// Over-shoulder eases the pivot to the right of the view by scale x the setting, a tenth of
    /// it mounted, and none while the player has selected itself.
    #[test]
    fn over_shoulder_eases_to_the_right() {
        let s = on(|s| s.over_shoulder = 1.0);
        let focus = FocusFeed::default();
        let mut v = ViewState::default();
        let mut live = 8.0;
        let mut offset = Vec3::ZERO;
        for _ in 0..120 {
            offset = v.before_solve(&input(&s, &focus), 0.0, 0.2, 0.0, &mut live);
        }
        // Yaw 0 looks down -Z: the right is +X.
        assert!((offset - Vec3::X).length() < 1.0e-4, "{offset}");
        let mut mounted = input(&s, &focus);
        mounted.mounted = true;
        for _ in 0..120 {
            offset = v.before_solve(&mounted, 0.0, 0.2, 0.0, &mut live);
        }
        assert!((offset - Vec3::X * 0.1).length() < 1.0e-4, "{offset}");
        let me = FocusFeed {
            self_selected: true,
            ..Default::default()
        };
        for _ in 0..120 {
            offset = v.before_solve(&input(&s, &me), 0.0, 0.2, 0.0, &mut live);
        }
        assert!(offset.length() < 1.0e-4, "{offset}");
    }

    /// Dynamic pitch tilts the view at most 5 degrees and turns the smart pivot off within its
    /// cutoff.
    #[test]
    fn dynamic_pitch_tilts_the_view_a_little() {
        let s = on(|s| s.dynamic_pitch = 1.0);
        let focus = FocusFeed::default();
        let i = input(&s, &focus);
        assert!(ViewState::disables_smart_pivot(&i));
        let mut v = ViewState::default();
        let mut live = 8.0;
        let mut turned = None;
        for _ in 0..120 {
            v.before_solve(&i, 0.0, 0.2, 0.0, &mut live);
            turned = v.after_solve(&i, 0.0, 0.2, 0.0, 1.8, live, Vec3::Y, Vec3::ZERO, Vec3::Y);
        }
        let (yaw, down) = turned.expect("the view turns");
        assert_eq!(yaw, 0.0);
        assert!((down - 0.2).abs() <= MAX_DELTA + 1.0e-6, "{down}");
        assert!((down - 0.2).abs() >= MIN_ROTATION, "{down}");
    }

    /// Target focus turns the view toward an attackable target ahead and lets go when it is
    /// gone.
    #[test]
    fn target_focus_turns_toward_the_target_and_lets_go() {
        let s = on(|s| s.focus_enemy = true);
        let ahead = FocusFeed {
            target: Some((9, Some(Vec3::new(4.0, 1.5, -12.0)))),
            ..Default::default()
        };
        let mut v = ViewState::default();
        let eye = Vec3::new(0.0, 3.0, 6.0);
        let pivot = Vec3::new(0.0, 1.8, 0.0);
        let mut turned = None;
        for _ in 0..120 {
            turned = v.after_solve(
                &input(&s, &ahead),
                0.0,
                0.15,
                0.0,
                1.8,
                6.0,
                eye,
                Vec3::ZERO,
                pivot,
            );
        }
        let (yaw, _) = turned.expect("focused");
        // The target is to the right (+X): a turn to the right is a negative Bevy yaw.
        assert!(yaw < -0.01, "{yaw}");
        let gone = FocusFeed::default();
        for _ in 0..240 {
            turned = v.after_solve(
                &input(&s, &gone),
                0.0,
                0.15,
                0.0,
                1.8,
                6.0,
                eye,
                Vec3::ZERO,
                pivot,
            );
        }
        assert_eq!(turned, None);
    }

    /// The over-shoulder fade uses the eye-to-feet distance and a near threshold of 0.1 yard at
    /// ordinary pitches.
    #[test]
    fn the_shoulder_fade_starts_close_in() {
        let s = on(|s| s.over_shoulder = 1.0);
        let focus = FocusFeed::default();
        let i = input(&s, &focus);
        let far = ViewState::fade(
            &i,
            Vec3::new(0.0, 2.0, 1.0),
            Vec3::ZERO,
            0.1,
            0.2,
            1.8315,
            0.00278,
        );
        assert_eq!(far, Some(1.0));
        let near = ViewState::fade(
            &i,
            Vec3::new(0.0, 0.15, 0.0),
            Vec3::ZERO,
            0.1,
            0.2,
            1.8315,
            0.00278,
        );
        let a = near.expect("active");
        assert!(0.0 < a && a < 1.0, "{a}");
    }
}
