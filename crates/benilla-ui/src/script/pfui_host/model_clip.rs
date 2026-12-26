//! ClassicAPI's `Model:SetPortraitClip(enabled)`: the pane shows its picture inside the ellipse
//! inscribed in its rect, a circle on a square pane, whatever model or unit it shows later. It
//! answers whether the clip is on, which this renderer can always say yes to. Installed by the
//! layer, so a stock Model keeps 1.12's surface. Follows ClassicAPI's `model/PortraitClip.cpp`.
// Deviation: a pane partly past the screen's edge keeps the whole pane's ellipse, as benilla cuts
// such a pane where the reference squashes its picture into the part on the screen, and with it
// the ellipse.

use mlua::{Lua, Table, Value};

use crate::script::modelframe::{with_model, REG_MODEL_METHODS};

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.named_registry_value::<Table>(REG_MODEL_METHODS)?.set(
        "SetPortraitClip",
        lua.create_function(|lua, (this, enabled): (Table, Value)| {
            // `Game::Lua::ToBoolean(L, 2)`: Lua truth.
            let round = !matches!(enabled, Value::Nil | Value::Boolean(false));
            with_model(lua, &this, |m| {
                m.round = round;
                round
            })
        })?,
    )
}
