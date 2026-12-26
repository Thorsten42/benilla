//! The held swim commands from the interface's call to the mover's pitch and the pressed forward.

use benilla_ui::script::UiScript;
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
    let mut script = UiScript::new().expect("a VM");
    script.keep_calls();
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
    world
        .run_system_once(super::super::pfui::hold_swim)
        .expect("the step runs");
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
    let rest = super::super::swim::swim_enter_depth(world.resource::<Player>().collision_height.0);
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
