//! ClassicAPI's base-library additions that read the VM's stack, and `newproxy`.
//!
//! Follows ClassicAPI's `baselib/NewProxy.cpp`, `baselib/DebugLocals.cpp`.

use mlua::benilla_lua::value::V;
use mlua::benilla_lua::vm::{LuaError, Vm};
use mlua::benilla_lua::Value;
use mlua::Lua;

/// The tag of a `newproxy` userdata, which no host object carries.
const PROXY_TAG: u64 = 0x7072_6f78_7900_0001;

/// The registry key of the weak set of metatables `newproxy(true)` made (`kValidKey`).
const VALID_KEY: &[u8] = b"benilla.pfui.newproxy_metatables";

/// The weak set of valid metatables, made on first use: a table weak in keys and values that is
/// its own metatable (`PushValidSet`).
fn valid_set(vm: &mut Vm) -> mlua::benilla_lua::value::TableRef {
    let key = vm.str(VALID_KEY);
    if let Some(set) = vm.heap.table(vm.registry).get(key).as_table() {
        return set;
    }
    let set = vm.heap.new_table(0, 1);
    let mode = vm.str(b"__mode");
    let kv = vm.str(b"kv");
    let _ = vm.heap.table_mut(set).set(mode, kv);
    vm.heap.table_mut(set).meta = Some(set);
    let registry = vm.registry;
    let _ = vm.heap.table_mut(registry).set(key, Value::Table(set));
    set
}

/// `newproxy([proxy])`: a new empty userdata, with no metatable (`false` or none), a new one
/// marked valid (`true`), or the metatable of any value whose metatable is marked valid, a table
/// given one included; anything else is an error.
fn newproxy(vm: &mut Vm, nargs: usize) -> Result<usize, LuaError> {
    let arg = vm.arg(nargs, 0);
    let meta = match arg.unpack() {
        V::Nil | V::Bool(false) => None,
        V::Bool(true) => {
            let meta = vm.heap.new_table(0, 0);
            let set = valid_set(vm);
            let _ = vm
                .heap
                .table_mut(set)
                .set(Value::Table(meta), Value::Bool(true));
            Some(meta)
        }
        _ => {
            let meta = vm.heap.metatable(arg);
            let set = valid_set(vm);
            match meta {
                Some(meta) if vm.heap.table(set).get(Value::Table(meta)).truthy() => Some(meta),
                _ => return Err(vm.arg_error(1, "boolean or proxy expected")),
            }
        }
    };
    let proxy = vm.new_user(PROXY_TAG, meta);
    vm.push(proxy);
    Ok(1)
}

/// Where a function is defined, as `lua_getinfo`'s `S` reads it: a Lua function's chunk source
/// (the full name, `@` and all) and its first line; a native's `=[C]` and -1. A native, so an
/// error handler reads it while the raise is in flight.
fn function_source(vm: &mut Vm, nargs: usize) -> Result<usize, LuaError> {
    let V::Func(f) = vm.arg(nargs, 0).unpack() else {
        return Ok(0);
    };
    let (source, line) = match vm.heap.func(f) {
        mlua::benilla_lua::heap::FuncObj::Lua(l) => {
            let proto = l.proto();
            (proto.source.clone(), f64::from(proto.line_defined))
        }
        _ => (b"=[C]".as_slice().into(), -1.0),
    };
    let source = vm.str(&source);
    vm.push(source);
    vm.push(Value::Num(line));
    Ok(2)
}

/// `level` (counted from this native, as `debugstack` counts) as the count of its locals and of
/// its upvalues, then each name and value; nothing for a level with none to read.
fn frame_variables(vm: &mut Vm, nargs: usize) -> Result<usize, LuaError> {
    let level = vm.arg(nargs, 0).as_num().unwrap_or(1.0).max(0.0) as usize;
    let Some((locals, upvalues)) = vm.frame_variables(level) else {
        return Ok(0);
    };
    let count = locals.len() + upvalues.len();
    vm.push(Value::Num(locals.len() as f64));
    vm.push(Value::Num(upvalues.len() as f64));
    for (name, value) in locals.into_iter().chain(upvalues) {
        let name = vm.str(&name);
        vm.push(name);
        vm.push(value);
    }
    Ok(2 + 2 * count)
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    // `GetCallstackHeight()`: the call levels on the stack, the caller being level 1 and a native
    // function a level, as `debugstack` counts them.
    lua.globals().set(
        "GetCallstackHeight",
        lua.create_function(|lua, ()| {
            let mut height = 0usize;
            while lua.inspect_stack(height + 1, |_| ()).is_some() {
                height += 1;
            }
            Ok(height)
        })?,
    )?;
    lua.globals()
        .set("newproxy", lua.create_native("newproxy", newproxy)?)?;
    // Where a Lua function is defined, for `debuglocals`: its chunk and line; nothing for a native.

    lua.load(include_str!("baselib.lua"))
        .set_name("@benilla-pfui/baselib.lua")
        .call::<()>((
            lua.create_native("debuglocals", frame_variables)?,
            lua.create_native("debuglocals", function_source)?,
        ))
}
