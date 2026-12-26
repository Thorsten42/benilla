//! Read the stock cursor payload, without introducing a second cursor state.
//!
//! Follows ClassicAPI's `cursor/Info.cpp`.

use crate::script::action::ACTION_KIND_ITEM;
use crate::script::cursor::CursorPayload;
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
            // A bar's item and the ammo (modes 7 and 9) hold only an id: the plain link of the cached
            // record, or the id alone. A bag's or a worn item (mode 1) has its own link.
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
                // The slot of the held spell in the player's book, else in the pet's; 0 when it has
                // left both.
                CursorPayload::Spell(spell) if spell.spell_id == 0 => Vec::new(),
                CursorPayload::Spell(spell) => {
                    let at = |slots: &[crate::script::SpellSlotView]| {
                        slots
                            .iter()
                            .position(|slot| slot.spell_id == spell.spell_id)
                    };
                    let (slot, book) = match at(&super::player_book(lua).slots) {
                        Some(slot) => (slot as u32 + 1, "spell"),
                        None => match at(&super::pet_book(lua).slots) {
                            Some(slot) => (slot as u32 + 1, "pet"),
                            None => (0, "spell"),
                        },
                    };
                    vec![
                        string("spell")?,
                        number(slot),
                        string(book)?,
                        number(spell.spell_id),
                    ]
                }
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
    )?;
    // C_Cursor.GetCursorItem(): the location of the bag or worn item the cursor holds; nothing for
    // any other cursor, an item it holds by its id alone among them.
    let api = lua.create_table()?;
    api.set(
        "GetCursorItem",
        lua.create_function(|lua, ()| {
            let held = {
                let model = lua.app_data_ref::<crate::script::Model>().expect("model");
                match &model.cursor {
                    Some(CursorPayload::Item(item)) => item.guid,
                    _ => 0,
                }
            };
            let location = match held {
                0 => None,
                guid => super::items::location_of(lua, guid)?,
            };
            Ok(location.map_or_else(MultiValue::new, |table| {
                MultiValue::from_vec(vec![Value::Table(table)])
            }))
        })?,
    )?;
    lua.globals().set("C_Cursor", api)
}
