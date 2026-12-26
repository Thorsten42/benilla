//! ActionCam: the `ActionCam` and `pitchLimit` console commands, the vertical stabilizer and
//! head movement here, dynamic pitch, over-shoulder and target focus in [`view`], the follow camera
//! in [`follow`]. The camera's seat calls [`Rig::seat`] each frame; with the
//! defaults (`CameraKeepCharacterCentered` 1, `test_cameraHeadMovementStrength` 0) the pivot lift
//! and the eye offset stay exactly 0, so the camera is the stock one. The settings' range checks
//! are installed with the CVars (`benilla-pfui`'s `lib.rs`).
//!
//! The DLL hooks 1.12's camera solve `0x50e570`; here the same steps run in the seat
//! (`player::camera::seat_on_subject`): head movement first, then the stabilizer, whose offset
//! raises the pivot, and the head offset joins the eye offset beside the head bob.
//!
//! Follows ClassicAPI's `camera/Settings.cpp`, `camera/Stabilizer.cpp`,
//! `camera/HeadMovement.cpp`, `camera/ActionCam.cpp` and `camera/PitchLimit.cpp`.

mod collision;
mod follow;
mod view;

pub(crate) use collision::{indirect_visibility, sweep_eye_offset, Around};
pub(crate) use follow::{Body, Lock, Seen, Stance, Turn};
pub(crate) use view::{FocusFeed, ViewIn, ViewState, AIM_HEIGHT, FADE_HIDDEN};

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

use benilla_ui::script::{s_str_to_float, s_str_to_int, UiScript};
use bevy::prelude::*;

use crate::console::{ConsoleCommandApp, GAME};

/// 3.80.2's epsilon (`View.h`, `0x14415b534`).
const EPSILON: f32 = 2.384_185_8e-7;
/// 1.12's MOVEFLAG_FALLING.
const FALLING: u32 = 0x2000;
/// 1.12's MOVEFLAG_SWIMMING.
const SWIMMING: u32 = 0x20_0000;

/// The camera settings `camera/Settings.cpp` reads, each through `CVar::Factory::GetInt` or
/// `GetFloat` (Storm's integer or float of the text).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Settings {
    keep_centered: bool,
    reduce_unexpected: bool,
    z_smooth: i32,
    head_strength: f32,
    head_standing: f32,
    head_moving: f32,
    head_range_scale: f32,
    head_dead_zone: f32,
    head_first_person_damp: f32,
    head_moving_damp: f32,
    head_standing_damp: f32,
    dynamic_pitch: f32,
    fov_pad: f32,
    fov_pad_down: f32,
    pitch_cutoff: f32,
    over_shoulder: f32,
    focus_enemy: bool,
    enemy_pitch: f32,
    enemy_yaw: f32,
    focus_interact: bool,
    interact_pitch: f32,
    interact_yaw: f32,
    indirect_visibility: bool,
    indirect_offset: f32,
    follow_on_stick: bool,
    follow_yaw_speed: f32,
    follow_pitch_speed: f32,
    follow_pitch_strength: f32,
    /// Degrees, as the offset and the snap angle.
    follow_pitch_dead_zone: f32,
    follow_pitch_offset: f32,
    /// Seconds, as the ease-in.
    follow_adjust_delay: f32,
    follow_ease_in: f32,
    follow_snap_angle: f32,
    pub(crate) follow_target: bool,
    follow_target_combat: bool,
    follow_target_pvp: bool,
}

impl Default for Settings {
    /// The registered defaults.
    fn default() -> Self {
        Self {
            keep_centered: true,
            reduce_unexpected: false,
            z_smooth: 1,
            head_strength: 0.0,
            head_standing: 0.3,
            head_moving: 0.5,
            head_range_scale: 5.0,
            head_dead_zone: 0.015,
            head_first_person_damp: 20.0,
            head_moving_damp: 10.0,
            head_standing_damp: 10.0,
            dynamic_pitch: 0.0,
            fov_pad: 0.4,
            fov_pad_down: 0.25,
            pitch_cutoff: 10.0,
            over_shoulder: 0.0,
            focus_enemy: false,
            enemy_pitch: 0.4,
            enemy_yaw: 0.5,
            focus_interact: false,
            interact_pitch: 0.75,
            interact_yaw: 1.0,
            indirect_visibility: false,
            indirect_offset: 6.0,
            follow_on_stick: false,
            follow_yaw_speed: 1.0,
            follow_pitch_speed: 1.0,
            follow_pitch_strength: 0.7,
            follow_pitch_dead_zone: 5.0,
            follow_pitch_offset: 15.0,
            follow_adjust_delay: 1.0,
            follow_ease_in: 1.0,
            follow_snap_angle: 45.0,
            follow_target: false,
            follow_target_combat: true,
            follow_target_pvp: false,
        }
    }
}

