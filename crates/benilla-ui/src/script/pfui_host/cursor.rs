//! Read the stock cursor payload, without introducing a second cursor state.
//!
//! Follows ClassicAPI's `cursor/Info.cpp`.

use crate::script::action::ACTION_KIND_ITEM;
use crate::script::cursor::{CursorPayload, EQUIPMENT_BAG};
use mlua::{Lua, MultiValue, Value};

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.globals().set(
        "GetCursorInfo",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<crate::script::Model>().expect("model");
            let Some(payload) = &model.cursor else {
                return Ok(MultiValue::new());
            };
            let string = |s: &str| lua.create_string(s).map(Value::String);
            let number = |n: u32| Value::Integer(i64::from(n));
            // A drag-source item (modes 7 and 9) holds only its id: the plain link of the cached
            // record, or the id alone.
            let generic = |item_id: u32| -> mlua::Result<Vec<Value>> {
                if item_id == 0 {
                    return Ok(Vec::new());
                }
                let mut out = vec![string("item")?, number(item_id)];
                if let Some(t) = model.item_templates.get(&item_id) {
                    out.push(string(&crate::script::item_stats::item_link(
                        item_id, &t.name, t.quality,
                    ))?);
                }
                Ok(out)
            };
            let result = match payload {
                CursorPayload::Item(item) if item.bag == EQUIPMENT_BAG => generic(item.item_id)?,
                CursorPayload::Item(item) if item.item_id == 0 => Vec::new(),
                CursorPayload::Item(item) => {
                    let mut out = vec![string("item")?, number(item.item_id)];
                    if let Some(link) = item.link.as_deref().filter(|l| !l.is_empty()) {
                        out.push(string(link)?);
                    }
                    out
                }
                CursorPayload::Ammo(ammo) => generic(ammo.item_id)?,
                CursorPayload::Action(action) if action.kind == ACTION_KIND_ITEM => {
                    generic(action.action)?
                }
                // The equipment set cursor (`equipment_actions.lua` answers it first).
                CursorPayload::Action(_) => Vec::new(),
                // The book slot of the held spell, 0 when it has left the book.
                CursorPayload::Spell(spell) if spell.spell_id == 0 => Vec::new(),
                CursorPayload::Spell(spell) => vec![
                    string("spell")?,
                    number(
                        super::player_book(lua)
                            .slots
                            .iter()
                            .position(|slot| slot.spell_id == spell.spell_id)
                            .map_or(0, |at| at as u32 + 1),
                    ),
                    string("spell")?,
                    number(spell.spell_id),
                ],
                // The cursor holds the macro's id; its place in the table is answered, nothing
                // when it has none.
                CursorPayload::Macro(macro_) => match model.macros.index_of_id(macro_.id) {
                    Some(at) if macro_.id != 0 && at != 0 => {
                        vec![string("macro")?, number(at as u32)]
                    }
                    _ => Vec::new(),
                },
                CursorPayload::Merchant(item) => vec![string("merchant")?, number(item.row + 1)],
                CursorPayload::Money(money) => vec![string("money")?, number(money.copper)],
                CursorPayload::PetAction(_) => vec![string("petaction")?],
                // `PickupStablePet`'s index space is 0-based; Lua gets it plus one.
                CursorPayload::StablePet(pet) => {
                    vec![string("pet")?, number(u32::from(pet.slot) + 1)]
                }
            };
            Ok(MultiValue::from_vec(result))
        })?,
    )?;
    lua.globals().set(
        "CursorHasMacro",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<crate::script::Model>().expect("model");
            Ok(matches!(model.cursor, Some(CursorPayload::Macro(_))))
        })?,
    )
}
