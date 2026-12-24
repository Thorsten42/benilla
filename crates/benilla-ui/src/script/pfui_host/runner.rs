//! How the parts of the layer written in Lua run a script or a callback: as the engine's runners
//! do, under the error function `[0x8722c8]`. So an error reaches the script error handler where
//! it is raised, its call stack whole, and the host's log, and the caller goes on. A run is timed
//! for the addon it belongs to ([`addon_times`]). And the later clients' protected calls, which run
//! the same way: `securecall`, `securecallfunction`, `securecallmethod` and `secureexecuterange`.
//!
//! Follows ClassicAPI's `Game::Lua::PushErrorHandler`, `frame/ScriptArgs.cpp` and
//! `baselib/SecureCall.cpp`.

use mlua::{Function, Lua, MultiValue, Table, Value};

use super::addon_times::{self, Of};
use crate::script::{origin, stdlib, Model};

/// Call `func`, whatever it is, under the error function.
fn protected(lua: &Lua, func: Value, args: MultiValue) -> mlua::Result<MultiValue> {
    let func = match func {
        Value::Function(f) => f,
        // A value that is no function is called all the same: its `__call`, or the error.
        other => lua.create_function(move |lua, args: MultiValue| {
            lua.call_value::<MultiValue>(&other, args)
        })?,
    };
    origin::within(origin::Origin::Script, || {
        stdlib::with_capture(|| match stdlib::error_function(lua) {
            Some(h) => func.call_under::<MultiValue>(&h, args),
            None => func.call::<MultiValue>(args),
        })
    })
}

fn record(lua: &Lua, error: &mlua::Error) {
    if let Some(mut model) = lua.app_data_mut::<Model>() {
        model.record_lua_error(error);
    }
}

/// `CallProtected`: the function's results, or nothing once it failed.
fn results(lua: &Lua, func: Value, args: MultiValue) -> MultiValue {
    protected(lua, func, args).unwrap_or_else(|e| {
        record(lua, &e);
        MultiValue::new()
    })
}

/// The protected calls, on either Lua state. Nothing is checked first: calling a value that is no
/// function is an error like any other.
pub fn install_secure_calls(lua: &Lua) -> mlua::Result<()> {
    let globals = lua.globals();
    // A string names a global, read through the globals table's metamethods.
    globals.set(
        "securecall",
        lua.create_function(|lua, (func, args): (Value, MultiValue)| {
            let func = match func {
                Value::String(name) => lua.globals().get::<Value>(name)?,
                other => other,
            };
            Ok(results(lua, func, args))
        })?,
    )?;
    globals.set(
        "securecallfunction",
        lua.create_function(|lua, (func, args): (Value, MultiValue)| Ok(results(lua, func, args)))?,
    )?;
    // `object[method](object, ...)`, the method read raw; an object that is no table calls nil.
    globals.set(
        "securecallmethod",
        lua.create_function(
            |lua, (object, method, mut args): (Value, Value, MultiValue)| {
                let func = match &object {
                    Value::Table(t) => t.raw_get::<Value>(method)?,
                    _ => Value::Nil,
                };
                args.push_front(object);
                Ok(results(lua, func, args))
            },
        )?,
    )?;
    // `func(key, value, ...)` for each entry, the walk going on past a failed one; nothing for a
    // value that is no table.
    globals.set(
        "secureexecuterange",
        lua.create_function(|lua, (entries, func, extra): (Value, Value, MultiValue)| {
            let Value::Table(entries) = entries else {
                return Ok(());
            };
            for entry in entries.pairs::<Value, Value>() {
                let (key, value) = entry?;
                let mut args = extra.clone();
                args.push_front(value);
                args.push_front(key);
                results(lua, func.clone(), args);
            }
            Ok(())
        })?,
    )
}

/// The three functions the layer's Lua takes, in one table:
///
/// * `owner()`: whom an object made now belongs to, a number or nil, kept with it for its runs.
/// * `script(owner, object, handler, ...)`: a script of an `object` that is no frame, `this` and
///   `arg1..` set around the run ([`super::invoke_handler`]).
/// * `call(owner, func, ...)`: a callback; true and its results, or false once it failed.
pub fn functions(lua: &Lua) -> mlua::Result<Table> {
    let runner = lua.create_table()?;
    runner.set(
        "owner",
        lua.create_function(|lua, ()| Ok(addon_times::owner(lua)))?,
    )?;
    runner.set(
        "script",
        lua.create_function(
            |lua, (owner, object, handler, args): (Option<u32>, Table, Function, MultiValue)| {
                let of = Of::Owner(owner);
                let extra = args.into_vec();
                if let Err(e) = super::invoke_handler(lua, of, object, &handler, false, extra, None)
                {
                    record(lua, &e);
                }
                Ok(())
            },
        )?,
    )?;
    runner.set(
        "call",
        lua.create_function(
            |lua, (owner, func, args): (Option<u32>, Value, MultiValue)| {
                let timed = addon_times::run(lua, Of::Owner(owner));
                let outcome = protected(lua, func, args);
                drop(timed);
                Ok(match outcome {
                    Ok(mut results) => {
                        results.push_front(Value::Boolean(true));
                        results
                    }
                    Err(e) => {
                        record(lua, &e);
                        MultiValue::from_vec(vec![Value::Boolean(false)])
                    }
                })
            },
        )?,
    )?;
    Ok(runner)
}