impl Settings {
    /// The settings from the CVars' text; a missing CVar reads its default, as `GetInt` and
    /// `GetFloat` take one.
    pub(crate) fn read(cvar: impl Fn(&str) -> Option<String>) -> Self {
        let d = Self::default();
        let f =
            |name: &str, default: f32| cvar(name).map_or(default, |v| s_str_to_float(&v) as f32);
        let i = |name: &str, default: i32| cvar(name).map_or(default, |v| s_str_to_int(&v));
        Self {
            keep_centered: i("CameraKeepCharacterCentered", 1) != 0,
            reduce_unexpected: i("CameraReduceUnexpectedMovement", 0) != 0,
            z_smooth: i("cameraZSmooth", 1),
            head_strength: f("test_cameraHeadMovementStrength", d.head_strength),
            head_standing: f("test_cameraHeadMovementStandingStrength", d.head_standing),
            head_moving: f("test_cameraHeadMovementMovingStrength", d.head_moving),
            head_range_scale: f("test_cameraHeadMovementRangeScale", d.head_range_scale),
            head_dead_zone: f("test_cameraHeadMovementDeadZone", d.head_dead_zone),
            head_first_person_damp: f(
                "test_cameraHeadMovementFirstPersonDampRate",
                d.head_first_person_damp,
            ),
            head_moving_damp: f("test_cameraHeadMovementMovingDampRate", d.head_moving_damp),
            head_standing_damp: f(
                "test_cameraHeadMovementStandingDampRate",
                d.head_standing_damp,
            ),
            dynamic_pitch: f("test_cameraDynamicPitch", d.dynamic_pitch),
            fov_pad: f("test_cameraDynamicPitchBaseFovPad", d.fov_pad),
            fov_pad_down: f("test_cameraDynamicPitchBaseFovPadDownScale", d.fov_pad_down),
            pitch_cutoff: f(
                "test_cameraDynamicPitchSmartPivotCutoffDist",
                d.pitch_cutoff,
            ),
            over_shoulder: f("test_cameraOverShoulder", d.over_shoulder),
            focus_enemy: i("test_cameraTargetFocusEnemyEnable", 0) != 0,
            enemy_pitch: f("test_cameraTargetFocusEnemyStrengthPitch", d.enemy_pitch),
            enemy_yaw: f("test_cameraTargetFocusEnemyStrengthYaw", d.enemy_yaw),
            focus_interact: i("test_cameraTargetFocusInteractEnable", 0) != 0,
            interact_pitch: f(
                "test_cameraTargetFocusInteractStrengthPitch",
                d.interact_pitch,
            ),
            interact_yaw: f("test_cameraTargetFocusInteractStrengthYaw", d.interact_yaw),
            indirect_visibility: i("cameraIndirectVisibility", 0) != 0,
            indirect_offset: f("cameraIndirectOffset", d.indirect_offset),
            follow_on_stick: i("CameraFollowOnStick", 0) != 0,
            follow_yaw_speed: f("CameraFollowYawSpeed", d.follow_yaw_speed),
            follow_pitch_speed: f("CameraFollowPitchSpeed", d.follow_pitch_speed),
            follow_pitch_strength: f("CameraFollowPitchStrength", d.follow_pitch_strength),
            follow_pitch_dead_zone: f("CameraFollowPitchDeadZone", d.follow_pitch_dead_zone),
            follow_pitch_offset: f("CameraFollowPitchOffset", d.follow_pitch_offset),
            follow_adjust_delay: f("CameraFollowGamepadAdjustDelay", d.follow_adjust_delay),
            follow_ease_in: f("CameraFollowGamepadAdjustEaseIn", d.follow_ease_in),
            follow_snap_angle: f("CameraFollowSnapCharacterAngle", d.follow_snap_angle),
            follow_target: i("CameraFollowTarget", 0) != 0,
            follow_target_combat: i("CameraFollowTargetCombat", 1) != 0,
            follow_target_pvp: i("CameraFollowTargetPvp", 0) != 0,
        }
    }
}

