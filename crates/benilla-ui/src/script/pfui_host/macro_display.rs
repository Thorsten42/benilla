//! The engine half of ClassicAPI's `#showtooltip` / `#show` display (`macro_display.lua` parses,
//! evaluates and resolves): a macro's cached spell (`[rec+0x564]`, `+0x568`), which the action
//! bar's cooldown, usable, range, current and auto-repeat state already follow, written and read
//! by the macro's index; the repaint of every slot holding it; the engine's own derivation, for a
//! macro handed back; and the two lookups a value resolves through, a carried item and a spell in
//! the books.
//!
//! Follows ClassicAPI's `macro/ShowTooltip.cpp`.

use mlua::IntoLuaMulti as _;
use mlua::{Lua, Table, Value};

use super::items::{find_by_arg, FoundPlace};
use crate::script::{macros::MacroBinding, Model, ScriptValue};

/// The id of the macro at 1-based index `index`, `None` for an empty entry.
fn macro_id(model: &Model, index: usize) -> Option<u32> {
    model.macros.get(index).map(|m| m.id)
}

/// Every action slot (1-based) holding macro `id`, lowest first.
fn slots_holding(model: &Model, id: u32) -> Vec<u32> {
    let mut held: Vec<u32> = model
        .actions
        .iter()
        .filter(|(_, slot)| {
            crate::script::action::macro_slot_id(slot.kind, slot.action) == Some(id)
        })
        .map(|(&slot, _)| slot)
        .collect();
    held.sort_unstable();
    held
}

/// The engine's slot-changed notifier on every slot holding macro `id` (its usable pair stored and
/// `ACTIONBAR_SLOT_CHANGED` signalled, nothing sent), then the bar's usable refresh, as
/// `EditMacro` ends.
fn repaint(model: &mut Model, id: u32) {
    for slot in slots_holding(model, id) {
        model.call_in_verb(crate::script::ScriptCall::ActionBar(
            crate::script::ActionBarCall::Notify { id: slot },
        ));
        model.raise(
            "ACTIONBAR_SLOT_CHANGED",
            vec![ScriptValue::Int(i64::from(slot))],
        );
    }
    model.call_in_verb(crate::script::ScriptCall::ActionBar(
        crate::script::ActionBarCall::RefreshUsable,
    ));
}

