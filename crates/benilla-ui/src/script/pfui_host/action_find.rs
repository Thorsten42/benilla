//! The newer clients' action-bar, pet-bar, stable and macro-body readers, each off the engine
//! state its 1.12 sibling reads: `IsItemAction` and `HasBonusActionBar` (the slot table and the
//! bonus offset `GetActionInfo` and `GetBonusBarOffset` read), `C_ActionBar.FindSpellActionButtons`,
//! `HasSpellActionButtons` and `IsOnBarOrSpecialBar` (the slot table, the shapeshift list
//! `GetShapeshiftFormInfo` reads and the pet bar's spell words), `IsPetAttackAction` (the pet bar's
//! slot words), `IsAtStableMaster` (the stable list) and `GetMacroBody` (the macro table).
//!
//! Follows ClassicAPI's `action/Bar.cpp`, `action/Find.cpp`, `pet/ActionBar.cpp`,
//! `pet/Stable.cpp` and `macro/Body.cpp`.

use mlua::{Lua, MultiValue, Value};

use super::units::spell_arg;
use crate::script::action::{ACTION_KIND_ITEM, ACTION_KIND_SPELL};
use crate::script::binding_abi::{flag, number_arg};
use crate::script::Model;

/// `ACTION_TABLE_MAX_SLOTS`: the bar's 120 slots, 1-based here as the model keys them.
const ACTION_SLOTS: u32 = 120;
/// `Action::Extended`'s last slot: 121 to 360 are the layer's own, which the host keeps beside the
/// bar's in a file of the character's.
pub(super) const LAST_SLOT: u32 = 360;
/// The pet bar's ten slot words.
const PET_SLOTS: u32 = 10;
/// The pet slot word's type byte (`(word >> 24) & 0x3F`) for a spell, first and last, and for a
/// command; Attack is command 2.
const PET_TYPE_SPELL_FIRST: u32 = 1;
const PET_TYPE_SPELL_LAST: u32 = 5;
const PET_TYPE_COMMAND: u32 = 7;
const PET_COMMAND_ATTACK: u32 = 2;
/// `Enum.ActionBarSet`'s bits: the keyboard-and-mouse slots are the one set this client has.
const ACTION_BAR_SET_MKB: i64 = 1;
const ACTION_BAR_SET_ALL: i64 = 3;

/// The 1-based slots holding `spell` as a spell action, in slot order, the layer's own among them:
/// the stored spell ID compared whole, so a macro or an item casting it, or another rank, is not
/// it.
fn spell_slots(lua: &Lua, spell: u32) -> Vec<u32> {
    let model = lua.app_data_ref::<Model>().expect("model app_data");
    (1..=LAST_SLOT)
        .filter(|slot| {
            model
                .actions
                .get(slot)
                .is_some_and(|a| a.kind == ACTION_KIND_SPELL && a.action == spell)
        })
        .collect()
}

/// The shapeshift bar holds `spell`.
fn on_shapeshift_bar(lua: &Lua, spell: u32) -> bool {
    crate::script::shapeshift::form_spells(lua).contains(&spell)
}

/// The pet bar holds `spell` as a spell word while a pet bar is up (no guid reads no slots).
fn on_pet_bar(lua: &Lua, spell: u32) -> bool {
    (1..=PET_SLOTS).any(|i| {
        crate::script::pet::slot_now(lua, i).is_some_and(|slot| {
            let kind = (slot.packed >> 24) & 0x3F;
            (PET_TYPE_SPELL_FIRST..=PET_TYPE_SPELL_LAST).contains(&kind)
                && slot.packed & 0xFFFF == spell
        })
    })
}

/// The layer's own slots that hold an action, in order.
pub(super) fn extra_slots(model: &Model) -> Vec<u32> {
    let mut slots: Vec<u32> = model
        .actions
        .keys()
        .copied()
        .filter(|slot| (ACTION_SLOTS + 1..=LAST_SLOT).contains(slot))
        .collect();
    slots.sort_unstable();
    slots
}

