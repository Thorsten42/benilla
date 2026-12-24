//! ClassicAPI's `OnTextChanged(self, userInput)`: true when the box's last text change came from
//! the user's side (typing, a paste, a delete, Lua's `Insert`), false when `SetText` made it. The
//! bit is [`EditBoxState::user_input`], kept at 4.3.4's points: a delete and an insert that went
//! ahead set it, `SetText`'s insert clears it and its clear leaves it, and the fire clears it
//! after the script ran. 1.12 fires the script with no argument, so a stock VM keeps that.
//!
//! Follows ClassicAPI's `editbox/TextChanged.cpp`.

use crate::script::{event, Model};
use crate::widget::{EditBoxState, FrameHandle, KindState};
use mlua::{Lua, Value};

fn with_eb<T>(lua: &Lua, h: FrameHandle, f: impl FnOnce(&mut EditBoxState) -> T) -> Option<T> {
    let mut model = lua.app_data_mut::<Model>().expect("model");
    match model.arena.frame_mut(h).map(|fr| &mut fr.kind_state) {
        Some(KindState::EditBox(eb)) => Some(f(eb)),
        _ => None,
    }
}

/// The flush's `OnTextChanged` of box `h` (frame `id`) with its `userInput`, the bit cleared after
/// the script ran. `false` where the layer is not installed: the caller fires 1.12's.
pub(crate) fn fire(lua: &Lua, h: FrameHandle, id: u32) -> bool {
    if !super::xml::active(lua) {
        return false;
    }
    let user = with_eb(lua, h, |eb| eb.user_input).unwrap_or(false);
    if let Err(e) = event::fire_widget_handler(lua, id, "OnTextChanged", vec![Value::Boolean(user)])
    {
        lua.app_data_mut::<Model>()
            .expect("model")
            .record_lua_error(&e);
    }
    with_eb(lua, h, |eb| eb.user_input = false);
    true
}