/// The bridge `macro_display.lua` runs with, and after it the slot readers of `action_reads.lua`.
pub fn bridge(lua: &Lua) -> mlua::Result<Table> {
    let bridge = lua.create_table()?;
    // `extra_slots()`: a list of the layer's own slots (121 to 360) that hold an action, nil for
    // none.
    bridge.set(
        "extra_slots",
        lua.create_function(|lua, ()| {
            let slots =
                super::action_find::extra_slots(&lua.app_data_ref::<Model>().expect("model"));
            Ok((!slots.is_empty()).then_some(slots))
        })?,
    )?;
    // `binding(index)`: the macro's id, cached spell (0 none, -1 a value that named nothing) and
    // its pet-book flag; nothing for an empty entry.
    bridge.set(
        "binding",
        lua.create_function(|lua, index: usize| {
            let model = lua.app_data_ref::<Model>().expect("model");
            let Some(id) = macro_id(&model, index) else {
                return Ok(mlua::MultiValue::new());
            };
            let b = model.macro_bindings.get(&id).copied().unwrap_or_default();
            (id, b.spell, b.pet_book).into_lua_multi(lua)
        })?,
    )?;
    // `set_binding(index, spell, pet, repaint)`: the cached spell written, and with `repaint` the
    // macro's slots repainted.
    bridge.set(
        "set_binding",
        lua.create_function(
            |lua, (index, spell, pet, paint): (usize, i64, bool, bool)| {
                let id = {
                    let model = lua.app_data_ref::<Model>().expect("model");
                    macro_id(&model, index)
                };
                let Some(id) = id else {
                    return Ok(false);
                };
                crate::script::tick::verb(lua, |model| {
                    model.macro_bindings.insert(
                        id,
                        MacroBinding {
                            spell: spell as i32,
                            pet_book: pet,
                        },
                    );
                    if paint {
                        repaint(model, id);
                    }
                });
                Ok(true)
            },
        )?,
    )?;
    bridge.set(
        "repaint",
        lua.create_function(|lua, index: usize| {
            let id = {
                let model = lua.app_data_ref::<Model>().expect("model");
                macro_id(&model, index)
            };
            if let Some(id) = id {
                crate::script::tick::verb(lua, |model| repaint(model, id));
            }
            Ok(())
        })?,
    )?;
    // `engine_parse(index)`: the engine's own derivation of the cached spell from the body
    // (`FUN_MACRO_PARSE_PRIMARY_SPELL`), the hand-back of a macro the layer stops describing.
    bridge.set(
        "engine_parse",
        lua.create_function(|lua, index: usize| {
            let aliases = crate::script::macros::bind::cast_aliases(lua);
            let book = crate::script::live::ask(lua, &crate::script::BookNow);
            let pet_book = crate::script::live::ask(lua, &crate::script::PetBookNow);
            let mut model = lua.app_data_mut::<Model>().expect("model");
            let model = &mut *model;
            let Some(view) = model.macros.get(index) else {
                return Ok(());
            };
            let (id, body) = (view.id, view.body.clone());
            let was = model.macro_bindings.get(&id).copied().unwrap_or_default();
            let next = crate::script::macros::bind::derive(
                &aliases,
                &body,
                book.as_ref().unwrap_or(&model.spellbook),
                pet_book.as_ref().unwrap_or(&model.pet_book),
                was,
            );
            model.macro_bindings.insert(id, next);
            Ok(())
        })?,
    )?;
    // `action_macro(slot)`: the macro index a 1-based action slot holds, nothing for another slot
    // or a macro that is gone.
    bridge.set(
        "action_macro",
        lua.create_function(|lua, slot: u32| {
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(model
                .actions
                .get(&slot)
                .and_then(|s| crate::script::action::macro_slot_id(s.kind, s.action))
                .and_then(|id| {
                    model
                        .macros
                        .index_of_id(id)
                        .filter(|_| model.macros.by_id(id).is_some())
                }))
        })?,
    )?;
    // `find_item(value)`: `FindByArg`, worn slots first, then bags 0-4: the item ID found (or
    // nil), then the ID the value names itself (nil for a name).
    bridge.set(
        "find_item",
        lua.create_function(|lua, value: Value| {
            let found = find_by_arg(lua, value)?;
            let id = found.place.map(|place| match place {
                FoundPlace::Worn(_, id) | FoundPlace::Bag(_, _, id) => id,
            });
            Ok((id, found.explicit))
        })?,
    )?;
    // `find_place(itemID)`: where `FindByArg` finds the item, `"worn", slot` or
    // `"bag", bag, slot`; nothing when not carried.
    bridge.set(
        "find_place",
        lua.create_function(|lua, id: u32| {
            Ok(
                match find_by_arg(lua, Value::Integer(i64::from(id)))?.place {
                    Some(FoundPlace::Worn(slot, _)) => (Some("worn"), Some(i64::from(slot)), None),
                    Some(FoundPlace::Bag(bag, slot, _)) => (Some("bag"), Some(bag), Some(slot)),
                    None => (None, None, None),
                },
            )
        })?,
    )?;
    // `book_spell(name)`: the engine's name → book resolver (rank suffixes included), the
    // player's book then the pet's: the spell ID and whether it came from the pet's book.
    bridge.set(
        "book_spell",
        lua.create_function(|lua, name: String| {
            let book = crate::script::live::ask(lua, &crate::script::BookNow);
            let pet_book = crate::script::live::ask(lua, &crate::script::PetBookNow);
            let model = lua.app_data_ref::<Model>().expect("model");
            match crate::script::resolve_spell_in_books(
                book.as_ref().unwrap_or(&model.spellbook),
                pet_book.as_ref().unwrap_or(&model.pet_book),
                &name,
            ) {
                Some(s) => (s.spell_id, s.pet).into_lua_multi(lua),
                None => Ok(mlua::MultiValue::new()),
            }
        })?,
    )?;
    Ok(bridge)
}