/// What the layer hands the camera: the settings, mirrored once a frame by the soft-target feed
/// from the VM's CVars, and our body's head point (attachment 17), taken in `First` from last
/// frame's pose, as `GetAttachmentPosition` answers in 1.12.
#[derive(Resource, Default)]
pub(crate) struct Feed(Mutex<Fed>);

#[derive(Clone, Copy, Default)]
struct Fed {
    settings: Settings,
    head: Option<Vec3>,
    focus: FocusFeed,
    lock: Option<Lock>,
}

impl Feed {
    pub(crate) fn store_settings(&self, settings: Settings) {
        if let Ok(mut fed) = self.0.lock() {
            fed.settings = settings;
        }
    }

    /// The objects target focus can aim at, by the soft-target feed.
    pub(crate) fn store_focus(&self, focus: FocusFeed) {
        if let Ok(mut fed) = self.0.lock() {
            fed.focus = focus;
        }
    }

    /// The locked target the follow camera can turn to, by the soft-target feed.
    pub(crate) fn store_lock(&self, lock: Option<Lock>) {
        if let Ok(mut fed) = self.0.lock() {
            fed.lock = lock;
        }
    }

    fn store_head(&self, head: Option<Vec3>) {
        if let Ok(mut fed) = self.0.lock() {
            fed.head = head;
        }
    }

    fn fed(&self) -> Fed {
        self.0.lock().map(|f| *f).unwrap_or_default()
    }
}

/// One frame's inputs from our body, built by the controller.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Frame {
    settings: Settings,
    head: Option<Vec3>,
    focus: FocusFeed,
    lock: Option<Lock>,
    /// What the follow camera reads of the body, set by the controller before its seat.
    pub(crate) body: Body,
    /// `OBJECT_FIELD_SCALE_X`, 0 with no fields.
    scale: f32,
    /// `CMovement::GetCurrentFallSpeed`, positive downward.
    fall_speed: f32,
    /// Falling with a nonzero fall start speed: a jump.
    jump: bool,
    /// A move spline drives the body.
    spline: bool,
}

impl Frame {
    /// The frame from the feed and our body. `vel_y` is Bevy's vertical speed (up positive),
    /// `launch_vz` the arc's start speed, `move_flags` the mover's word.
    pub(crate) fn of(
        feed: Option<&Feed>,
        scale: Option<f32>,
        vel_y: f32,
        launch_vz: f32,
        move_flags: u32,
        spline: bool,
    ) -> Self {
        let fed = feed.map(Feed::fed).unwrap_or_default();
        Self {
            settings: fed.settings,
            head: fed.head,
            focus: fed.focus,
            lock: fed.lock,
            body: Body::default(),
            scale: scale.unwrap_or(0.0),
            fall_speed: -vel_y,
            jump: move_flags & FALLING != 0 && launch_vz != 0.0,
            spline,
        }
    }
}

/// The camera's side of a frame, read where the seat runs.
pub(crate) struct Inputs<'a> {
    pub(crate) frame: &'a Frame,
    pub(crate) dt: f32,
    /// The orbit centre: our feet.
    pub(crate) feet: Vec3,
    /// The live zoom `[cam+0xec]`.
    pub(crate) live: f32,
    /// The wheel's target distance, first person when it is 0.
    pub(crate) target_distance: f32,
    /// The pivot height channel's live value `[cam+0xfc]`.
    pub(crate) height: f32,
    /// The pivot height 1.12's solve gives, before the stabilizer's lift (dynamic pitch's).
    pub(crate) solved_height: f32,
    /// The camera's movement-command session bit `[cam+0x90] & 0x200`.
    pub(crate) moving: bool,
    pub(crate) far_sight: bool,
    pub(crate) taxi: bool,
    pub(crate) mounted: bool,
    pub(crate) move_flags: u32,
}

