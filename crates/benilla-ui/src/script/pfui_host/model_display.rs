//! ClassicAPI's `PlayerModel:SetDisplayInfo(displayID)` (`model/DisplayInfo.cpp`): the pane shows
//! a creature display, dressed as the creature, with no unit behind it. It is the subject the
//! stable's display-only paperdoll uses ([`crate::script::Model::set_pane_display`]); `SetUnit`
//! clears it again. Display 0 changes nothing. Installed by the layer, so a stock PlayerModel
//! keeps 1.12's surface. `PlayerModel:SetCreature(creatureID [, displayID])` shows the display of
//! the creature cache's record, read at the call without asking, or `displayID` in its place;
//! an uncached creature changes nothing.
//!
//! Follows ClassicAPI's `model/DisplayInfo.cpp`.

use mlua::{Lua, Table, Value};

use crate::script::modelframe::{with_model, REG_PLAYERMODEL_METHODS};
use crate::script::object::frame_handle_of;
use crate::script::Model;

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let Some(methods) = lua.named_registry_value::<Option<Table>>(REG_PLAYERMODEL_METHODS)? else {
        return Ok(()); // Glue has no PlayerModel.
    };
    methods.set(
        "SetDisplayInfo",
        lua.create_function(|lua, (this, display): (Table, Value)| {
            with_model(lua, &this, |_| ())?;
            let Some(display) = lua.coerce_number(display)? else {
                return Err(mlua::Error::runtime("Usage: SetDisplayInfo(displayID)"));
            };
            let display = display as u32;
            if display == 0 {
                return Ok(());
            }
            let handle = frame_handle_of(lua, &this)?;
            lua.app_data_mut::<Model>()
                .expect("model app_data")
                .set_pane_display(handle, display);
            Ok(())
        })?,
    )?;
    // SetItem(itemID [, appearanceModID, itemVisualID]) (`model/ItemDisplay.cpp`): a number, or
    // the usage line; the visual only when the fourth argument is a number. appearanceModID has
    // no meaning without item appearance mods.
    methods.set(
        "SetItem",
        lua.create_function(
            |lua, (this, item, _modifier, visual): (Table, Value, Value, Value)| {
                with_model(lua, &this, |_| ())?;
                let Some(item) = lua.coerce_number(item)? else {
                    return Err(mlua::Error::runtime(
                        "Usage: SetItem(itemID [, appearanceModID, itemVisualID])",
                    ));
                };
                let visual = lua.coerce_number(visual)?.map_or(0, |v| v as i64 as u32);
                let handle = frame_handle_of(lua, &this)?;
                lua.app_data_mut::<Model>()
                    .expect("model app_data")
                    .set_pane_item(
                        handle,
                        crate::widget::PaneItem {
                            entry: item as i64 as u32,
                            visual,
                        },
                    );
                Ok(())
            },
        )?,
    )?;
    methods.set(
        "SetCreature",
        lua.create_function(|lua, (this, creature, display): (Table, Value, Value)| {
            with_model(lua, &this, |_| ())?;
            let Some(creature) = lua.coerce_number(creature)? else {
                return Err(mlua::Error::runtime(
                    "Usage: SetCreature(creatureID [, displayID])",
                ));
            };
            let creature = creature as u32;
            if creature == 0 {
                return Ok(());
            }
            let Some(record) = super::data_loads::creature_record(lua, creature) else {
                return Ok(());
            };
            let display = match lua.coerce_number(display)? {
                Some(display) => display as u32,
                None => record.display_id,
            };
            // `ShowDisplayID` ignores display 0.
            // Deviation: a cached record with no display changes nothing too; the DLL hands the
            // record to the pane (`Pane::SetDisplay`), whose model for display 0 is not read.
            if display == 0 {
                return Ok(());
            }
            let handle = frame_handle_of(lua, &this)?;
            lua.app_data_mut::<Model>()
                .expect("model app_data")
                .set_pane_display(handle, display);
            Ok(())
        })?,
    )
}
