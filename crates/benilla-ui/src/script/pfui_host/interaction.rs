//! ClassicAPI's unit interaction tests: `UnitIsInteractable`, `UnitIsGameObject`,
//! `UnitHasLootInteraction` and `UnitIsInInteractRange`, each answered true or false, never nil.
//!
//! Follows ClassicAPI's `unit/Interaction.cpp`.

use mlua::{Lua, Value};

use super::client_errors::{bad_argument, unit_token_arg};
use crate::script::live::ask;

/// What an [`InteractionQuery`] asks about an object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interaction {
    /// A soft target candidate the player can interact with, from any distance the candidates are
    /// gathered in.
    Candidate,
    /// A game object in view.
    GameObject,
    /// A dead unit the player can loot now, or is looting.
    Loot,
    /// Close enough to interact with, whether or not the player can.
    InRange,
}

/// Whether the object `guid` is what is asked, as of the call; false for one out of view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InteractionQuery {
    pub guid: u64,
    pub is: Interaction,
}

impl crate::script::live::LiveQuery for InteractionQuery {
    type Answer = bool;
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    for (name, is, usage, optional) in [
        (
            "UnitIsInteractable",
            Interaction::Candidate,
            "local result = UnitIsInteractable([unit])",
            true,
        ),
        (
            "UnitIsGameObject",
            Interaction::GameObject,
            "local result = UnitIsGameObject([unit])",
            true,
        ),
        (
            "UnitHasLootInteraction",
            Interaction::Loot,
            "local result = UnitHasLootInteraction(unit)",
            false,
        ),
        (
            "UnitIsInInteractRange",
            Interaction::InRange,
            "local result = UnitIsInInteractRange(unit)",
            false,
        ),
    ] {
        g.set(
            name,
            lua.create_function(move |lua, unit: Value| {
                let guid = match unit_token_arg(lua, &unit, 1, usage)? {
                    Some(guid) => guid,
                    None if optional => 0,
                    None => return Err(bad_argument(1, None, None, usage)),
                };
                Ok(guid != 0 && ask(lua, &InteractionQuery { guid, is }).unwrap_or(false))
            })?,
        )?;
    }
    Ok(())
}