/// The camera's ActionCam state, on the camera rig so a new camera starts it afresh, as the
/// DLL's state follows the camera pointer.
#[derive(Default)]
pub(crate) struct Rig {
    stabilizer: Stabilizer,
    head: Head,
    view: ViewState,
    follow: follow::Follow,
    /// The follow camera's turn of the character, until the controller takes it.
    facing: f32,
    /// This frame's far sight and solved height, from [`Rig::seat`], for the view steps.
    far_sight: bool,
    solved_height: f32,
}

impl Rig {
    /// `SolveLimits_h`'s order: head movement with last frame's stabilizer offset, then the
    /// stabilizer told whether the head tracked. Returns the pivot's lift.
    pub(crate) fn seat(&mut self, i: &Inputs) -> f32 {
        self.far_sight = i.far_sight;
        self.solved_height = i.solved_height;
        let tracked = self.head.apply(i, self.stabilizer.offset);
        self.stabilizer.update(i, tracked)
    }

    /// Head movement's eye offset, added beside the head bob.
    pub(crate) fn eye(&self) -> Vec3 {
        self.head.offset
    }

    /// The view steps' inputs for this frame.
    pub(crate) fn view_in<'a>(
        &self,
        frame: &'a Frame,
        dt: f32,
        target_distance: f32,
        mounted: bool,
    ) -> ViewIn<'a> {
        ViewIn {
            settings: &frame.settings,
            focus: &frame.focus,
            dt,
            target_distance,
            far_sight: self.far_sight,
            mounted,
            scale: frame.scale,
        }
    }

    /// The follow camera's step: the camera's turn, the character's kept for
    /// [`Self::take_facing`].
    pub(crate) fn follow(&mut self, frame: &Frame, at: &Stance, dt: f32) -> Turn {
        let at = Stance {
            busy: at.busy || self.far_sight,
            ..*at
        };
        let turn = self.follow.step(frame, &at, dt);
        self.facing = turn.facing;
        turn
    }

    /// The follow camera's turn of the character this frame.
    pub(crate) fn take_facing(&mut self) -> Option<f32> {
        Some(std::mem::take(&mut self.facing)).filter(|turn| *turn != 0.0)
    }

    /// The finished frame, which the follow camera measures the next one against.
    pub(crate) fn record(&mut self, seen: Seen) {
        self.follow.record((!self.far_sight).then_some(seen));
    }

    /// The view steps' state.
    pub(crate) fn view(&mut self) -> &mut ViewState {
        &mut self.view
    }

    /// The solved pivot height [`Rig::seat`] was given.
    pub(crate) fn solved_height(&self) -> f32 {
        self.solved_height
    }
}

/// `camera/Stabilizer.cpp`: 3.80.2's `CGCamera_UpdateVerticalStabilizer` (`0x141b5a680`).
#[derive(Default)]
struct Stabilizer {
    last: Vec3,
    last_distance: f32,
    offset: f32,
    was_on: bool,
}

const STILL_SQ: f32 = 2.5e-5;
const STEADY: f32 = 0.005;
const HOLD_DISTANCE: f32 = 2.5;
const FALL_SHARE: f32 = 0.125;

impl Stabilizer {
    /// `On` with `MovementAllows`.
    fn on(i: &Inputs) -> bool {
        let s = &i.frame.settings;
        if s.keep_centered || !s.reduce_unexpected || s.z_smooth == 0 || i.far_sight {
            return false;
        }
        !i.taxi
            && i.frame.fall_speed <= crate::player::TERMINAL_VELOCITY * FALL_SHARE
            && i.move_flags & SWIMMING == 0
            && !i.frame.jump
            && !i.frame.spline
    }

