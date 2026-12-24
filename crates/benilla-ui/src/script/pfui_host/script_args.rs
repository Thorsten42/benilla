//! The value 3.3.5 passes after a script's own (`frame/ScriptArgs.cpp`): a click script's `down`,
//! `OnMouseUp`'s `upInside`, `OnEnter` and `OnLeave`'s `motion`, a slider's `userInput`. It goes to
//! a handler that takes arguments, as the last argument and as the next `argN`; a handler written
//! for 1.12, with no parameters, keeps 1.12's globals, and so does every one while
//! `SetModernScriptArgs(false)` holds.
//!
//! Follows ClassicAPI's `frame/ScriptArgs.cpp`.

use mlua::{Function, Lua, Table, Value};

/// Registry key of the weak table `wrapper -> { functions }` ([`forwards`]).
const FORWARDS: &str = "benilla.pfui.script_forwards";

/// How deep wrappers may nest before one counts as taking arguments.
const MAX_WRAPPERS: u32 = 32;

/// The trailing value of the run of `script` on frame `id` that starts now, if it has one.
pub(crate) fn trailing(lua: &Lua, id: u32, script: &str) -> Option<bool> {
    match script {
        "OnClick" | "PreClick" | "PostClick" => super::click_events::down(lua, id),
        "OnMouseUp" => super::click_events::up_inside(lua, id),
        "OnEnter" | "OnLeave" => Some(super::enter_leave_motion::motion(lua, id)),
        "OnValueChanged" => super::slider_pages::user_input(lua, id),
        _ => None,
    }
}

/// `extra`, the script's values, with the run's trailing one for a handler that takes arguments.
pub(super) fn with_trailing(
    lua: &Lua,
    handler: &Function,
    mut extra: Vec<Value>,
    trailing: Option<bool>,
) -> Vec<Value> {
    if let Some(value) = trailing {
        if super::frame_extras::modern_args(lua) && takes_args(lua, handler, 0) {
            extra.push(Value::Boolean(value));
        }
    }
    extra
}

/// The table a wrapper of handlers notes what it calls in: a hook's wrapper, a joined XML handler.
/// It takes arguments when one of its functions does, whatever its own parameters are.
pub fn forwards(lua: &Lua) -> mlua::Result<Table> {
    if let Some(table) = lua.named_registry_value::<Option<Table>>(FORWARDS)? {
        return Ok(table);
    }
    let table = lua.create_table()?;
    let weak = lua.create_table()?;
    weak.set("__mode", "k")?;
    table.set_metatable(Some(weak))?;
    lua.set_named_registry_value(FORWARDS, table.clone())?;
    Ok(table)
}

fn takes_args(lua: &Lua, handler: &Function, depth: u32) -> bool {
    let wrapped = forwards(lua)
        .and_then(|table| table.raw_get::<Option<Table>>(handler.clone()))
        .ok()
        .flatten();
    let Some(wrapped) = wrapped else {
        return handler.takes_args();
    };
    depth >= MAX_WRAPPERS
        || wrapped
            .sequence_values::<Function>()
            .flatten()
            .any(|f| takes_args(lua, &f, depth + 1))
}
