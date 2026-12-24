//! ClassicAPI's `PlayerModel:ApplySpellVisualKit(spellVisualKitID [, oneShot])`: a spell's visual
//! kit on the pane's model, the char-select ghost's routine (`0x004727F0`) for any kit. The pane
//! keeps the call ([`crate::widget::CharacterPane::apply_kit`]); the app hangs the kit's effect
//! models at the copy's attachments and applies its tint and alpha. A kit id with no row, or a pane
//! with no model, does nothing. Installed by the layer, so a stock PlayerModel keeps 1.12's
//! surface.
//!
//! Follows ClassicAPI's `model/VisualKit.cpp`.

use mlua::{Lua, Table, Value};

use crate::script::live::ask;
use crate::script::modelframe::{with_model, REG_PLAYERMODEL_METHODS};
use crate::script::object::frame_handle_of;
use crate::script::Model;

use super::model_scene::VisualKitQuery;

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let Some(methods) = lua.named_registry_value::<Option<Table>>(REG_PLAYERMODEL_METHODS)? else {
        return Ok(()); // Glue has no PlayerModel.
    };
    methods.set(
        "ApplySpellVisualKit",
        lua.create_function(|lua, (this, kit, one_shot): (Table, Value, Value)| {
            with_model(lua, &this, |_| ())?;
            let Some(kit) = lua.coerce_number(kit)? else {
                return Err(mlua::Error::runtime(
                    "Usage: ApplySpellVisualKit(spellVisualKitID [, oneShot])",
                ));
            };
            // `static_cast<uint32_t>` of the number: truncated, wrapped.
            let kit = kit as i64 as u32;
            if ask(lua, &VisualKitQuery(kit)).flatten().is_none() {
                return Ok(());
            }
            let one_shot = !matches!(one_shot, Value::Nil | Value::Boolean(false));
            let handle = frame_handle_of(lua, &this)?;
            lua.app_data_mut::<Model>()
                .expect("model app_data")
                .apply_pane_kit(handle, kit, one_shot);
            Ok(())
        })?,
    )?;
    Ok(())
}