    fn update(&mut self, i: &Inputs, head_tracked: bool) -> f32 {
        let mut k = 3.0f32;
        let mut min_step = 0.1f32;
        let mut low = -2.0f32;
        let mut high = 2.0f32;
        let mut on = Self::on(i);
        let live = i.live;
        if on {
            let d = i.feet - self.last;
            let still = d.x * d.x + d.y * d.y + d.z * d.z <= STILL_SQ;
            let steady = (live - self.last_distance).abs() < STEADY;
            let third_person = i.target_distance.abs() >= EPSILON;
            if third_person
                && !head_tracked
                && still
                && steady
                && HOLD_DISTANCE < live
                && i.frame.settings.z_smooth < 2
            {
                on = false;
                k = 0.0;
            } else if self.was_on {
                if third_person {
                    let near = ((live - 1.0) * 0.071_428_575).clamp(0.0, 1.0);
                    let far = 1.0 - near;
                    k = near * 0.8 + far;
                    high = far * 0.3 + near;
                    low = near * -1.5 - far * 0.45;
                    min_step = near * 0.1 + far * 0.05;
                } else {
                    low = -0.3;
                    high = 0.3;
                    k = 1.5;
                    min_step = 0.1;
                }
                if still {
                    k *= 12.0;
                    if steady {
                        min_step *= 8.0;
                    }
                } else {
                    k *= 21.0;
                }
                // The DLL's z is the height: Bevy's Y.
                self.offset -= d.y;
            }
        }
        self.was_on = on;
        if EPSILON <= k.abs() {
            let sign = if self.offset > 0.0 {
                1.0
            } else if self.offset < 0.0 {
                -1.0
            } else {
                0.0
            };
            let decayed = (-(k * i.dt)).exp() * self.offset;
            let next = if min_step * i.dt < decayed.abs() {
                decayed - sign * min_step * i.dt
            } else {
                0.0
            };
            self.offset = if next < low {
                low
            } else if next > high {
                high
            } else {
                next
            };
        }
        self.last = i.feet;
        self.last_distance = live;
        self.offset
    }
}

/// `camera/HeadMovement.cpp`: 3.80.2's rope and eye offset of `CGCamera_UpdateFollow`.
#[derive(Default)]
struct Head {
    rope: Vec3,
    offset: Vec3,
    has_height: bool,
    height: f32,
}

const MAX_SCALE: f32 = 1.5;
const MAX_SPAN: f32 = 30.0;
const MOUNTED_SHARE: f32 = 0.5;

/// The DLL's `x < 0 ? 0 : (x < 1 ? x : 1)`, which sends NaN to 1.
fn unit_clamp(x: f32) -> f32 {
    if x < 0.0 {
        0.0
    } else if x < 1.0 {
        x
    } else {
        1.0
    }
}

impl Head {
    /// `Range`: the strength fades from `r` to `r + span` yards.
    fn range(i: &Inputs) -> (f32, f32) {
        let scale = if i.frame.scale < MAX_SCALE {
            i.frame.scale
        } else {
            MAX_SCALE
        };
        let r = scale * i.frame.settings.head_range_scale;
        let mut span = r + r;
        if scale * MAX_SPAN <= span {
            span = scale * MAX_SPAN;
        }
        (r, span)
    }

    /// `CGCamera_IsHeadMovementActive` (`0x141b62b50`).
    fn active(i: &Inputs) -> bool {
        let s = &i.frame.settings;
        // `!(0 < strength)`, so a NaN strength is off as in the DLL.
        let strong = s.head_strength.partial_cmp(&0.0) == Some(std::cmp::Ordering::Greater);
        if i.far_sight || !strong || s.keep_centered {
            return false;
        }
        let (r, span) = Self::range(i);
        // `!(r + span < live)`: a NaN distance stays in range, as in the DLL.
        (r + span).partial_cmp(&i.live) != Some(std::cmp::Ordering::Less) && !i.taxi
    }

    /// `CGCamera_GetHeadMovementStrength` (`0x141b63aa0`).
    fn strength(i: &Inputs) -> f32 {
        let s = &i.frame.settings;
        let falling = i.move_flags & FALLING != 0;
        if s.head_standing.abs() < EPSILON && !i.moving && !falling {
            return 0.0;
        }
        let (r, span) = Self::range(i);
        let t = unit_clamp((i.live - r) / span);
        let mut base = s.head_strength;
        let mut k = if i.moving {
            s.head_moving
        } else {
            s.head_standing
        };
        if i.target_distance.abs() < EPSILON {
            base += base;
        }
        k *= base;
        if i.mounted {
            k *= MOUNTED_SHARE;
        }
        (1.0 - t) * unit_clamp(k)
    }

