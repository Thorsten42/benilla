//! ClassicAPI's camera centring and held swim commands, read off the interface once a frame and put
//! to work. `CenterCamera()` ([`benilla_ui::script::pfui_host::camera_center`]) arms the camera's own
//! pitch and yaw channels ([`super::camera_view::center`]), so the ease is the one the camera's
//! auto-return and views use. A held ascend or descend command moves the swimmer
//! ([`super::swim_hold`]).
//!
//! Follows ClassicAPI's `camera/Center.cpp` and `input/Swim.cpp`.

use benilla_ui::script::{
    pfui_host::{
        camera_center,
        swim_commands::{self, SwimCommands},
    },
    UiScript,
};
use bevy::prelude::*;

use super::camera::{CameraControl, FlyCam, FollowConfig};
use super::swim_hold::{self, SwimHold};
use super::Player;
use crate::bindings::BindingsState;

/// A `CenterCamera()` call's ask, before the frame's camera step.
fn center_camera(
    script: Option<NonSend<UiScript>>,
    player: Res<Player>,
    config: Res<FollowConfig>,
    mut rig: ResMut<CameraControl>,
    cams: Query<&FlyCam>,
) {
    if !script.is_some_and(|script| camera_center::take(script.lua())) {
        return;
    }
    if let Ok(cam) = cams.single() {
        super::camera_view::center(&mut rig, cam, player.facing(), &config);
    }
}

/// The held swim commands' frame.
pub(super) fn hold_swim(
    script: Option<NonSend<UiScript>>,
    mover: Query<(), With<crate::net::ActiveMover>>,
    mut binds: ResMut<BindingsState>,
    mut player: ResMut<Player>,
    mut state: ResMut<SwimHold>,
) {
    let held = script.map_or_else(SwimCommands::default, |script| {
        swim_commands::held(script.lua())
    });
    if held == SwimCommands::default() && state.idle() {
        return;
    }
    let has_mover = player.active && !mover.is_empty();
    swim_hold::step(held, has_mover, &mut binds, &mut player, &mut state);
}

pub(crate) fn register(app: &mut App) {
    app.init_resource::<SwimHold>().add_systems(
        Update,
        (center_camera, hold_swim)
            .chain()
            .in_set(super::WorldMouse)
            .after(super::camera::focus_on_look_edges)
            .before(super::press::press_commands)
            .run_if(not(resource_exists::<crate::run_mode::CaptureMode>))
            .in_set(crate::client_state::InWorldGated),
    );
}
