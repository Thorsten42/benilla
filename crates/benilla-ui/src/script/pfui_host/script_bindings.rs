//! A script's three bindings, `LE_SCRIPT_BINDING_TYPE_*`: an intrinsic frame type's handler that
//! runs before the frame's own (0), the frame's own (1), and an intrinsic one that runs after it
//! (2). `SetScript` and `GetScript` mean the frame's own, so a frame of an intrinsic type keeps its
//! type's handlers whatever it is given.
//!
//! The engine holds one function per script ([`crate::script::object::set_script`]). A script with an
//! intrinsic handler holds a dispatcher there, which runs the bindings in that order, each under the
//! script error handler, so an error in one does not stop the next.
//!
//! Follows ClassicAPI's `frame/ScriptBindings.cpp`.

use mlua::{Function, Lua, MultiValue, Table, Value};

use crate::script::object::{
    broken_handler, decode_id, frame_handle_of, frame_script_name, set_script,
};
use crate::script::{Model, REG_FRAME_METHODS, REG_SCRIPTS};

/// The frame's own binding, which a call that names none means.
pub(crate) const EXTRINSIC: i32 = 1;

/// How many bindings a script has.
const COUNT: i32 = 3;

/// `{ [frame id] = { [script] = { precall, own, postcall, run = dispatcher } } }`, for the scripts of
/// intrinsic frames alone.
const BINDINGS: &str = "benilla.pfui.script_bindings";

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_named_registry_value(BINDINGS, lua.create_table()?)?;
    // `GetScript("type"[, binding])`: the engine checks the frame and the name first.
    let frames: Table = lua.named_registry_value(REG_FRAME_METHODS)?;
    let native: Function = frames.get("GetScript")?;
    frames.set(
        "GetScript",
        lua.create_function(move |lua, (this, script, binding): (Value, Value, Value)| {
            let own = native.call::<Value>((this.clone(), script.clone()))?;
            let (Value::Table(frame), Some(script)) = (
                &this,
                crate::script::binding_abi::optional_string(lua, &script),
            ) else {
                return Ok(own);
            };
            match slot(lua, frame, &script)? {
                Some((id, script)) => read(lua, id, script, binding_arg(lua, &binding), own),
                None => Ok(own),
            }
        })?,
    )
}

/// The function in the slot of `script` on frame `id`.
fn stored(lua: &Lua, id: u32, script: &str) -> mlua::Result<Value> {
    let scripts: Table = lua.named_registry_value(REG_SCRIPTS)?;
    match scripts.raw_get::<Option<Table>>(id)? {
        Some(slots) => slots.raw_get(script),
        None => Ok(Value::Nil),
    }
}

/// The bindings of `script` on frame `id`, if one of them is or was an intrinsic's.
fn bindings(lua: &Lua, id: u32, script: &str) -> mlua::Result<Option<Table>> {
    let Some(frames) = lua.named_registry_value::<Option<Table>>(BINDINGS)? else {
        return Ok(None);
    };
    match frames.raw_get::<Option<Table>>(id)? {
        Some(scripts) => scripts.raw_get(script),
        None => Ok(None),
    }
}

/// What the engine's slot takes when `func` becomes the frame's own handler: `func`, or for a
/// script with intrinsic bindings the dispatcher over all three.
pub(crate) fn adopt(
    lua: &Lua,
    id: u32,
    script: &'static str,
    func: Option<Function>,
) -> mlua::Result<Option<Function>> {
    let Some(parts) = bindings(lua, id, script)? else {
        return Ok(func);
    };
    parts.raw_set(EXTRINSIC + 1, func)?;
    dispatcher(lua, id, script, &parts).map(Some)
}