    /// `Track`: the rope follows the head point once an axis is past the dead zone. Only for
    /// our own body with its model's attachment 17 posed (1.12 has no attachment 55).
    fn track(&mut self, i: &Inputs, stabilizer: f32, height_change: f32) -> bool {
        if !Self::active(i) {
            return false;
        }
        let Some(head) = i.frame.head else {
            return false;
        };
        self.rope.y -= height_change;
        let dead_zone = i.frame.settings.head_dead_zone;
        let delta = head - i.feet - Vec3::Y * (stabilizer + i.height);
        for (rope, d) in [
            (&mut self.rope.x, delta.x),
            (&mut self.rope.y, delta.y),
            (&mut self.rope.z, delta.z),
        ] {
            let d = d - *rope;
            let size = d.abs();
            if dead_zone < size {
                let sign = if d > 0.0 {
                    1.0
                } else if d < 0.0 {
                    -1.0
                } else {
                    0.0
                };
                *rope += (size - dead_zone) * sign;
            }
        }
        true
    }

    /// `Apply`: returns whether the rope ran this frame.
    fn apply(&mut self, i: &Inputs, stabilizer: f32) -> bool {
        let height_change = if self.has_height {
            i.height - self.height
        } else {
            0.0
        };
        self.has_height = true;
        self.height = i.height;
        let tracked = self.track(i, stabilizer, height_change);
        let k = if Self::active(i) {
            Self::strength(i)
        } else {
            0.0
        };
        let s = &i.frame.settings;
        let rate = if i.target_distance.abs() < EPSILON {
            s.head_first_person_damp
        } else if i.moving {
            s.head_moving_damp
        } else {
            s.head_standing_damp
        };
        let e = (-(i.dt * rate)).exp();
        let goal = self.rope * k;
        self.offset = goal - (goal - self.offset) * e;
        tracked
    }
}

/// The pitch clamp's bound, `[0x8089d8]` (89°, its negation `[0x8089dc]`), as `pitchLimit`
/// rewrites the pair: one process-wide word, as the DLL patches the two globals.
static PITCH_LIMIT: AtomicU32 = AtomicU32::new(0);
static PITCH_LIMIT_SET: AtomicU32 = AtomicU32::new(0);

/// The pitch bounds every camera clamp reads: ±89° until `pitchLimit` sets them.
pub(crate) fn pitch_bounds(stock: f32) -> (f32, f32) {
    if PITCH_LIMIT_SET.load(Ordering::Relaxed) == 0 {
        return (-stock, stock);
    }
    let limit = f32::from_bits(PITCH_LIMIT.load(Ordering::Relaxed));
    (-limit, limit)
}

/// `pitchLimit <degrees>`'s bound: Storm's float of the text times 4.3.4's own constant, with
/// no validation (a bare `pitchLimit` locks the camera level).
fn pitch_limit_of(args: &str) -> f32 {
    s_str_to_float(args) as f32 * 0.017_453_292
}

// Deviation: a saved view's pitch check (`check_camera_pitch`, `0x50b380`) keeps ±89°, where the
// DLL's rewritten globals move it too; every camera clamp follows the new bounds.
fn pitch_limit(_world: &mut World, args: &str) -> Vec<String> {
    PITCH_LIMIT.store(pitch_limit_of(args).to_bits(), Ordering::Relaxed);
    PITCH_LIMIT_SET.store(1, Ordering::Relaxed);
    Vec::new()
}

const ACTION_CAM_CVARS: [&str; 6] = [
    "test_cameraDynamicPitch",
    "test_cameraOverShoulder",
    "test_cameraTargetFocusEnemyEnable",
    "test_cameraTargetFocusInteractEnable",
    "test_cameraHeadMovementStrength",
    "nameplateOtherAtBase",
];

