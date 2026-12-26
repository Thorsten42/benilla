//! ClassicAPI's base-library additions that read the VM's stack, `newproxy`, and the functions
//! it registers in both Lua states (`both_states.lua`, `curves.lua`, `formatters.lua`,
//! `gamepad.lua`), with the
//! table border they measure and the host's loose-file probe they ask.
//!
//! Follows ClassicAPI's `baselib/NewProxy.cpp`, `baselib/DebugLocals.cpp`,
//! `baselib/DebugStack.cpp`, `coroutine/Library.cpp`, `table/Border.h`, `table/Freeze.cpp` and
//! `texture/Load.cpp` (`IsLooseFile`).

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

/// The registry key of the host's loose-file probe ([`set_loose_texture_probe`]).
const LOOSE_TEXTURE_PROBE: &str = "benilla.pfui.loose_texture_probe";

/// `border(t)`: the border 5.1's `#` gives a table (its `luaH_getn` search); 0 for any other value.
fn border(vm: &mut Vm, nargs: usize) -> Result<usize, LuaError> {
    let n = match vm.arg(nargs, 0).unpack() {
        V::Table(t) => vm.heap.table(t).length(),
        _ => 0,
    };
    vm.push(Value::Num(n as f64));
    Ok(1)
}

/// `table.freeze(t)` (`table/Freeze.cpp`): the table read-only for good ([`Table::frozen`]),
/// returning the value on top of the stack, as the DLL pushes nothing (so `freeze(t)` is `t`).
/// Deviation: tables carry no taint of their own here, so the DLL's refusal to let tainted code
/// freeze a table another context made never applies.
///
/// [`Table::frozen`]: mlua::benilla_lua::table::Table::frozen
fn freeze(vm: &mut Vm, nargs: usize) -> Result<usize, LuaError> {
    let t = vm.check_table(nargs, 1)?;
    vm.heap.table_mut(t).frozen = true;
    let top = vm.arg(nargs, nargs - 1);
    Ok(vm.ret1(top))
}

/// `table.isfrozen(t)`.
fn isfrozen(vm: &mut Vm, nargs: usize) -> Result<usize, LuaError> {
    let t = vm.check_table(nargs, 1)?;
    let frozen = vm.heap.table(t).frozen;
    Ok(vm.ret1(Value::Bool(frozen)))
}

/// Seat the host's answer to whether a texture path opens as a loose file, not from the archives
/// (`Texture::IsLooseFile`): the same file names an interface texture's open tries.
pub fn set_loose_texture_probe(
    lua: &Lua,
    probe: impl Fn(&str) -> bool + 'static,
) -> mlua::Result<()> {
    let probe = lua.create_function(move |_, path: String| Ok(probe(&path)))?;
    lua.set_named_registry_value(LOOSE_TEXTURE_PROBE, probe)
}

/// The registry key of the layer's private table the both-states chunks share with the duration
/// objects: the formatter test and text, the curve test and value, the default abbreviations.
pub(super) const SHARED: &str = "benilla.pfui.shared";

/// `debugstack(thread, ...)`'s levels (`baselib/DebugStack.cpp`): the engine's `debugstack`
/// (argument 2) called with the rest while the coroutine's stack and frames are the VM's, so its
/// own frame is level 0 above the coroutine's innermost. A dead coroutine has no levels.
fn thread_stack(vm: &mut Vm, nargs: usize) -> Result<usize, LuaError> {
    let V::Thread(co) = vm.arg(nargs, 0).unpack() else {
        return Err(vm.arg_error(1, "thread expected"));
    };
    let f = vm.arg(nargs, 1);
    let rest = vm.args(nargs).get(2..).unwrap_or(&[]).to_vec();
    let r = vm.with_thread_levels(co, |vm| vm.protected(|vm| vm.call_value(f, &rest, 1)));
    match r {
        None => Ok(vm.ret_str(b"")),
        Some(Ok(v)) => Ok(vm.ret1(v.first().copied().unwrap_or(Value::Nil))),
        Some(Err(e)) => Err(vm.throw(e)),
    }
}

/// ClassicAPI's `coroutine` library (`coroutine/Library.cpp`): 5.1's six functions on the VM's
/// coroutines, in a `coroutine` table made if absent.
fn install_coroutines(lua: &Lua) -> mlua::Result<()> {
    let globals = lua.globals();
    let table = match globals.get::<Option<mlua::Table>>("coroutine")? {
        Some(t) => t,
        None => {
            let t = lua.create_table()?;
            globals.set("coroutine", t.clone())?;
            t
        }
    };
    for (name, f) in mlua::benilla_lua::coroutine_library() {
        table.set(name, lua.create_native(name, f)?)?;
    }
    Ok(())
}

