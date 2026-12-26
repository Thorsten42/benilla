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

use benilla_ui::script::pfui_host::swim_commands::{self, SwimCommands};
use benilla_ui::script::{BindingInput, FiredInput, HeldInput, UiScript};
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

/// The frame's step, ahead of the movement tick, which takes the forward and the jump it presses.
fn hold(
    script: Option<NonSend<UiScript>>,
    mover: Query<(), With<crate::net::ActiveMover>>,
    mut binds: ResMut<BindingsState>,
    mut player: ResMut<Player>,
    mut state: ResMut<SwimHold>,
) {
    let held = script.map_or_else(SwimCommands::default, |script| {
        swim_commands::held(script.lua())
    });
    if held == SwimCommands::default() && !state.owns_forward && state.restore.is_none() {
        return;
    }
    let has_mover = player.active && !mover.is_empty();
    let swimming = has_mover && player.swimming;
    if !swimming {
        state.surfaced = false;
    }
    let vertical = vertical(held);
    if vertical == 0 || !swimming {
        if state.owns_forward {
            press_forward(&mut binds, &mut state, false);
        }
        if let Some(pitch) = state.restore.take() {
            player.held_pitch = None;
            if has_mover {
                set_pitch(&mut player, pitch);
            }
        }
        return;
    }
    let word = super::input_control_word(&binds, &player);
    let axis = forward_axis(word, state.owns_forward);
    if state.restore.is_none() {
        state.restore = Some(player.mover_pitch);
    }
    player.held_pitch = Some(climb_pitch(vertical, axis));
    if axis == 0 {
        if !state.owns_forward || !binds.pressed(Input::MoveForward) {
            press_forward(&mut binds, &mut state, true);
        }
    } else if state.owns_forward {
        press_forward(&mut binds, &mut state, false);
    }
    if vertical > 0 && !state.surfaced && at_surface(&player) {
        state.surfaced = true;
        binds.apply_unhosted(BindingInput::Fire(FiredInput::Jump));
    }
}

pub(crate) fn register(app: &mut App) {
    app.init_resource::<SwimHold>().add_systems(
        Update,
        hold.in_set(super::WorldMouse)
            .after(super::camera::focus_on_look_edges)
            .before(super::press::press_commands)
            .run_if(not(resource_exists::<crate::run_mode::CaptureMode>))
            .in_set(crate::client_state::InWorldGated),
    );
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;

    use super::*;

    #[test]
    fn a_climb_goes_as_pitch_and_forward() {
        assert_eq!(climb_pitch(1, 0), FRAC_PI_2, "no key: straight up");
        assert_eq!(climb_pitch(-1, 0), -FRAC_PI_2);
        assert_eq!(climb_pitch(1, 2), FRAC_PI_4, "forward: up ahead");
        assert_eq!(climb_pitch(1, -1), -FRAC_PI_4, "backward: up behind");
        assert_eq!(climb_pitch(-1, -1), FRAC_PI_4);
    }

    #[test]
    fn a_forward_of_its_own_is_no_input() {
        assert_eq!(forward_axis(bit::FORWARD, false), 1);
        assert_eq!(forward_axis(bit::FORWARD, true), 0);
        assert_eq!(forward_axis(bit::RIGHT_MOUSE, false), 0, "one button alone");
        assert_eq!(forward_axis(bit::RIGHT_MOUSE | bit::LEFT_MOUSE, true), 1);
        assert_eq!(forward_axis(bit::AUTORUN | bit::BACKWARD, false), 0);
    }

    /// A world with a swimmer 5 yards down and an interface state with the layer.
    fn world() -> World {
        let mut world = World::new();
        let script = UiScript::new().expect("a VM");
        benilla_pfui::install(&script).expect("the layer installs");
        world.insert_non_send(script);
        world.insert_resource(BindingsState::default());
        world.insert_resource(SwimHold::default());
        world.insert_resource(Player {
            active: true,
            swimming: true,
            liquid_surface: Some(5.0),
            mover_pitch: 0.2,
            ..Default::default()
        });
        world.spawn(crate::net::ActiveMover);
        world
    }

    /// One frame: last frame's edges spent, then the step, then the mover's seam.
    fn frame(world: &mut World) {
        world.resource_mut::<BindingsState>().next_frame_for_test();
        world.run_system_once(hold).expect("the step runs");
        let mut player = world.resource_mut::<Player>();
        let swimming = player.swimming;
        keep_pitch(&mut player, swimming);
    }

    fn call(world: &World, lua: &str) {
        let script = world.non_send::<UiScript>();
        script.lua().load(lua).exec().expect("the call runs");
    }

    fn forward(world: &World) -> bool {
        world
            .resource::<BindingsState>()
            .pressed(Input::MoveForward)
    }

    /// The command held with no key presses forward and turns the body up; the player's own
    /// backward takes the forward's place; the release gives both back.
    #[test]
    fn a_held_ascend_climbs_until_it_is_let_go() {
        let mut world = world();
        frame(&mut world);
        assert!(!forward(&world), "nothing is held");

        call(&world, "JumpOrAscendStart()");
        frame(&mut world);
        assert!(forward(&world));
        assert_eq!(world.resource::<Player>().mover_pitch, FRAC_PI_2);
        assert!(world.resource::<Player>().set_pitch_due);
        assert!(
            !world.resource::<BindingsState>().fired(Input::Jump),
            "deep down no jump"
        );

        world
            .resource_mut::<BindingsState>()
            .apply_unhosted(BindingInput::Start(HeldInput::MoveBackward));
        frame(&mut world);
        assert!(!forward(&world));
        assert_eq!(world.resource::<Player>().mover_pitch, -FRAC_PI_4);

        call(&world, "AscendStop()");
        frame(&mut world);
        assert!(!forward(&world));
        assert_eq!(world.resource::<Player>().mover_pitch, 0.2);
        assert_eq!(*world.resource::<SwimHold>(), SwimHold::default());
    }

    /// Both commands at once cancel; a climb jumps once at the surface.
    #[test]
    fn a_climb_jumps_out_once() {
        let mut world = world();
        call(&world, "JumpOrAscendStart(); SitStandOrDescendStart()");
        frame(&mut world);
        assert!(!forward(&world), "both held is neither");

        call(&world, "DescendStop()");
        let rest =
            super::super::swim::swim_enter_depth(world.resource::<Player>().collision_height.0);
        world.resource_mut::<Player>().pos.y = 5.0 - rest;
        frame(&mut world);
        assert!(world.resource::<BindingsState>().fired(Input::Jump));
        frame(&mut world);
        assert!(
            !world.resource::<BindingsState>().fired(Input::Jump),
            "once a swim"
        );
        world.resource_mut::<Player>().swimming = false;
        frame(&mut world);
        assert!(!forward(&world), "out of the water nothing is held");
        assert!(!world.resource::<SwimHold>().surfaced);
    }
}
