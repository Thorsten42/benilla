//! ClassicAPI's player input events, each pair edge-detected once a frame at the world tick
//! ([`frame`], from the timer pass), as the DLL polls them there:
//!
//! - `PLAYER_STARTED_MOVING` / `PLAYER_STOPPED_MOVING`: the input controller's word
//!   (`[InputControl+4]`) holds a movement key or autorun, or the right button with the left
//!   button or a turn key (the both-button run, the mouse strafe). Key state, so the stop fires as
//!   the keys are let go, in the air too.
//! - `PLAYER_STARTED_TURNING` / `PLAYER_STOPPED_TURNING`: with the right button held, the first
//!   frame the body's facing moved; the stop when the button is let go.
//! - `PLAYER_STARTED_LOOKING` / `PLAYER_STOPPED_LOOKING`: with the left button held, the first
//!   frame the camera's yaw relative to the body moved; the stop when the button is let go.
//!
//! The host answers the word, the facing and the camera's relative yaw at the call
//! ([`PlayerInputQuery`]). With no player in the world the edges reset with no event. The state
//! lives as long as the process, as the DLL's statics do ([`super::session`]).
//!
//! Follows ClassicAPI's `player/InputEvents.cpp`.

use mlua::Lua;

use crate::script::live::{ask, LiveQuery};

/// The input controller's bits the events read (`[InputControl+4]`).
pub mod flag {
    /// The right button: mouselook, the body turns with the mouse.
    pub const MOUSELOOK: u32 = 0x1;
    /// The left button: the camera orbits the body.
    pub const FREE_LOOK: u32 = 0x2;
    pub const MOVE_FORWARD: u32 = 0x10;
    pub const MOVE_BACKWARD: u32 = 0x20;
    pub const STRAFE_LEFT: u32 = 0x40;
    pub const STRAFE_RIGHT: u32 = 0x80;
    pub const TURN_LEFT: u32 = 0x100;
    pub const TURN_RIGHT: u32 = 0x200;
    pub const AUTORUN: u32 = 0x1000;
    /// The movement keys and autorun: the engine's own "the user moves" test.
    pub const MOVING_ANY: u32 = MOVE_FORWARD | MOVE_BACKWARD | STRAFE_LEFT | STRAFE_RIGHT | AUTORUN;
}

/// What the events read of the player as the world tick finds it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PlayerInput {
    /// The input controller's word ([`flag`]).
    pub flags: u32,
    /// The body's facing, radians.
    pub body_yaw: f32,
    /// The camera's yaw relative to the body, radians; `None` with no camera.
    pub camera_yaw: Option<f32>,
}

/// The player's input word, facing and camera yaw at the call; `None` with no player in the world.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlayerInputQuery;

impl LiveQuery for PlayerInputQuery {
    type Answer = Option<PlayerInput>;
}

/// Below this change a frame, the yaw holds still: a deliberate drag moves about 0.009 rad a
/// frame, float drift far less.
const YAW_EPSILON: f32 = 0.001;

/// The edges as the last tick left them (`g_was*`, `g_prev*`).
#[derive(Default)]
struct Edges {
    moving: bool,
    turning: bool,
    looking: bool,
    body_yaw: Option<f32>,
    camera_yaw: Option<f32>,
}