/// The functions ClassicAPI registers in both states (`both_states.lua`, `curves.lua`,
/// `formatters.lua`, `gamepad.lua`), over one private table: the host's answers (`border`,
/// `ruleText`, `pendingError`, `loose_texture`, `tick_elapsed`, `cvar`, `defaultAbbreviations`, the
/// arithmetic of
/// [`super::curve_eval`]) and what the chunks leave for the rest of the layer (`argError`,
/// `finiteFloat`, `cursor_pass`, `isFormatter`, `format`, `isCurve`, `evaluateCurve`). The
/// abbreviated formatter's defaults are `numbers.lua`'s: the global the game state has, or in a
/// state without it the chunk run in a table of its own, so the glue state gains no
/// `localization/Numbers.cpp` name.
pub(super) fn install_both_states(lua: &Lua) -> mlua::Result<()> {
    install_coroutines(lua)?;
    let shared = lua.create_table()?;
    shared.set("border", lua.create_native("border", border)?)?;
    shared.set(
        "ruleText",
        lua.create_native("format", super::rule_format::rule_text)?,
    )?;
    super::curve_eval::install(lua, &shared)?;
    shared.set(
        "pendingError",
        benilla_ui::script::pfui_host::client_errors::pending(lua)?,
    )?;
    shared.set(
        "loose_texture",
        lua.create_function(|lua, path: String| {
            let probe = lua.named_registry_value::<Option<mlua::Function>>(LOOSE_TEXTURE_PROBE)?;
            match probe {
                Some(probe) => probe.call::<bool>(path),
                None => Ok(false),
            }
        })?,
    )?;
    shared.set(
        "tick_elapsed",
        lua.create_function(|lua, ()| Ok(benilla_ui::script::pfui_host::tick_elapsed(lua)))?,
    )?;
    shared.set(
        "cvar",
        lua.create_function(|lua, name: String| Ok(benilla_ui::script::cvar_text(lua, &name)))?,
    )?;
    let defaults = lua
        .globals()
        .get::<Option<mlua::Table>>("C_StringUtil")?
        .map(|t| t.get::<Option<mlua::Function>>("GetDefaultAbbreviationBreakpoints"))
        .transpose()?
        .flatten();
    let defaults = match defaults {
        Some(f) => f,
        None => {
            let env: mlua::Table = lua
                .load(
                    "return setmetatable({ C_StringUtil = {}, Constants = {} }, { __index = ... })",
                )
                .call(benilla_ui::script::pfui_host::own_globals::table(lua)?)?;
            crate::chunk(lua, include_str!("numbers.lua"))?
                .set_name("@benilla-pfui/numbers.lua")
                .set_environment(env.clone())
                .exec()?;
            env.get::<mlua::Table>("C_StringUtil")?
                .get("GetDefaultAbbreviationBreakpoints")?
        }
    };
    shared.set("defaultAbbreviations", defaults)?;
    let table: mlua::Table = lua.globals().get("table")?;
    table.set("freeze", lua.create_native("freeze", freeze)?)?;
    table.set("isfrozen", lua.create_native("isfrozen", isfrozen)?)?;
    for (name, source) in [
        (
            "@benilla-pfui/both_states.lua",
            include_str!("both_states.lua"),
        ),
        ("@benilla-pfui/curves.lua", include_str!("curves.lua")),
        (
            "@benilla-pfui/formatters.lua",
            include_str!("formatters.lua"),
        ),
        ("@benilla-pfui/gamepad.lua", include_str!("gamepad.lua")),
    ] {
        crate::chunk(lua, source)?
            .set_name(name)
            .call::<()>(shared.clone())?;
    }
    lua.set_named_registry_value(SHARED, shared)
}

/// The registry key of `secure.lua`'s table: the hook wrapper and `forbidLayer`.
pub(super) const SECURE: &str = "benilla.pfui.secure";

/// ClassicAPI's secure calls and hooks (`secure.lua`), before anything of the layer replaces a
/// base function: the functions `hooksecurefunc` refuses are read as the chunk runs.
pub(super) fn install_secure(lua: &Lua) -> mlua::Result<()> {
    use benilla_ui::script::pfui_host::{runner, script_args};
    runner::install_secure_calls(lua)?;
    let call: mlua::Function = runner::functions(lua)?.get("call")?;
    let secure: mlua::Table = crate::chunk(lua, include_str!("secure.lua"))?
        .set_name("@benilla-pfui/secure.lua")
        .call((script_args::forwards(lua)?, call))?;
    lua.set_named_registry_value(SECURE, secure)
}

/// A native over a Lua function of the layer, for one that counts call levels. 5.0's `OP_TAILCALL`
/// gives a Lua function its caller's frame and leaves a native's caller on the stack, so the level
/// `return debugstack()` asks about is still there.
fn native_over(lua: &Lua, f: mlua::Function) -> mlua::Result<mlua::Function> {
    lua.create_function(move |_, args: mlua::MultiValue| f.call::<mlua::MultiValue>(args))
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
    crate::chunk(lua, include_str!("baselib.lua"))?
        .set_name("@benilla-pfui/baselib.lua")
        .call::<()>((
            lua.create_native("debuglocals", frame_variables)?,
            lua.create_native("debuglocals", function_source)?,
            lua.create_native("debugstack", thread_stack)?,
            lua.create_function(native_over)?,
        ))?;
    install_both_states(lua)
}