/// The handler bound to `script` of frame `id` as `binding`, `own` being the engine's answer: nil for
/// an empty binding, a number that names none, or a handler that never compiled.
fn read(lua: &Lua, id: u32, script: &str, binding: i32, own: Value) -> mlua::Result<Value> {
    let value = match bindings(lua, id, script)? {
        Some(parts) if (0..COUNT).contains(&binding) => parts.raw_get(binding + 1)?,
        None if binding == EXTRINSIC => own,
        _ => Value::Nil,
    };
    Ok(match value {
        Value::Function(f) if f == broken_handler(lua)? => Value::Nil,
        value => value,
    })
}

/// A script's binding argument (`BindingArg`): no number is the frame's own, one past an `int` names
/// no binding, any other counts by its low byte.
fn binding_arg(lua: &Lua, value: &Value) -> i32 {
    match crate::script::binding_abi::is_number(lua, value.clone()) {
        None => EXTRINSIC,
        Some(n) if (-2_147_483_648.0..=2_147_483_647.0).contains(&n) => i32::from(n as i32 as u8),
        Some(_) => -1,
    }
}

/// One element of an intrinsic definition's `<Scripts>` has loaded: the handler it left in the slot
/// becomes the type's, ahead of the frame's own or behind it (`intrinsicOrder="postcall"`), and the
/// frame's own is empty again.
pub(crate) fn capture(
    lua: &Lua,
    frame: &Table,
    script: &str,
    order: Option<&str>,
) -> mlua::Result<()> {
    let Some((id, script)) = slot(lua, frame, script)? else {
        return Ok(());
    };
    let bound = bindings(lua, id, script)?;
    let handler = match &bound {
        Some(parts) => parts.raw_get::<Value>(EXTRINSIC + 1)?,
        None => stored(lua, id, script)?,
    };
    let Value::Function(handler) = handler else {
        return Ok(());
    };
    let parts = match bound {
        Some(parts) => parts,
        None => bind(lua, id, script)?,
    };
    let postcall = order.is_some_and(|o| o.eq_ignore_ascii_case("postcall"));
    parts.raw_set(if postcall { COUNT } else { 1 }, handler)?;
    set_script(lua, frame, script, None)
}

/// Empty bindings for `script` of frame `id`.
fn bind(lua: &Lua, id: u32, script: &str) -> mlua::Result<Table> {
    let frames: Table = lua.named_registry_value(BINDINGS)?;
    let scripts = match frames.raw_get::<Option<Table>>(id)? {
        Some(scripts) => scripts,
        None => {
            let scripts = lua.create_table()?;
            frames.raw_set(id, scripts.clone())?;
            scripts
        }
    };
    let parts = lua.create_table()?;
    scripts.raw_set(script, parts.clone())?;
    Ok(parts)
}

/// `HookScript`'s intrinsic leg: `wrap(handler, hook)` in place of the intrinsic handler bound as
/// `binding`; false when there is none.
fn hook(
    lua: &Lua,
    (frame, script, binding, hook, wrap): (Table, String, i32, Function, Function),
) -> mlua::Result<bool> {
    if binding == EXTRINSIC || !(0..COUNT).contains(&binding) {
        return Ok(false);
    }
    let Some((id, script)) = slot(lua, &frame, &script)? else {
        return Ok(false);
    };
    let Some(parts) = bindings(lua, id, script)? else {
        return Ok(false);
    };
    let Some(handler) = part(lua, &parts, binding)? else {
        return Ok(false);
    };
    parts.raw_set(binding + 1, wrap.call::<Function>((handler, hook))?)?;
    note_parts(lua, &parts)?;
    Ok(true)
}

