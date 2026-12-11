//! `IsStealthed`, `Dismount` and `CancelShapeshiftForm` over the player's descriptor: the stealth
//! flag, and the first buff whose spell applies the mount or form aura.
//!
//! Follows ClassicAPI's `unit/State.cpp`, `unit/ShapeshiftForm.cpp`, `spell/Cancel.cpp`.

use super::Spell;
use benilla_ui::script::pfui_host::{auras, units};
use mlua::Lua;
use std::{collections::BTreeMap, rc::Rc};

/// `SPELL_AURA_MOD_SHAPESHIFT` and `SPELL_AURA_MOUNTED`.
const SHAPESHIFT: u32 = 36;
const MOUNTED: u32 = 78;

/// Whether one of the spell's effects applies `aura`, with `misc` as its misc value when given
/// (`CancelPlayerAura`'s match).
fn applies(spell: &Spell, aura: u32, misc: Option<u8>) -> bool {
    spell.effects.iter().any(|effect| {
        effect.get("auraName") == Some(&f64::from(aura))
            && misc.is_none_or(|misc| effect.get("miscValue") == Some(&f64::from(misc)))
    })
}

pub(super) fn install(lua: &Lua, spells: Rc<BTreeMap<u32, Spell>>) -> mlua::Result<()> {
    // The engine's own stealth flag, `UNIT_FIELD_BYTES_1` byte 3 bit 0x2.
    lua.globals().set(
        "IsStealthed",
        lua.create_function(|lua, ()| {
            Ok(units::player_raw(lua).is_some_and(|unit| unit.stealthed))
        })?,
    )?;
    for (name, aura) in [("Dismount", MOUNTED), ("CancelShapeshiftForm", SHAPESHIFT)] {
        let records = spells.clone();
        lua.globals().set(
            name,
            lua.create_function(move |lua, ()| {
                let Some(unit) = units::player_raw(lua) else {
                    return Ok(());
                };
                // Only while mounted, only in a form; a warrior's stance is sent too, and the
                // server refuses it.
                let misc = match aura {
                    MOUNTED if unit.mount_display == 0 => return Ok(()),
                    MOUNTED => None,
                    _ if unit.form == 0 => return Ok(()),
                    _ => Some(unit.form),
                };
                if let Some(spell) = unit.auras.iter().take(32).find(|id| {
                    **id != 0
                        && records
                            .get(id)
                            .is_some_and(|spell| applies(spell, aura, misc))
                }) {
                    auras::cancel_player_spell(lua, *spell)?;
                }
                Ok(())
            })?,
        )?;
    }
    Ok(())
}
