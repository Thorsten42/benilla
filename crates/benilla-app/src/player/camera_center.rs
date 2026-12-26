//! ClassicAPI's `CenterCamera()` at work ([`benilla_ui::script::pfui_host::camera_center`]): the
//! camera's own pitch and yaw channels armed ([`super::camera_view::center`]), so the ease is the
//! one the camera's auto-return and views use, before the frame's camera step.
//!
//! Follows ClassicAPI's `camera/Center.cpp`.

use benilla_ui::script::{pfui_host::camera_center, UiScript};
use bevy::prelude::*;

use super::camera::{CameraControl, FlyCam, FollowConfig};
use super::Player;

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

pub(crate) fn register(app: &mut App) {
    app.add_systems(
        Update,
        center_camera
            .in_set(super::WorldMouse)
            .after(super::camera::focus_on_look_edges)
            .before(super::press::press_commands)
            .run_if(not(resource_exists::<crate::run_mode::CaptureMode>))
            .in_set(crate::client_state::InWorldGated),
    );
}
