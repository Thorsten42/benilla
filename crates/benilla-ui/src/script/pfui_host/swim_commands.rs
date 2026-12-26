//! ClassicAPI's held swim commands: `JumpOrAscendStart()` holds the ascend command and jumps, unless
//! the mover swims; `AscendStop()` lets it go; `SitStandOrDescendStart()` holds the descend command
//! and sits or stands, which a swimmer cannot; `DescendStop()` lets that go. The stock `Jump` and
//! `SitOrStand` do the jump and the sitting, as they stood when the layer was installed.
//!
//! What a held command does to a swimmer is the client's (`benilla-app`'s `player/swim_hold.rs`),
//! which reads the two each frame ([`held`]); a new interface state starts with neither.
//!
//! Follows ClassicAPI's `input/Swim.cpp`.

use mlua::{Function, Lua, MultiValue};

use super::unit_position::ActiveMoverQuery;
use super::units::{MoveFlagsQuery, MOVEFLAG_SWIMMING};
use crate::script::live::ask;

/// The two commands as the calls left them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SwimCommands {
    pub ascend: bool,
    pub descend: bool,
}

/// The commands held now.
pub fn held(lua: &Lua) -> SwimCommands {
    lua.app_data_ref::<SwimCommands>()
        .map_or_else(SwimCommands::default, |held| *held)
}

fn hold(lua: &Lua, set: impl FnOnce(&mut SwimCommands)) {
    if let Some(mut held) = lua.app_data_mut::<SwimCommands>() {
        set(&mut held);
    }
}

/// Whether the active mover swims as of the call.
fn mover_swims(lua: &Lua) -> bool {
    ask(lua, &ActiveMoverQuery)
        .flatten()
        .and_then(|mover| ask(lua, &MoveFlagsQuery(mover)).flatten())
        .is_some_and(|flags| flags & MOVEFLAG_SWIMMING != 0)
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(SwimCommands::default());
    let g = lua.globals();
    let jump: Function = g.get("Jump")?;
    let sit: Function = g.get("SitOrStand")?;
    g.set(
        "JumpOrAscendStart",
        lua.create_function(move |lua, args: MultiValue| {
            hold(lua, |held| held.ascend = true);
            if mover_swims(lua) {
                return Ok(());
            }
            jump.call::<()>(args)
        })?,
    )?;
    g.set(
        "AscendStop",
        lua.create_function(|lua, ()| {
            hold(lua, |held| held.ascend = false);
            Ok(())
        })?,
    )?;
    g.set(
        "SitStandOrDescendStart",
        lua.create_function(move |lua, args: MultiValue| {
            hold(lua, |held| held.descend = true);
            sit.call::<()>(args)
        })?,
    )?;
    g.set(
        "DescendStop",
        lua.create_function(|lua, ()| {
            hold(lua, |held| held.descend = false);
            Ok(())
        })?,
    )
}
