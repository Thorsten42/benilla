//! `GameTooltip:SetFrameStack`'s engine half: its `OnTooltipSetFrameStack` signal, with the
//! highlighted object as `arg1`, fired before the tooltip shows (`benilla-pfui`'s
//! `frame_stack.lua` builds the lines).
//!
//! Follows ClassicAPI's `tooltip/FrameStack.cpp` and `tooltip/SetEvents.cpp`.

use mlua::{Function, Lua, Table, Value};

use crate::script::object::frame_handle_of;
use crate::script::Model;

/// `fire(tooltip, highlight)`: the tooltip's `OnTooltipSetFrameStack` script, an error reported
/// as a handler's is.
pub fn fire_function(lua: &Lua) -> mlua::Result<Function> {
    lua.create_function(|lua, (tooltip, highlight): (Table, Value)| {
        let h = frame_handle_of(lua, &tooltip)?;
        let id = lua.app_data_mut::<Model>().expect("model").frame_id(h);
        if let Err(e) = crate::script::event::fire_widget_handler(
            lua,
            id,
            "OnTooltipSetFrameStack",
            vec![highlight],
        ) {
            lua.app_data_mut::<Model>()
                .expect("model")
                .record_lua_error(&e);
        }
        Ok(())
    })
}
