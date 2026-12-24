//! The layer's own view of the globals. ClassicAPI's C++ calls the engine's functions and its own
//! by address, so a function an addon puts in a global's place never reaches it, and one that
//! wraps `GetContainerItemInfo` around `C_Container.GetContainerItemInfo` does not call itself.
//! The layer's Lua files run in a table of their own for the same: while the layer installs it is
//! empty and passes every read and write on to the globals; [`freeze`] then puts the functions
//! the globals hold into it, before FrameXML and any addon load. Everything else (FrameXML's
//! functions and tables, the mixins, the constants) is read off the globals at the call, and so
//! is a function the DLL looks up by name itself (`PushGlobalFunction`): `attributes.lua` runs in
//! the globals, `macro_display.lua` names `_G`.

use mlua::{FromLua, FromLuaMulti, IntoLuaMulti, Lua, Table, Value};

const OWN: &str = "benilla.pfui.own_globals";

/// The table the layer's Lua files run in. `getfenv` on one of their functions answers the
/// globals (5.1's `__environment` stand-in), as it does for the DLL's C functions.
pub fn table(lua: &Lua) -> mlua::Result<Table> {
    if let Some(own) = lua.named_registry_value::<Option<Table>>(OWN)? {
        return Ok(own);
    }
    let own = lua.create_table()?;
    let meta = lua.create_table()?;
    let globals = lua.globals();
    for name in ["__index", "__newindex", "__environment"] {
        meta.raw_set(name, &globals)?;
    }
    own.set_metatable(Some(meta))?;
    lua.set_named_registry_value(OWN, &own)?;
    Ok(own)
}

/// From here on the layer calls the functions the globals hold now, whatever takes their names
/// later. Called once everything of the layer is in and nothing else has loaded.
pub fn freeze(lua: &Lua) -> mlua::Result<()> {
    let own = table(lua)?;
    for pair in lua.globals().pairs::<Value, Value>() {
        let (name, value) = pair?;
        if matches!(value, Value::Function(_)) {
            own.raw_set(name, value)?;
        }
    }
    Ok(())
}

/// A global as the layer's own code reads it at a call.
pub fn get<T: FromLua>(lua: &Lua, name: &str) -> mlua::Result<T> {
    table(lua)?.get(name)
}

/// Calls the function `name` as the layer's own code does.
pub fn call<R: FromLuaMulti>(lua: &Lua, name: &str, args: impl IntoLuaMulti) -> mlua::Result<R> {
    get::<mlua::Function>(lua, name)?.call(args)
}
