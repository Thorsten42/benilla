//! ClassicAPI's EditBox `OnArrowPressed(self, key)` script: after the focused box took an arrow
//! key, its handler runs with the key's name. LEFT and RIGHT run in every box; UP and DOWN only in a
//! single-line box with Alt up (a multi-line box moves a row there). A box in alt-arrow mode
//! declines the arrows without Alt, so it runs the script only for LEFT and RIGHT with Alt down.
//! A handler's return does nothing: the arrow stays with the box.
//!
//! Follows ClassicAPI's `editbox/ArrowPressed.cpp`.

use crate::script::Model;
use crate::widget::KindState;
use mlua::{Lua, Value};

/// After the focused box took the arrow `key` ("LEFT", "RIGHT", "UP" or "DOWN") with `alt` down
/// or up: its `OnArrowPressed`, when the key is one the script follows.
pub(crate) fn after_key(lua: &Lua, key: &str, alt: bool) {
    let id = {
        let mut model = lua.app_data_mut::<Model>().expect("model");
        let Some(h) = model.focused_editbox else {
            return;
        };
        let multi_line = match model.arena.frame(h).map(|f| &f.kind_state) {
            Some(KindState::EditBox(eb)) => eb.multi_line,
            _ => return,
        };
        match key {
            "LEFT" | "RIGHT" => {}
            "UP" | "DOWN" if !multi_line && !alt => {}
            _ => return,
        }
        model.frame_id(h)
    };
    let fired = lua.create_string(key).and_then(|key| {
        let key = vec![Value::String(key)];
        crate::script::event::fire_widget_handler(lua, id, "OnArrowPressed", key)
    });
    if let Err(e) = fired {
        lua.app_data_mut::<Model>()
            .expect("model")
            .record_lua_error(&e);
    }
}