/// `Args`: the spell argument 1 resolves to (0 for none) and whether the set at argument 2,
/// default All, covers this client's slots.
fn find_args(lua: &Lua, spell: &Value, set: &Value) -> mlua::Result<(u32, bool)> {
    let set = match lua.coerce_number(set.clone())? {
        Some(n) => n as i64,
        None => ACTION_BAR_SET_ALL,
    };
    let (id, _) = spell_arg(lua, spell)?;
    let id = u32::try_from(id).unwrap_or(0);
    Ok((id, set & ACTION_BAR_SET_MKB != 0))
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    // IsItemAction(slot): 1 when the slot holds an item, else nil; out of range is nil, a
    // non-number the usage error.
    g.set(
        "IsItemAction",
        lua.create_function(|lua, slot: Value| {
            let slot = number_arg(lua, slot, "Usage: IsItemAction(slot)")?;
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let item = u32::try_from(slot)
                .ok()
                .filter(|s| (1..=ACTION_SLOTS).contains(s))
                .and_then(|s| model.actions.get(&s))
                .is_some_and(|a| a.kind == ACTION_KIND_ITEM);
            Ok(flag(item))
        })?,
    )?;
    // HasBonusActionBar(): 1 while the bonus offset `GetBonusBarOffset` returns is nonzero.
    g.set(
        "HasBonusActionBar",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(flag(model.bonus_bar_offset != 0))
        })?,
    )?;
    // IsPetAttackAction(index): a pet bar is up, the index is one of the ten, and its word is the
    // Attack command.
    g.set(
        "IsPetAttackAction",
        lua.create_function(|lua, index: Value| {
            let index = number_arg(lua, index, "Usage: IsPetAttackAction(index)")?;
            let attack = u32::try_from(index)
                .ok()
                .filter(|i| (1..=PET_SLOTS).contains(i))
                .and_then(|i| crate::script::pet::slot_now(lua, i))
                .is_some_and(|slot| {
                    (slot.packed >> 24) & 0x3F == PET_TYPE_COMMAND
                        && slot.packed & 0xFFFF == PET_COMMAND_ATTACK
                });
            Ok(attack)
        })?,
    )?;
    // IsAtStableMaster(): the stable list is open, set by its list and cleared by its close.
    g.set(
        "IsAtStableMaster",
        lua.create_function(|lua, ()| Ok(crate::script::stable::is_open(lua)))?,
    )?;
    // GetMacroBody(macro): the body of the macro at a 1-based index (a number, numeric strings
    // too) or of the first named so without case; nothing when no macro is there, never a usage
    // error.
    g.set(
        "GetMacroBody",
        lua.create_function(|lua, macro_arg: Value| {
            let index = super::macro_run::macro_arg(lua, &macro_arg)?;
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(body) = index
                .and_then(|i| model.macros.get(i))
                .map(|m| m.body.clone())
            else {
                return Ok(MultiValue::new());
            };
            Ok(MultiValue::from_vec(vec![Value::String(
                lua.create_string(body)?,
            )]))
        })?,
    )?;

    let c_action_bar = match g.get::<Value>("C_ActionBar")? {
        Value::Table(t) => t,
        _ => {
            let t = lua.create_table()?;
            g.set("C_ActionBar", t.clone())?;
            t
        }
    };
    // C_ActionBar.FindSpellActionButtons(spell [, set]): the slots in a list, or nothing.
    c_action_bar.set(
        "FindSpellActionButtons",
        lua.create_function(|lua, (spell, set): (Value, Value)| {
            let (spell, slots_searched) = find_args(lua, &spell, &set)?;
            if spell == 0 || !slots_searched {
                return Ok(MultiValue::new());
            }
            let slots = spell_slots(lua, spell);
            if slots.is_empty() {
                return Ok(MultiValue::new());
            }
            Ok(MultiValue::from_vec(vec![Value::Table(
                lua.create_sequence_from(slots)?,
            )]))
        })?,
    )?;
    // C_ActionBar.HasSpellActionButtons(spell [, set]).
    c_action_bar.set(
        "HasSpellActionButtons",
        lua.create_function(|lua, (spell, set): (Value, Value)| {
            let (spell, slots_searched) = find_args(lua, &spell, &set)?;
            Ok(spell > 0 && slots_searched && !spell_slots(lua, spell).is_empty())
        })?,
    )?;
    // C_ActionBar.IsOnBarOrSpecialBar(spell [, set]): on a slot, the shapeshift bar or the pet
    // bar; the special bars whatever the set.
    c_action_bar.set(
        "IsOnBarOrSpecialBar",
        lua.create_function(|lua, (spell, set): (Value, Value)| {
            let (spell, slots_searched) = find_args(lua, &spell, &set)?;
            Ok(spell > 0
                && ((slots_searched && !spell_slots(lua, spell).is_empty())
                    || on_shapeshift_bar(lua, spell)
                    || on_pet_bar(lua, spell)))
        })?,
    )?;
    Ok(())
}