impl Edges {
    /// One tick over `input`: the events it raises, in the DLL's order (moving, turning,
    /// looking).
    fn tick(&mut self, input: Option<PlayerInput>) -> Vec<&'static str> {
        let Some(input) = input else {
            // Before login or at teardown: reset, so the first tick with a player raises no
            // spurious stop.
            *self = Self::default();
            return Vec::new();
        };
        let free_look = input.flags & flag::FREE_LOOK != 0;
        let mouselook = input.flags & flag::MOUSELOOK != 0;
        let steering =
            mouselook && input.flags & (flag::FREE_LOOK | flag::TURN_LEFT | flag::TURN_RIGHT) != 0;
        let moving = input.flags & flag::MOVING_ANY != 0 || steering;
        // Latched: the first move under the button starts it, the release stops it, so a drag
        // that pauses inside one hold does not flap.
        let moved =
            |prev: Option<f32>, now: f32| prev.is_some_and(|p| (now - p).abs() > YAW_EPSILON);
        let turning = mouselook && (self.turning || moved(self.body_yaw, input.body_yaw));
        self.body_yaw = Some(input.body_yaw);
        let looking = match (free_look, input.camera_yaw) {
            (true, Some(yaw)) => {
                let looking = self.looking || moved(self.camera_yaw, yaw);
                self.camera_yaw = Some(yaw);
                looking
            }
            // No camera to read: not looking, and the last yaw stands.
            _ => false,
        };
        let mut out = Vec::new();
        for (now, was, started, stopped) in [
            (
                moving,
                &mut self.moving,
                "PLAYER_STARTED_MOVING",
                "PLAYER_STOPPED_MOVING",
            ),
            (
                turning,
                &mut self.turning,
                "PLAYER_STARTED_TURNING",
                "PLAYER_STOPPED_TURNING",
            ),
            (
                looking,
                &mut self.looking,
                "PLAYER_STARTED_LOOKING",
                "PLAYER_STOPPED_LOOKING",
            ),
        ] {
            if now != *was {
                *was = now;
                out.push(if now { started } else { stopped });
            }
        }
        out
    }
}

/// The world tick's pass: read the player's input and raise each pair's edge.
pub fn frame(lua: &Lua) {
    let input = ask(lua, &PlayerInputQuery).flatten();
    let events = super::session::with(lua, |edges: &mut Edges| edges.tick(input));
    for event in events {
        super::fire_pfui_event(lua, event, Vec::new());
    }
}

#[cfg(test)]
mod tests {
    use super::{flag, Edges, PlayerInput};

    fn input(flags: u32, body_yaw: f32, camera_yaw: f32) -> Option<PlayerInput> {
        Some(PlayerInput {
            flags,
            body_yaw,
            camera_yaw: Some(camera_yaw),
        })
    }

    #[test]
    fn each_pair_fires_on_its_edges_only() {
        let mut e = Edges::default();
        assert!(e.tick(input(0, 0.0, 0.0)).is_empty());
        assert_eq!(
            e.tick(input(flag::MOVE_FORWARD, 0.0, 0.0)),
            ["PLAYER_STARTED_MOVING"]
        );
        assert!(e.tick(input(flag::AUTORUN, 0.0, 0.0)).is_empty());
        assert_eq!(e.tick(input(0, 0.0, 0.0)), ["PLAYER_STOPPED_MOVING"]);
        // The right button alone moves nothing and turns nothing until the body turns.
        assert!(e.tick(input(flag::MOUSELOOK, 0.0, 0.0)).is_empty());
        assert_eq!(
            e.tick(input(flag::MOUSELOOK, 0.2, 0.0)),
            ["PLAYER_STARTED_TURNING"]
        );
        // Latched while held, even with the body still.
        assert!(e.tick(input(flag::MOUSELOOK, 0.2, 0.0)).is_empty());
        // Both buttons run.
        assert_eq!(
            e.tick(input(flag::MOUSELOOK | flag::FREE_LOOK, 0.2, 0.0)),
            ["PLAYER_STARTED_MOVING"]
        );
        assert_eq!(
            e.tick(input(0, 0.2, 0.0)),
            ["PLAYER_STOPPED_MOVING", "PLAYER_STOPPED_TURNING"]
        );
        // The left button looks once the camera moves against the body.
        assert!(e.tick(input(flag::FREE_LOOK, 0.2, 0.0)).is_empty());
        assert_eq!(
            e.tick(input(flag::FREE_LOOK, 0.2, 0.5)),
            ["PLAYER_STARTED_LOOKING"]
        );
        assert_eq!(e.tick(input(0, 0.2, 0.5)), ["PLAYER_STOPPED_LOOKING"]);
        // A turn key with the right button strafes.
        assert_eq!(
            e.tick(input(flag::MOUSELOOK | flag::TURN_LEFT, 0.2, 0.5)),
            ["PLAYER_STARTED_MOVING"]
        );
        // No player: reset with no event, and the next player starts clean.
        assert!(e.tick(None).is_empty());
        assert!(e.tick(input(0, 0.0, 0.0)).is_empty());
    }
}
