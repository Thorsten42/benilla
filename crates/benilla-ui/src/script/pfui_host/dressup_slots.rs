//! ClassicAPI's `DressUpModel:UndressSlot(slotIndex)` (`model/DressUp.cpp`): one inventory slot's
//! step of `Undress`, handed to the dressing room ([`crate::script::dressup`]) as the stock verbs
//! are. Slots 16 and 17 are the held lanes; a slot outside 1-19 does nothing. Installed with the
//! layer, so the stock DressUpModel keeps 1.12's methods.
//!
//! What a pane wears is read from the dressing room at the call ([`DressUpWornQuery`]): the armor
//! it shows and the item of each attached hand lane, as ClassicAPI's worn list holds it.
//!
//! `IsGeoReady()` answers once the pane's copy has loaded; `IsSlotAllowed(slot)` and
//! `IsSlotVisible(slot)` answer the slots `TryOn` can fill: the hands always, an armor slot when
//! the pane holds a character model (the player's), as the worker's armor gate reads.
//! `SetSheathed(sheathed, hideWeapons)` hands the room its weapons' placement
//! ([`DressUpIntent::Sheathe`]); the Lua half keeps the flags for `GetSheathed`.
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
use crate::script::modelframe::with_model;
use crate::script::object::frame_handle_of;

/// What a pane holds, as ClassicAPI's `Pane::Model` and `M2::IsLoaded` read it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PaneModel {
    /// A model stands or is on its way (the DLL builds inside the call).
    pub has: bool,
    /// The copy stands and its model has loaded.
    pub loaded: bool,
    /// The model is a unit's character model, which takes armor (the worker's component gate).
    pub armor: bool,
}

/// The pane's model ([`PaneModel`]).
pub fn pane_model(lua: &Lua, this: &Table) -> mlua::Result<PaneModel> {
    with_model(lua, this, |m| {
        let Some(c) = &m.character else {
            return PaneModel::default();
        };
        let has = m.path.is_some() || c.copy.is_some() || c.pending();
        let loaded = !c.pending()
            && c.copy.is_some_and(|copy| {
                c.owned
                    .as_ref()
                    .is_some_and(|(build, _)| *build == copy.build)
            });
        PaneModel {
            has,
            loaded,
            armor: has && m.path.is_none() && c.guid != 0,
        }
    })
}

/// `IsSlotAllowed`'s gate (`Outfit::SlotAllowed`): the hands always, a component slot when the
/// model takes armor.
fn slot_allowed(slot: i64, armor: bool) -> bool {
    match slot {
        16 | 17 => true,
        1 | 3..=10 | 15 | 19 => armor,
        _ => false,
    }
}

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
    )?;
    methods.set(
        "IsGeoReady",
        lua.create_function(|lua, this: Table| Ok(pane_model(lua, &this)?.loaded))?,
    )?;
    for (name, usage) in [
        ("IsSlotAllowed", "IsSlotAllowed(slot)"),
        ("IsSlotVisible", "IsSlotVisible(slot)"),
    ] {
        methods.set(
            name,
            lua.create_function(move |lua, (this, slot): (Table, Value)| {
                let pane = pane_model(lua, &this)?;
                let Some(slot) = lua.coerce_number(slot)? else {
                    let name = super::message_history::display_name(&this)?;
                    return Err(mlua::Error::runtime(format!("Usage: {name}:{usage}")));
                };
                Ok(pane.has && slot_allowed(slot as i64, pane.armor))
            })?,
        )?;
    }
    Ok(())
}

/// `SetSheathed`'s placement, handed to the room.
pub fn sheathe(lua: &Lua, sheathed: bool, hide: bool) -> mlua::Result<()> {
    submit(lua, DressUpIntent::Sheathe { sheathed, hide })
}
