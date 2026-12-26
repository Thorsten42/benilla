//! A held ascend or descend command at work on the swimmer
//! ([`benilla_ui::script::pfui_host::swim_commands`]). 1.12 has no climb or sink of its own, and its
//! servers allow a change of height only under a move flag, so it goes as pitch and forward: with no
//! move key straight up or down, with forward 45 degrees up or down, with backward 45 degrees back
//! and up or down. Forward is pressed through the bindings while no input moves the swimmer; a climb
//! that meets the surface jumps out, once a swim. When the command goes, or the mover leaves the
//! water, the forward goes up and the pitch found at the start comes back.
//!
//! The pitch is held where the mover reads it ([`keep_pitch`]), since the mouse look's hand-off and
//! the camera's levelling write it every frame.
//!
//! Follows ClassicAPI's `input/Swim.cpp`.

use std::f32::consts::{FRAC_PI_2, FRAC_PI_4};

use benilla_ui::script::pfui_host::swim_commands::SwimCommands;
use benilla_ui::script::{BindingInput, FiredInput, HeldInput};
use bevy::prelude::*;

use super::camera::follow_cmd as bit;
use super::Player;
use crate::bindings::{BindingsState, Input};

/// The mover's skin (`[0x8026c0]`): a resting swimmer lies within it of the rest line.
const SKIN: f32 = 1.0 / 720.0;

#[derive(Resource, Debug, Default, PartialEq)]
pub(crate) struct SwimHold {
    /// The held forward is this module's.
    owns_forward: bool,
    /// The pitch to give back.
    restore: Option<f32>,
    /// This swim's climb has jumped out.
    surfaced: bool,
}

impl SwimHold {
    /// Nothing is pressed and nothing waits to be given back.
    pub(super) fn idle(&self) -> bool {
        !self.owns_forward && self.restore.is_none()
    }
}

/// +1 climbing, -1 sinking, 0 for neither command or both.
fn vertical(held: SwimCommands) -> i8 {
    i8::from(held.ascend) - i8::from(held.descend)
}

/// The forward axis of the input tick (`0x514da0`): autorun, forward unless it is ours and both
/// mouse buttons, less backward.
fn forward_axis(word: u32, own_forward: bool) -> i32 {
    let on = |bits: u32| i32::from(word & bits == bits);
    let both = bit::RIGHT_MOUSE | bit::LEFT_MOUSE;
    on(bit::AUTORUN) + i32::from(!own_forward) * on(bit::FORWARD) + on(both) - on(bit::BACKWARD)
}

/// The mover pitch, up positive, of a climb (+1) or a sink (-1) under a forward axis.
fn climb_pitch(vertical: i8, axis: i32) -> f32 {
    let up = match axis.signum() {
        1 => FRAC_PI_4,
        -1 => -FRAC_PI_4,
        _ => FRAC_PI_2,
    };
    up * f32::from(vertical)
}

/// `CGUnit_C::SetPitch` (`0x7c6f70`): the pitch, the pitch keys' bits cleared, and the set offered
/// to the send.
fn set_pitch(player: &mut Player, pitch: f32) {
    player.mover_pitch = pitch.clamp(-FRAC_PI_2, FRAC_PI_2);
    player.pitch_keys = None;
    player.set_pitch_due = true;
}

/// The mover's seam, after every other writer of the pitch: a swimmer held to one keeps it.
pub(super) fn keep_pitch(player: &mut Player, swimming: bool) {
    let Some(pitch) = player.held_pitch.filter(|_| swimming) else {
        return;
    };
    if (player.mover_pitch - pitch).abs() > 1.0e-4 {
        set_pitch(player, pitch);
    }
}

/// The swimmer lies at the surface: its depth is under the rest line's by less than the skin.
fn at_surface(player: &Player) -> bool {
    player.liquid_surface.is_some_and(|surface| {
        surface - player.pos.y < super::swim::swim_enter_depth(player.collision_height.0) + SKIN
    })
}

fn press_forward(binds: &mut BindingsState, state: &mut SwimHold, press: bool) {
    let forward = HeldInput::MoveForward;
    binds.apply_unhosted(if press {
        BindingInput::Start(forward)
    } else {
        BindingInput::Stop(forward)
    });
    state.owns_forward = press;
}

/// The frame's step, ahead of the movement tick, which takes the forward and the jump it presses:
/// `held` are the commands held now, `has_mover` whether the player drives a body.
pub(super) fn step(
    held: SwimCommands,
    has_mover: bool,
    binds: &mut BindingsState,
    player: &mut Player,
    state: &mut SwimHold,
) {
    let swimming = has_mover && player.swimming;
    if !swimming {
        state.surfaced = false;
    }
    let vertical = vertical(held);
    if vertical == 0 || !swimming {
        if state.owns_forward {
            press_forward(binds, state, false);
        }
        if let Some(pitch) = state.restore.take() {
            player.held_pitch = None;
            if has_mover {
                set_pitch(player, pitch);
            }
        }
        return;
    }
    let word = super::input_control_word(binds, player);
    let axis = forward_axis(word, state.owns_forward);
    if state.restore.is_none() {
        state.restore = Some(player.mover_pitch);
    }
    player.held_pitch = Some(climb_pitch(vertical, axis));
    if axis == 0 {
        if !state.owns_forward || !binds.pressed(Input::MoveForward) {
            press_forward(binds, state, true);
        }
    } else if state.owns_forward {
        press_forward(binds, state, false);
    }
    if vertical > 0 && !state.surfaced && at_surface(player) {
        state.surfaced = true;
        binds.apply_unhosted(BindingInput::Fire(FiredInput::Jump));
    }
}

#[cfg(test)]
#[path = "swim_hold_tests.rs"]
mod tests;
