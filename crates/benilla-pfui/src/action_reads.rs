//! The newer clients' slot reads under `C_ActionBar` (`action_reads.lua`), with what they take from
//! the spell catalog: a cooldown shaped as `SpellCooldownInfo`, the ranged auto-repeat test, the
//! range against a given unit and the arguments of a count's text.
//!
//! Follows ClassicAPI's `action/BarReads.cpp`, `action/ExtendedApi.cpp` and `action/Range.cpp`.

use std::{collections::BTreeMap, rc::Rc};

use benilla_ui::script::live::ask;
use benilla_ui::script::pfui_host::{spell_effective::SlotRangeQuery, units};
use mlua::{Lua, Table, Value};

use crate::spell::{getters, runtime, Spell};

/// Registry key of the bridge `macro_display.lua` ran with, whose slot readers these build on.
pub(crate) const SLOTS: &str = "benilla.pfui.slots";

/// `SPELL_ATTR_RANGED` and `SPELL_ATTR_EX2_AUTOREPEAT_FLAG`, both of which Auto Shot and a wand's
/// Shoot carry.
const ATTR_RANGED: u32 = 0x2;
const EX2_AUTOREPEAT: u32 = 0x20;

pub(crate) fn install(lua: &Lua, records: Rc<BTreeMap<u32, Spell>>) -> mlua::Result<()> {
    // A state with the catalog alone has no slots.
    let Some(slots) = lua.named_registry_value::<Option<Table>>(SLOTS)? else {
        return Ok(());
    };
    // `cooldown_info(start, duration, enabled, spell, pet)`: the slot's cooldown in seconds, and
    // where a spell's comes from; no such spell is an item's.
    let r = records.clone();
    slots.set(
        "cooldown_info",
        lua.create_function(
            move |lua, (start, duration, enabled, spell, pet): (f64, f64, bool, u32, bool)| {
                let source = r
                    .contains_key(&spell)
                    .then(|| runtime::cooldown_source(lua, spell, pet, duration));
                runtime::cooldown_info(lua, start, duration, enabled, source)
            },
        )?,
    )?;
    slots.set(
        "ranged_repeat",
        lua.create_function(move |_, spell: u32| {
            Ok(records.get(&spell).is_some_and(|s| {
                s.attributes & ATTR_RANGED != 0 && s.record.attributes_ex2 & EX2_AUTOREPEAT != 0
            }))
        })?,
    )?;
    // `range_against(spell, pet, unit)`: whether the token names a unit, then the range answer; a
    // pet's spell has none.
    slots.set(
        "range_against",
        lua.create_function(|lua, (spell, pet, token): (u32, bool, String)| {
            let Some(guid) = units::guid(lua, &token)?.filter(|&guid| guid != 0) else {
                return Ok((false, None));
            };
            let in_range = (spell != 0 && !pet)
                .then(|| ask(lua, &SlotRangeQuery { spell, guid }).flatten())
                .flatten();
            Ok((true, in_range))
        })?,
    )?;
    slots.set(
        "display_limit",
        lua.create_function(
            |lua, (limit, replacement, usage): (Value, Value, mlua::String)| {
                getters::display_limit(lua, limit, replacement, &usage.to_string_lossy())
            },
        )?,
    )?;
    crate::chunk(lua, include_str!("action_reads.lua"))?
        .set_name("@benilla-pfui/action_reads.lua")
        .call(slots)
}
