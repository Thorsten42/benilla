//! ClassicAPI's `DressUpModel:UndressSlot(slotIndex)` (`model/DressUp.cpp`): one inventory slot's
//! step of `Undress`, handed to the dressing room ([`crate::script::dressup`]) as the stock verbs
//! are. Slots 16 and 17 are the held lanes; a slot outside 1-19 does nothing. Installed with the
//! layer, so the stock DressUpModel keeps 1.12's methods.
//!
//! What a pane wears is read from the dressing room at the call ([`DressUpWornQuery`]): the armor
//! it shows and the item of each attached hand lane, as ClassicAPI's worn list holds it.
//!
//! Follows ClassicAPI's `model/DressUp.cpp`.

use mlua::{Lua, Table, Value};

use crate::script::live::{ask, LiveQuery};

/// The booth's worn items by inventory slot (index 0 is slot 1), 0 for an empty slot; `None`
/// while no pane is shown.
pub struct DressUpWornQuery;

impl LiveQuery for DressUpWornQuery {
    type Answer = Option<[u32; 19]>;
}

/// The worn list as Lua reads it: a table of 19 item IDs, or nil with no host or no shown pane.
pub fn worn(lua: &Lua) -> mlua::Result<Value> {
    match ask(lua, &DressUpWornQuery).flatten() {
        Some(slots) => Ok(Value::Table(lua.create_sequence_from(slots)?)),
        None => Ok(Value::Nil),
    }
}

use crate::script::dressup::{submit, DressUpIntent, REG_DRESSUPMODEL_METHODS};
use crate::script::object::frame_handle_of;

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let methods: Table = lua.named_registry_value(REG_DRESSUPMODEL_METHODS)?;
    methods.set(
        "UndressSlot",
        lua.create_function(|lua, (this, slot): (Table, Value)| {
            frame_handle_of(lua, &this)?;
            let Some(slot) = lua.coerce_number(slot)? else {
                // The usage names the pane (`ObjectDisplayName`: its name, else "<unnamed>").
                let name = match this.get::<Option<mlua::Function>>("GetName")? {
                    Some(get) => get.call::<Option<String>>(&this)?,
                    None => None,
                };
                let name = name.unwrap_or_else(|| "<unnamed>".to_owned());
                return Err(mlua::Error::runtime(format!(
                    "Usage: {name}:UndressSlot(slotIndex)"
                )));
            };
            if let Ok(slot @ 1..=19) = u8::try_from(slot as i64) {
                submit(lua, DressUpIntent::UndressSlot(slot))?;
            }
            Ok(())
        })?,
    )
}
