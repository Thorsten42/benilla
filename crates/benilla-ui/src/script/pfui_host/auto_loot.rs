//! Auto-loot as 3.80.2 decides it, and `C_AutoLoot.SetUseAutoLootToggle(useAutoLootToggle)`.
//!
//! A loot auto-loots when `autoLootDefault` says so, or in its place the value
//! `SetUseAutoLootToggle` gave last, and the other way round while the `AUTOLOOTTOGGLE` modified
//! click is held ([`UiScript::auto_loots`]). 1.12's interactions read Shift alone there, so a
//! rebound key counts now, and a script that opens a corpse or an item chooses for that one call.
//!
//! A window a cast opens passes none of those reads and took whatever byte the loot before it left:
//! Pick Pocket, Disenchant, and Skinning from a button. It is decided at the player's own
//! `SMSG_SPELL_GO`, ahead of the loot response ([`UiScript::cast_auto_loots`]).
//!
//! Follows ClassicAPI's `loot/AutoLoot.cpp`.

use mlua::{Lua, Value};

use super::{client_errors, data_loads, modified_clicks};
use crate::script::UiScript;

const USAGE: &str = "Usage: C_AutoLoot.SetUseAutoLootToggle(useAutoLootToggle)";

/// What the decision keeps between loots, for one VM.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct State {
    /// `SetUseAutoLootToggle`'s value, in `autoLootDefault`'s place.
    given: Option<bool>,
    /// A right-click's skin has stored its own decision, which its cast leaves alone.
    skin_decided: bool,
}

/// A cast that opens a loot window, by its spell's effects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CastLoot {
    /// Skinning a creature, or a player's corpse for its insignia.
    Skinning,
    PickPocket,
    Disenchant,
}

impl CastLoot {
    /// What a spell of these effects opens, if anything.
    pub fn of(effects: &[u32]) -> Option<CastLoot> {
        const PICKPOCKET: u32 = 71;
        const SKINNING: u32 = 95;
        const DISENCHANT: u32 = 99;
        const SKIN_PLAYER_CORPSE: u32 = 116;
        if effects.contains(&SKINNING) || effects.contains(&SKIN_PLAYER_CORPSE) {
            Some(CastLoot::Skinning)
        } else if effects.contains(&PICKPOCKET) {
            Some(CastLoot::PickPocket)
        } else if effects.contains(&DISENCHANT) {
            Some(CastLoot::Disenchant)
        } else {
            None
        }
    }
}

impl UiScript {
    /// The byte an interaction made now passes `SetAutoLoot`, `default` being `autoLootDefault`;
    /// `None` without the layer. A decision of its own ends what a skin's stood for.
    pub fn auto_loots(&mut self, default: bool) -> Option<bool> {
        let byte = self.shows_auto_loot(default)?;
        self.model_mut().auto_loot.skin_decided = false;
        Some(byte)
    }

    /// [`Self::auto_loots`] for the hover cursor, which decides nothing.
    pub fn shows_auto_loot(&self, default: bool) -> Option<bool> {
        super::layer_installed(self.lua())
            .then(|| self.wants_auto_loot(default) != self.loot_toggle_held())
    }

    /// `InteractWithSpell` has stored its decision after the cast it made.
    pub fn skin_decided(&mut self) {
        self.model_mut().auto_loot.skin_decided = true;
    }

    /// The byte the player's cast leaves for the window it opens, `None` without the layer or for
    /// a skin whose right-click has decided already.
    pub fn cast_auto_loots(&mut self, cast: CastLoot, default: bool) -> Option<bool> {
        if !super::layer_installed(self.lua()) {
            return None;
        }
        let wants = self.wants_auto_loot(default);
        match cast {
            CastLoot::Skinning => {
                let state = &mut self.model_mut().auto_loot;
                (!std::mem::take(&mut state.skin_decided)).then_some(wants)
            }
            CastLoot::PickPocket => Some(wants),
            CastLoot::Disenchant => Some(wants && !self.loot_toggle_held()),
        }
    }

    fn wants_auto_loot(&self, default: bool) -> bool {
        self.model_ref().auto_loot.given.unwrap_or(default)
    }

    fn loot_toggle_held(&self) -> bool {
        modified_clicks::is_modified(self.lua(), Some("AUTOLOOTTOGGLE"))
    }
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let set = lua.create_function(|lua, value: Value| {
        let given = client_errors::bool_arg(&value, 1, USAGE)?;
        lua.app_data_mut::<crate::script::Model>()
            .expect("model app_data")
            .auto_loot
            .given = Some(given);
        Ok(())
    })?;
    data_loads::namespace(lua, "C_AutoLoot")?.set("SetUseAutoLootToggle", set)
}
