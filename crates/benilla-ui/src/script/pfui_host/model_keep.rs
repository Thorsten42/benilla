//! ClassicAPI's `PlayerModel:SetKeepModelOnHide(keep)` / `GetKeepModelOnHide()`: a pane that keeps
//! its model holds it through a hide, and its show builds none while it still holds one, so the
//! model comes back as it was, with the camera `SetCamera` gave it. `SetUnit`, `RefreshUnit` and
//! `SetDisplayInfo` on a hidden pane drop the kept model first, and so does turning keep off
//! while hidden ([`crate::widget::ModelState::keeps_model`]). Installed by the layer, so a stock
//! PlayerModel keeps 1.12's surface. Follows ClassicAPI's `KeepOnHide.cpp`.
// Deviation: the drawn booth is the host's and goes with the hide all the same; the show builds
// it again from the kept copy, its arm and camera, so an animation restarts from its arm.
// Deviation: a dress-up pane's `Dress` is the host's dressing room, not `0x505b50`: on a hidden
// pane that keeps its model it drops nothing, and the show draws what the room holds.

use mlua::{Lua, Table, Value};

use crate::script::modelframe::{with_model, REG_PLAYERMODEL_METHODS};

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let Some(methods) = lua.named_registry_value::<Option<Table>>(REG_PLAYERMODEL_METHODS)? else {
        return Ok(()); // Glue has no PlayerModel.
    };
    methods.set(
        "SetKeepModelOnHide",
        lua.create_function(|lua, (this, keep): (Table, Value)| {
            // `Game::Lua::ToBoolean(L, 2)`: Lua truth.
            let keep = !matches!(keep, Value::Nil | Value::Boolean(false));
            let visible = {
                let h = crate::script::object::frame_handle_of(lua, &this)?;
                lua.app_data_ref::<crate::script::Model>()
                    .expect("model app_data")
                    .arena
                    .frame(h)
                    .is_some_and(|f| f.effective_visible)
            };
            with_model(lua, &this, |m| {
                let was = m.keeps_model();
                if let Some(c) = &mut m.character {
                    c.keep_on_hide = keep;
                }
                // Turning keep off while hidden drops the kept model (`DropIfHidden`).
                if was && !keep && !visible {
                    m.clear_file();
                }
            })
        })?,
    )?;
    methods.set(
        "GetKeepModelOnHide",
        lua.create_function(|lua, this: Table| with_model(lua, &this, |m| m.keeps_model()))?,
    )
}
