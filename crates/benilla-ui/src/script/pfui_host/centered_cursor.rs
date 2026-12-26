//! ClassicAPI's `IsCursorVisible()`, a boolean, and `GetCursorCenterPosition()`: where a centred cursor
//! sits, the middle of the screen at `CursorCenteredYPos` of its height (0 the bottom), in
//! `GetCursorPosition`'s units. Only mouse-look hides the cursor here, as no gamepad does. Both are on
//! the glue screens too.
//!
//! Follows ClassicAPI's `gamepad/Cursor.cpp`.

use mlua::Lua;

use crate::script::binding_abi::s_str_to_float;
use crate::script::live::ask;
use crate::script::{cvar_text, FreelookQuery, Model};

/// `CenteredY`: the CVar's height, its default where no one registered it, within the screen.
fn centered_y(lua: &Lua) -> f32 {
    cvar_text(lua, "CursorCenteredYPos")
        .map_or(0.6, |text| s_str_to_float(&text) as f32)
        .clamp(0.0, 1.0)
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    g.set(
        "IsCursorVisible",
        lua.create_function(|lua, ()| Ok(!ask(lua, &FreelookQuery).unwrap_or(false)))?,
    )?;
    g.set(
        "GetCursorCenterPosition",
        lua.create_function(|lua, ()| {
            let y = centered_y(lua);
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let screen = model.screen;
            let x = (screen.left + screen.right) * 0.5;
            let y = screen.bottom + (screen.top - screen.bottom) * y;
            Ok(model.layout_space().cursor(x, y))
        })?,
    )
}
