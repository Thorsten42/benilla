//! The host's half of ClassicAPI's player input events
//! ([`benilla_ui::script::pfui_host::input_events`]): the input controller's word, the body's
//! facing and the camera's yaw relative to it, as the world tick finds them; and whether a key is
//! held ([`benilla_ui::script::pfui_host::key_state`]), by its binding name under the active layout.
//!
//! Follows ClassicAPI's `player/InputEvents.cpp` and `input/KeyState.cpp`.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use benilla_ui::script::pfui_host::input_events::{PlayerInput, PlayerInputQuery};
use benilla_ui::script::pfui_host::key_state::KeyHeldQuery;

#[derive(SystemParam)]
pub(crate) struct InputEventsLive<'w, 's> {
    /// The bindings' held commands, the word's bits.
    binds: Option<Res<'w, crate::bindings::BindingsState>>,
    /// Autorun, the auto-move's forward and the facing.
    player: Option<Res<'w, crate::player::Player>>,
    /// The player's object: none before login and at teardown.
    me: Query<'w, 's, (), With<crate::net::SelfPlayer>>,
    /// The camera rig's view.
    cams: Query<'w, 's, &'static crate::player::camera::FlyCam>,
    keys: Option<Res<'w, ButtonInput<KeyCode>>>,
    /// The names the active layout gives the keys.
    layout: Option<Res<'w, crate::bindings::LayoutNames>>,
}

impl InputEventsLive<'_, '_> {
    fn input(&self) -> Option<PlayerInput> {
        self.me.single().ok()?;
        let player = self.player.as_deref()?;
        let flags = self
            .binds
            .as_deref()
            .map_or(0, |binds| crate::player::input_control_word(binds, player));
        let body_yaw = player.facing();
        Some(PlayerInput {
            flags,
            body_yaw,
            camera_yaw: self.cams.iter().next().map(|cam| cam.yaw_from(body_yaw)),
        })
    }

    /// Whether a held key goes by this binding name.
    fn key_held(&self, name: &str) -> bool {
        let us = crate::bindings::LayoutNames::default();
        let layout = self.layout.as_deref().unwrap_or(&us);
        self.keys.as_deref().is_some_and(|keys| {
            keys.get_pressed().any(|key| {
                crate::bindings::chord::key_token(*key, layout)
                    .is_some_and(|token| token.to_string() == name)
            })
        })
    }
}

impl crate::script_calls::live::LiveFamily for InputEventsLive<'_, '_> {
    fn answer(&mut self, ask: &mut benilla_ui::script::live::LiveAsk<'_>) -> bool {
        ask.answer(|_: &PlayerInputQuery| Some(self.input()))
            || ask.answer(|key: &KeyHeldQuery| Some(self.key_held(&key.0)))
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;
    use bevy::prelude::*;

    use benilla_ui::script::pfui_host::input_events::{flag, PlayerInput};
    use benilla_ui::script::{BindingInput, HeldInput};

    use crate::bindings::BindingsState;
    use crate::player::camera::FlyCam;
    use crate::player::Player;

    fn read(world: &mut World) -> Option<PlayerInput> {
        world
            .run_system_once(|live: super::InputEventsLive| live.input())
            .expect("the read runs")
    }

    /// No player object reads as no input; once in the world the word carries the bindings'
    /// held bits and autorun's, and the camera's yaw is relative to the body.
    #[test]
    fn the_family_reads_the_word_the_facing_and_the_camera() {
        let mut world = World::new();
        world.insert_resource(BindingsState::default());
        world.insert_resource(Player::default());
        world.spawn(FlyCam::at_yaw_for_test(0.5));
        assert_eq!(read(&mut world), None, "no player object yet");

        world.spawn(crate::net::SelfPlayer);
        let idle = read(&mut world).expect("in the world");
        assert_eq!(idle.flags, 0);
        let body = idle.body_yaw;
        assert!((idle.camera_yaw.expect("a rig") - (0.5 - body)).abs() < 1e-5);

        world
            .resource_mut::<BindingsState>()
            .apply_unhosted(BindingInput::Start(HeldInput::MoveForward));
        world
            .resource_mut::<BindingsState>()
            .apply_unhosted(BindingInput::Start(HeldInput::TurnOrAction));
        world.resource_mut::<Player>().autorun_for_test(Some(true));
        world.resource_mut::<Player>().turn_aim(0.25);
        let moving = read(&mut world).expect("in the world");
        assert_eq!(
            moving.flags,
            flag::MOVE_FORWARD | flag::MOUSELOOK | flag::AUTORUN
        );
        assert!((moving.body_yaw - (body + 0.25)).abs() < 1e-5);
    }
}
