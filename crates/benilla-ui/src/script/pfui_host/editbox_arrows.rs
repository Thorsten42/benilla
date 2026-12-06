//! ClassicAPI's EditBox `OnArrowPressed(self, key)` script: after the focused box took an arrow
//! key, the dispatch `benilla-pfui`'s `modern_widgets.lua` keeps under [`ARROW_PRESSED`] runs the
//! box's handler with the key's name. LEFT and RIGHT run in every box; UP and DOWN only in a
//! single-line box with Alt up (a multi-line box moves a row there). A box in alt-arrow mode
//! declines the arrows without Alt, so it runs the script only for LEFT and RIGHT with Alt down.
//! A handler's return does nothing: the arrow stays with the box.
//!
//! Follows ClassicAPI's `editbox/ArrowPressed.cpp`.

use crate::script::Model;
use crate::widget::KindState;
use mlua::{Function, Lua};

/// Registry key of the dispatch, `function(editBox, key)`.
pub const ARROW_PRESSED: &str = "benilla.pfui.editbox_arrow_pressed";

/// After the focused box took the arrow `key` ("LEFT", "RIGHT", "UP" or "DOWN") with `alt` down
/// or up: its `OnArrowPressed`, when the key is one the script follows.
pub(crate) fn after_key(lua: &Lua, key: &str, alt: bool) {
    let Ok(Some(dispatch)) = lua.named_registry_value::<Option<Function>>(ARROW_PRESSED) else {
        return;
    };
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
    let result = crate::script::object::frame_wrapper(lua, id)
        .and_then(|frame| dispatch.call::<()>((frame, key)));
    if let Err(e) = result {
        lua.app_data_mut::<Model>()
            .expect("model")
            .record_lua_error(&e);
    }
}