/// Whether `func` is an intrinsic handler of `script` on `frame` (`IsIntrinsicHandler`).
pub(crate) fn is_intrinsic(
    lua: &Lua,
    frame: &Table,
    script: &str,
    func: &Function,
) -> mlua::Result<bool> {
    let Some((id, script)) = slot(lua, frame, script)? else {
        return Ok(false);
    };
    let Some(parts) = bindings(lua, id, script)? else {
        return Ok(false);
    };
    for binding in [0, COUNT - 1] {
        if part(lua, &parts, binding)?.is_some_and(|f| f == *func) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The function `script` of `frame` runs, for the loader, which holds an `OnLoad` until the frame is
/// whole: the dispatcher once the type bound one.
pub(crate) fn onload(lua: &Lua, frame: &Table) -> mlua::Result<Option<Function>> {
    let Some((id, script)) = slot(lua, frame, "OnLoad")? else {
        return Ok(None);
    };
    match bindings(lua, id, script)? {
        Some(parts) => dispatcher(lua, id, script, &parts).map(Some),
        None => Ok(None),
    }
}

/// Forget every binding of frame `id` (`frame/Defaults.cpp`).
pub(crate) fn forget(lua: &Lua, id: u32) -> mlua::Result<()> {
    match lua.named_registry_value::<Option<Table>>(BINDINGS)? {
        Some(frames) => frames.raw_set(id, Value::Nil),
        None => Ok(()),
    }
}

/// The slot `script` names on `frame`, spelled as its type spells it.
fn slot(lua: &Lua, frame: &Table, script: &str) -> mlua::Result<Option<(u32, &'static str)>> {
    let h = frame_handle_of(lua, frame)?;
    let id = decode_id(frame)?;
    let model = lua.app_data_ref::<Model>().expect("model");
    Ok(frame_script_name(&model, h, script).map(|script| (id, script)))
}

/// A binding's handler; one that never compiled is none.
fn part(lua: &Lua, parts: &Table, binding: i32) -> mlua::Result<Option<Function>> {
    let handler = parts.raw_get::<Option<Function>>(binding + 1)?;
    let broken = broken_handler(lua)?;
    Ok(handler.filter(|f| *f != broken))
}

/// The function in the slot of a script with intrinsic bindings. It reads them as it starts, so a
/// handler one of them sets joins at the next run.
fn dispatcher(lua: &Lua, id: u32, script: &'static str, parts: &Table) -> mlua::Result<Function> {
    let run = match parts.raw_get::<Option<Function>>("run")? {
        Some(run) => run,
        None => {
            let run =
                lua.create_function(move |lua, args: MultiValue| run(lua, id, script, args))?;
            parts.raw_set("run", run.clone())?;
            run
        }
    };
    note_parts(lua, parts)?;
    Ok(run)
}

/// The dispatcher takes arguments when one of its handlers does ([`super::script_args`]).
fn note_parts(lua: &Lua, parts: &Table) -> mlua::Result<()> {
    let Some(run) = parts.raw_get::<Option<Function>>("run")? else {
        return Ok(());
    };
    let bound = lua.create_table()?;
    for binding in 0..COUNT {
        if let Some(handler) = part(lua, parts, binding)? {
            bound.raw_set(bound.raw_len() + 1, handler)?;
        }
    }
    super::script_args::forwards(lua)?.raw_set(run, bound)
}

fn run(lua: &Lua, id: u32, script: &str, args: MultiValue) -> mlua::Result<()> {
    let Some(parts) = bindings(lua, id, script)? else {
        return Ok(());
    };
    let mut handlers = Vec::with_capacity(3);
    for binding in 0..COUNT {
        handlers.extend(part(lua, &parts, binding)?);
    }
    let error_function = crate::script::stdlib::error_function(lua);
    for handler in handlers {
        let outcome = crate::script::stdlib::with_capture(|| match &error_function {
            Some(h) => handler.call_under::<()>(h, args.clone()),
            None => handler.call::<()>(args.clone()),
        });
        if let Err(e) = outcome {
            lua.app_data_mut::<Model>()
                .expect("model")
                .record_lua_error(&e);
        }
    }
    Ok(())
}

/// `{ binding, hook }` for the layer's `HookScript`.
pub fn host(lua: &Lua) -> mlua::Result<Table> {
    let host = lua.create_table()?;
    host.set(
        "binding",
        lua.create_function(|lua, value: Value| Ok(binding_arg(lua, &value)))?,
    )?;
    host.set("hook", lua.create_function(hook)?)?;
    Ok(host)
}
