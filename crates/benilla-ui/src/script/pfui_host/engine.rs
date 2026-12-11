//! The engine half of ClassicAPI functions that read the VM's own tables.
//!
//! Follows ClassicAPI's `event/Util.cpp`.

use mlua::{Lua, Value};

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    let utils = lua.create_table()?;
    // Whether the engine's event table names the event.
    utils.set(
        "IsEventValid",
        lua.create_function(|lua, name: Value| {
            // `Script_IsEventValid` (`event/Util.cpp`): a string or a number, else its usage as
            // an argument error; "" is no event.
            let name = match &name {
                Value::String(name) => name.to_string_lossy(),
                Value::Integer(_) | Value::Number(_) => lua
                    .coerce_string(name.clone())?
                    .map(|s| s.to_string_lossy())
                    .unwrap_or_default(),
                _ => {
                    return Err(mlua::Error::runtime(super::arg_error(
                        1,
                        "IsEventValid",
                        "Usage: local valid = C_EventUtils.IsEventValid(eventName)",
                    )))
                }
            };
            if name.is_empty() {
                return Ok(false);
            }
            // `LookupByName`: the engine's table by `strcmp`, the stock events and those the
            // DLLs reserve.
            let model = lua.app_data_ref::<crate::script::Model>().expect("model");
            if model.vm.event_key(&name) == Some(name.as_str()) {
                return Ok(true);
            }
            drop(model);
            let reserved: Option<mlua::Table> = lua.named_registry_value(super::RESERVED_EVENTS)?;
            Ok(reserved.is_some_and(|set| set.raw_get::<bool>(name.as_str()).unwrap_or(false)))
        })?,
    )?;
    lua.globals().set("C_EventUtils", utils)
}
