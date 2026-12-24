//! `GetFramesRegisteredForEvent(event)`: the frames listening to an event, as separate values in
//! the order the dispatch walks them, nothing for an event no frame listens to or a name the
//! event table lacks. The name resolves among the events `RegisterEvent` knows, ClassicAPI's own
//! included, but only as written there: the lookup is case-sensitive.
//!
//! The DLL listens and runs each frame without a frame of its own; the ones the layer makes for it
//! are on no list an addon can walk, so one that silences an event's listeners leaves them be.
//!
//! Follows ClassicAPI's `event/Registered.cpp`.

use mlua::{Lua, MultiValue, Value};

use crate::script::Model;

/// The id the next frame gets, for [`hide_frames_since`].
pub fn next_frame_id(lua: &Lua) -> u32 {
    lua.app_data_ref::<Model>().map_or(0, |m| m.next_id)
}

/// Leaves the frames made from id `from` on, the layer's own, out of `EnumerateFrames`,
/// `GetNumFrames` and `GetFramesRegisteredForEvent`.
pub fn hide_frames_since(lua: &Lua, from: u32) {
    if let Some(mut model) = lua.app_data_mut::<Model>() {
        model.layer_frames = from..model.next_id;
    }
}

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
            let id = model.frame_id(h);
            if !model.layer_frames.contains(&id) {
                ids.push(id);
            }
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