type Row = (&'static str, &'static str, [Option<&'static str>; 6]);

/// 3.80.2's table (`0x144592f80`), as `camera/ActionCam.cpp` has it.
const ACTION_CAM_ROWS: [Row; 13] = {
    const N: Option<&str> = None;
    const fn s(v: &'static str) -> Option<&'static str> {
        Some(v)
    }
    [
        (
            "default",
            "Default ActionCam settings",
            [s("0"), s("0"), s("0"), s("0"), s("0"), s("0")],
        ),
        (
            "on",
            "ActionCam",
            [s("1"), s("1"), s("0"), s("1"), s("1"), s("0")],
        ),
        (
            "off",
            "Disable action cam features",
            [s("0"), s("0"), s("0"), s("0"), s("0"), s("0")],
        ),
        (
            "basic",
            "Basic ActionCam",
            [s("1"), s("0"), s("0"), s("0"), s("0"), s("0")],
        ),
        (
            "full",
            "All action cam features on",
            [s("1"), s("1"), s("1"), s("1"), s("1"), s("0")],
        ),
        (
            "focusOff",
            "disable target focusing",
            [N, N, s("0"), s("0"), N, N],
        ),
        (
            "focusInteract",
            "enable interact target focusing",
            [N, N, s("0"), s("1"), N, N],
        ),
        (
            "focusEnemy",
            "enable enemy target focusing",
            [N, N, s("1"), s("0"), N, N],
        ),
        (
            "focusAll",
            "enable all target focusing",
            [N, N, s("1"), s("1"), N, N],
        ),
        ("headMove", "enable head movement", [N, N, N, N, s("1"), N]),
        (
            "lowHeadMove",
            "enable head movement only while moving",
            [N, N, N, N, s("0.5"), N],
        ),
        (
            "noHeadMove",
            "disable head movement",
            [N, N, N, N, s("0"), N],
        ),
        (
            "heavyHeadMove",
            "heavy head movement",
            [N, N, N, N, s("2"), N],
        ),
    ]
};

/// `ActionCam [option]`: the row named case-blind sets its CVars (a CVar that does not exist is
/// skipped) and prints its line; anything else prints the syntax, rows last to first.
fn action_cam(world: &mut World, args: &str) -> Vec<String> {
    let row = (!args.is_empty())
        .then(|| {
            ACTION_CAM_ROWS
                .iter()
                .find(|(name, ..)| name.eq_ignore_ascii_case(args))
        })
        .flatten();
    if let Some((name, description, values)) = row {
        if let Some(mut script) = world.get_non_send_mut::<UiScript>() {
            for (cvar, value) in ACTION_CAM_CVARS.iter().zip(values) {
                if let Some(value) = value {
                    if script.cvar(cvar).is_some() {
                        script.set_cvar_engine(cvar, value);
                    }
                }
            }
        }
        return vec![format!("ACTION Camera set to '{name}' - '{description}'")];
    }
    let mut lines = vec![
        "========================================".to_string(),
        "Syntax: ActionCam [option]".to_string(),
        "Action Camera [option] options:".to_string(),
    ];
    lines.extend(
        ACTION_CAM_ROWS
            .iter()
            .rev()
            .map(|(name, description, _)| format!("{name:>12} - {description}")),
    );
    lines
}

/// Our body's attachment 17 at the start of the frame: last frame's propagated pose, which is
/// what 1.12's `GetAttachmentPosition` answers before the frame's scene pass.
fn capture_head(
    feed: Res<Feed>,
    me: Query<Entity, With<crate::net::SelfPlayer>>,
    attach: crate::entities::AttachPoints,
) {
    const PIVOT_ATTACHMENT: u16 = 17;
    feed.store_head(
        me.single()
            .ok()
            .and_then(|e| attach.posed(e, PIVOT_ATTACHMENT)),
    );
}

pub(super) fn register(app: &mut App) {
    app.init_resource::<Feed>()
        .add_systems(First, capture_head)
        .console_command("ActionCam", GAME, None, action_cam)
        .console_command("pitchLimit", GAME, None, pitch_limit);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(settings: Settings) -> Frame {
        Frame {
            settings,
            head: None,
            scale: 1.0,
            ..Default::default()
        }
    }

    fn inputs<'a>(frame: &'a Frame, feet: Vec3, live: f32) -> Inputs<'a> {
        Inputs {
            frame,
            dt: 1.0 / 60.0,
            feet,
            live,
            target_distance: live,
            height: 1.8,
            solved_height: 1.8,
            moving: false,
            far_sight: false,
            taxi: false,
            mounted: false,
            move_flags: 0,
        }
    }

    /// With the defaults both offsets stay exactly 0 through any motion: the stock camera.
    #[test]
    fn the_defaults_leave_the_camera_untouched() {
        let f = Frame {
            head: Some(Vec3::new(0.3, 2.0, 0.1)),
            ..frame(Settings::default())
        };
        let mut rig = Rig::default();
        for n in 0..120 {
            let feet = Vec3::new(n as f32 * 0.1, (n as f32 * 0.3).sin(), 0.0);
            let lift = rig.seat(&inputs(&f, feet, 8.0));
            assert_eq!(lift.to_bits(), 0.0f32.to_bits());
            assert_eq!(rig.eye(), Vec3::ZERO);
        }
    }

    fn on() -> Settings {
        Settings {
            keep_centered: false,
            reduce_unexpected: true,
            ..Settings::default()
        }
    }

    /// A step up is taken off the offset, so the pivot lags it, then the offset decays to 0.
    #[test]
    fn the_stabilizer_lags_a_step_and_settles() {
        let f = frame(on());
        let mut s = Stabilizer::default();
        let i = inputs(&f, Vec3::ZERO, 8.0);
        s.update(&i, false);
        s.update(&i, true);
        let up = Vec3::new(0.0, 0.5, 0.0);
        let lift = s.update(&inputs(&f, up, 8.0), true);
        assert!(lift < -0.3 && lift > -0.5, "{lift}");
        let mut last = lift;
        for _ in 0..240 {
            last = s.update(&inputs(&f, up, 8.0), true);
        }
        assert_eq!(last, 0.0);
    }

    /// `cameraZSmooth` 1 holds the offset while body and zoom are still past 2.5 yd.
    #[test]
    fn the_stabilizer_holds_when_still() {
        let f = frame(on());
        let mut s = Stabilizer {
            offset: -0.4,
            last_distance: 8.0,
            ..Default::default()
        };
        let held = s.update(&inputs(&f, Vec3::ZERO, 8.0), false);
        assert_eq!(held, -0.4);
    }

    /// Swimming, a jump or a taxi turn it off: the offset decays at the default rate.
    #[test]
    fn the_stabilizer_is_off_in_the_water() {
        let f = frame(on());
        let mut i = inputs(&f, Vec3::ZERO, 8.0);
        i.move_flags = SWIMMING;
        assert!(!Stabilizer::on(&i));
        i.move_flags = 0;
        i.taxi = true;
        assert!(!Stabilizer::on(&i));
        let jump = Frame { jump: true, ..f };
        assert!(!Stabilizer::on(&inputs(&jump, Vec3::ZERO, 8.0)));
    }

    /// The rope follows the head past the dead zone, and the eye eases toward strength × rope.
    #[test]
    fn head_movement_follows_the_head_point() {
        let settings = Settings {
            keep_centered: false,
            head_strength: 1.0,
            ..Settings::default()
        };
        let f = Frame {
            head: Some(Vec3::new(0.2, 1.8 + 0.1, 0.0)),
            ..frame(settings)
        };
        let mut rig = Rig::default();
        for _ in 0..600 {
            rig.seat(&inputs(&f, Vec3::ZERO, 3.0));
        }
        let rope = rig.head.rope;
        assert!((rope.x - (0.2 - 0.015)).abs() < 1e-4, "{rope}");
        assert!((rope.y - (0.1 - 0.015)).abs() < 1e-4, "{rope}");
        // Standing at 3 yd of a 5..15 fade: strength 0.3, full.
        let eye = rig.eye();
        assert!((eye.x - rope.x * 0.3).abs() < 1e-4, "{eye}");
    }

    /// Past `r + span` (scale 1: 5 + 10 yd) head movement is off.
    #[test]
    fn head_movement_ends_past_its_range() {
        let settings = Settings {
            keep_centered: false,
            head_strength: 1.0,
            ..Settings::default()
        };
        let f = frame(settings);
        assert!(Head::active(&inputs(&f, Vec3::ZERO, 15.0)));
        assert!(!Head::active(&inputs(&f, Vec3::ZERO, 15.5)));
    }

    #[test]
    fn pitch_limit_takes_degrees() {
        assert!((pitch_limit_of("45") - std::f32::consts::FRAC_PI_4).abs() < 1e-6);
        assert_eq!(pitch_limit_of(""), 0.0);
    }

    #[test]
    fn the_syntax_lists_the_rows_last_to_first() {
        let mut world = World::new();
        let lines = action_cam(&mut world, "nonsense");
        assert_eq!(lines[1], "Syntax: ActionCam [option]");
        assert_eq!(lines[3], "heavyHeadMove - heavy head movement");
        assert_eq!(lines[15], "     default - Default ActionCam settings");
        assert_eq!(
            action_cam(&mut world, "HEADMOVE"),
            vec!["ACTION Camera set to 'headMove' - 'enable head movement'".to_string()]
        );
    }
}
