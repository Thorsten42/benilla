//! `GetFramesRegisteredForEvent(event)`: the frames listening to an event, as separate values in
//! the order the dispatch walks them, nothing for an event no frame listens to or a name the
//! event table lacks. The name resolves among the events `RegisterEvent` knows, ClassicAPI's own
//! included, but only as written there: the lookup is case-sensitive.
//!
//! Follows ClassicAPI's `event/Registered.cpp`.

use mlua::{Lua, MultiValue, Value};

use crate::script::Model;

/// The frames registered for `event`, by frame id, in walk order.
fn registered(lua: &Lua, event: &str) -> Vec<u32> {
    let Some(mut model) = lua.app_data_mut::<Model>() else {
        return Vec::new();
    };
    let key = model
        .vm
        .event_key(event)
        .map(str::to_string)
        .or_else(|| super::extension_event(&model, event))
        // `Event::Custom::LookupByName` compares with `strcmp`: the name as the table holds it,
        // where `RegisterEvent` takes any case.
        .filter(|k| k == event);
    let Some(handles) = key.and_then(|k| model.event_to_frames.get(&k).cloned()) else {
        return Vec::new();
    };
    let mut ids = Vec::with_capacity(handles.len());
    for h in handles {
        if model.arena.frame(h).is_some() {
            ids.push(model.frame_id(h));
        }
    }
    ids
}

pub fn install(lua: &Lua) -> mlua::Result<()> {
    lua.globals().set(
        "GetFramesRegisteredForEvent",
        lua.create_function(|lua, event: Value| {
            // `lua_isstring`: a string or a number; anything else answers nothing.
            if !matches!(
                event,
                Value::String(_) | Value::Integer(_) | Value::Number(_)
            ) {
                return Ok(MultiValue::new());
            }
            let Some(event) = lua.coerce_string(event)? else {
                return Ok(MultiValue::new());
            };
            let event = event.to_string_lossy();
            registered(lua, &event)
                .into_iter()
                .map(|id| crate::script::object::frame_wrapper(lua, id).map(Value::Table))
                .collect()
        })?,
    )
}
