//! What the newer clients read of the pet: `GetPetActionSlotUsable`, the nine values of a pet bar slot
//! under `C_ActionBar.GetPetActionInfo` (1.12's global keeps its seven), and a stabled pet's record
//! under `C_StableInfo.GetStablePetInfo`.
//!
//! Follows ClassicAPI's `pet/ActionBar.cpp` and `pet/Stable.cpp`.

use mlua::{Function, Lua, MultiValue, Value};

use super::{spell_effective::SpellInRangeQuery, units};
use crate::script::binding_abi::number_arg;
use crate::script::live::ask;
use crate::script::pet::{flags_now, slot_now, PetActionView};

/// The pet bar's slots, and the eight the DLL adds past them for the gamepad's possess bar, which
/// stay empty here.
const SLOTS: u32 = 10;
const LAST_SLOT: u32 = 18;
/// A slot word's types: 1 to 5 a spell, 6 a reaction, 7 a command; and the Attack command.
const TYPE_REACTION: u32 = 6;
const TYPE_COMMAND: u32 = 7;
const COMMAND_ATTACK: u32 = 2;

/// The slot's word split in its type and its action.
fn word(slot: &PetActionView) -> (u32, u32) {
    ((slot.packed >> 24) & 0x3f, slot.packed & 0xffff)
}

/// `SlotUsable`: true with no pet and for an index outside the slots; a spell by the pet's power
/// and state, anything else by the pet's state alone.
fn slot_usable(lua: &Lua, index: i32) -> bool {
    let flags = flags_now(lua);
    let index = u32::try_from(index).unwrap_or(0);
    if !flags.has_bar || !(1..=LAST_SLOT).contains(&index) {
        return true;
    }
    let spell = (index <= SLOTS)
        .then(|| slot_now(lua, index))
        .flatten()
        .map(|slot| word(&slot))
        .filter(|(kind, _)| (1..=5).contains(kind));
    match spell {
        Some((_, spell)) => ask(lua, &super::PetSpellUsableQuery(spell))
            .map_or(flags.actions_usable, |(usable, _)| usable),
        None => flags.actions_usable,
    }
}

/// `C_ActionBar.GetPetActionInfo`'s values: name, texture, isToken, isActive, autoCastAllowed,
/// autoCastEnabled, spellID, checksRange, inRange; nothing for no pet or an empty slot.
fn slot_info(lua: &Lua, index: i32) -> mlua::Result<MultiValue> {
    let slot = u32::try_from(index)
        .ok()
        .filter(|index| (1..=SLOTS).contains(index) && flags_now(lua).has_bar)
        .and_then(|index| slot_now(lua, index))
        .filter(|slot| slot.packed != 0);
    let Some(slot) = slot else {
        return Ok(MultiValue::new());
    };
    let (kind, action) = word(&slot);
    let text = |s: &Option<String>| match s {
        Some(s) => lua.create_string(s).map(Value::String),
        None => Ok(Value::Nil),
    };
    let mut out = vec![text(&slot.name)?];
    match kind {
        // A pet not in view leaves its spell the name alone, and no record leaves nothing.
        1..=5 => {
            let pet = units::guid(lua, "pet")?.filter(|&guid| units::raw_unit(lua, guid).is_some());
            let known = slot.name.is_some() && pet.is_some();
            // The pet's cast at the unit the soft targets or the selection name.
            let target = if known {
                units::guid(lua, "anytarget")?.filter(|&guid| guid != 0)
            } else {
                None
            };
            let range = target.and_then(|guid| {
                let (spell, pet) = (action, Some(true));
                ask(lua, &SpellInRangeQuery { spell, guid, pet }).flatten()
            });
            out.extend([
                if known {
                    text(&slot.texture)?
                } else {
                    Value::Nil
                },
                Value::Nil,
                Value::Boolean(false),
                Value::Boolean(known && slot.autocast_allowed),
                Value::Boolean(known && slot.autocast_enabled),
                if known {
                    Value::Integer(i64::from(action))
                } else {
                    Value::Nil
                },
                Value::Boolean(range.is_some()),
                Value::Boolean(range == Some(true)),
            ]);
        }
        TYPE_REACTION | TYPE_COMMAND => {
            // Attack is lit by the pet's attack alone.
            let active = if kind == TYPE_COMMAND && action == COMMAND_ATTACK {
                slot.attack_active
            } else {
                slot.active
            };
            let off = Value::Boolean(false);
            out.extend([
                text(&slot.texture)?,
                Value::Number(1.0),
                Value::Boolean(active),
                off.clone(),
                off.clone(),
                Value::Nil,
                off.clone(),
                off,
            ]);
        }
        _ => return Ok(MultiValue::new()),
    }
    Ok(MultiValue::from_vec(out))
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    g.set(
        "GetPetActionSlotUsable",
        lua.create_function(|lua, index: Value| {
            let index = number_arg(lua, index, "Usage: GetPetActionSlotsUsable(index)")?;
            Ok(slot_usable(lua, index))
        })?,
    )?;
    super::data_loads::namespace(lua, "C_ActionBar")?.set(
        "GetPetActionInfo",
        lua.create_function(|lua, index: Value| {
            slot_info(
                lua,
                number_arg(lua, index, "Usage: C_ActionBar.GetPetActionInfo(index)")?,
            )
        })?,
    )?;
    // The stock getter's five values as a table, with retail's defaults for what 1.12 keeps no
    // data for; nothing for an empty slot or a pet whose creature is not known yet.
    let stock: Function = g.get("GetStablePetInfo")?;
    super::data_loads::namespace(lua, "C_StableInfo")?.set(
        "GetStablePetInfo",
        lua.create_function(move |lua, index: Value| {
            let values: MultiValue = stock.call(index.clone())?;
            if values.front().is_none_or(Value::is_nil) {
                return Ok(MultiValue::new());
            }
            let info = lua.create_table()?;
            let keys = ["icon", "name", "level", "familyName", "loyaltyName"];
            for (key, value) in keys.into_iter().zip(values) {
                info.set(key, value)?;
            }
            info.set("slotID", lua.coerce_number(index)?.unwrap_or(0.0))?;
            for key in ["specialization", "type"] {
                info.set(key, "")?;
            }
            for key in ["petAbilities", "specAbilities"] {
                info.set(key, lua.create_table()?)?;
            }
            for key in ["isFavorite", "isExotic"] {
                info.set(key, false)?;
            }
            for key in [
                "displayID",
                "petNumber",
                "creatureID",
                "specID",
                "loyaltyLevel",
                "happinessLevel",
                "experience",
                "experienceNeeded",
            ] {
                info.set(key, 0)?;
            }
            info.set("uiModelSceneID", 718)?;
            Ok(MultiValue::from_vec(vec![Value::Table(info)]))
        })?,
    )
}
