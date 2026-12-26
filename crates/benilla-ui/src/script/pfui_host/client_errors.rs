//! The error texts ClassicAPI writes as the later client's: the object and the method that failed,
//! and for an error that client keeps "pending" the taint of the code that ran into it; and the
//! generated argument readers' error.
//!
//! Follows ClassicAPI's `Game.cpp` (`FormatClientMethodError`, `FormatClientPendingError`) and
//! `lua/Arg.cpp`.

use mlua::{Function, Lua, Value};

use crate::script::taint::{self, Context};

/// As much of an error as the client's buffer holds.
const KEPT: usize = 199;

/// `name:method(): message`, or without the name for an object that has none.
pub(crate) fn method_error(name: Option<&str>, method: &str, message: &str) -> mlua::Error {
    mlua::Error::runtime(text(name, Some(method), message))
}

/// [`method_error`] of a pending error, or its message alone for a function that names none.
pub fn pending_error(
    lua: &Lua,
    name: Option<&str>,
    method: Option<&str>,
    message: &str,
) -> mlua::Error {
    mlua::Error::runtime(pending_text(lua, name, method, message))
}

/// `(name, method, message)`: the text of a pending error, for the layer's Lua to raise.
pub fn pending(lua: &Lua) -> mlua::Result<Function> {
    lua.create_function(
        |lua, (name, method, message): (Option<String>, Option<String>, String)| {
            Ok(pending_text(
                lua,
                name.as_deref(),
                method.as_deref(),
                &message,
            ))
        },
    )
}

fn pending_text(lua: &Lua, name: Option<&str>, method: Option<&str>, message: &str) -> String {
    let taint = match taint::current(lua) {
        Context::Client => "No Lua Taint".into(),
        // A macro's context word is the empty string.
        Context::Macro => "Lua Taint: ".into(),
        Context::Addon(addon) => format!("Lua Taint: {addon}"),
    };
    text(name, method, &format!("{message}\n{taint}"))
}

/// A generated reader's error at argument `slot`: the table field it was reading, what is wrong
/// with the value (nothing for one that is missing or of another type), and the usage.
pub fn bad_argument(
    slot: usize,
    field: Option<&str>,
    what: Option<&str>,
    usage: &str,
) -> mlua::Error {
    let field = field.map_or_else(String::new, |f| format!("Current Field: [{f}], "));
    let what = what.map_or_else(String::new, |w| format!("{w} - "));
    mlua::Error::runtime(cut(format!(
        "bad argument #{slot} to '?' ({field}{what}Usage: {usage})"
    )))
}

/// `Arg::UInt32`, required: a number, or a string that reads as one, cut toward zero.
pub(crate) fn uint32_arg(
    lua: &Lua,
    value: Value,
    slot: usize,
    field: Option<&str>,
    usage: &str,
) -> mlua::Result<u32> {
    if value.is_nil() {
        return Err(bad_argument(slot, field, None, usage));
    }
    crate::script::binding_abi::is_number(lua, value)
        .filter(|n| (0.0..=f64::from(u32::MAX)).contains(n))
        .map(|n| n as u32)
        .ok_or_else(|| {
            let what = "outside of expected range 0 to 4294967295";
            bad_argument(slot, field, Some(what), usage)
        })
}

/// `Arg::Index`: a number from 0 to 4294967295, made zero-based as the DLL's cast makes it, so 0
/// is 0xFFFFFFFF and 1.9 is 0; anything else is out of range, a missing one too.
pub fn index_arg(lua: &Lua, value: Value, slot: usize, usage: &str) -> mlua::Result<u32> {
    crate::script::binding_abi::is_number(lua, value)
        .filter(|n| (0.0..=f64::from(u32::MAX)).contains(n))
        .map(|n| {
            let n = n - 1.0;
            if n <= f64::from(i32::MAX) {
                n as i32 as u32
            } else {
                i32::MIN as u32
            }
        })
        .ok_or_else(|| {
            let what = "outside of expected range 0 to 4294967295";
            bad_argument(slot, None, Some(what), usage)
        })
}

/// `Arg::Enum`: a number, or a string that reads as one, cut toward zero, from 0 to `max`; `None`
/// for a missing one, the usage for anything else.
pub fn enum_arg(
    lua: &Lua,
    value: Value,
    slot: usize,
    max: u32,
    usage: &str,
) -> mlua::Result<Option<u32>> {
    if value.is_nil() {
        return Ok(None);
    }
    crate::script::binding_abi::is_number(lua, value)
        .map(f64::trunc)
        .filter(|n| (0.0..=f64::from(max)).contains(n))
        .map(|n| Some(n as u32))
        .ok_or_else(|| bad_argument(slot, None, None, usage))
}

/// `Arg::Int32`, optional: a number, or a string that reads as one, cut toward zero; `None` for a
/// missing one, out of range for anything else.
pub fn int32_arg(lua: &Lua, value: Value, slot: usize, usage: &str) -> mlua::Result<Option<i32>> {
    if value.is_nil() {
        return Ok(None);
    }
    crate::script::binding_abi::is_number(lua, value)
        .filter(|n| (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(n))
        .map(|n| Some(n as i32))
        .ok_or_else(|| {
            let what = "outside of expected range -2147483648 to 2147483647";
            bad_argument(slot, None, Some(what), usage)
        })
}

/// `Arg::String`, optional: a string or a number's text, up to its first NUL; `None` for a missing
/// one, the usage for a value of any other type.
pub fn string_arg(
    lua: &Lua,
    value: Value,
    slot: usize,
    usage: &str,
) -> mlua::Result<Option<mlua::String>> {
    let text = match value {
        Value::Nil => return Ok(None),
        Value::String(_) | Value::Integer(_) | Value::Number(_) => lua.coerce_string(value)?,
        _ => None,
    };
    let Some(text) = text else {
        return Err(bad_argument(slot, None, None, usage));
    };
    let end = text.as_bytes().iter().position(|&b| b == 0);
    Ok(Some(match end {
        Some(end) => lua.create_string(&text.as_bytes()[..end])?,
        None => text,
    }))
}

/// `Arg::Bool`, required: the truth of any value but nil.
pub fn bool_arg(value: &Value, slot: usize, usage: &str) -> mlua::Result<bool> {
    match value {
        Value::Nil => Err(bad_argument(slot, None, None, usage)),
        value => Ok(!matches!(value, Value::Boolean(false))),
    }
}

/// `Arg::UnitToken`: the guid a string names, 0 when it names no one, as for a number, a token that
/// names no unit; `None` for a missing one, the usage for a value of any other type.
pub fn unit_token_arg(
    lua: &Lua,
    value: &Value,
    slot: usize,
    usage: &str,
) -> mlua::Result<Option<u64>> {
    match value {
        Value::Nil => Ok(None),
        Value::String(token) => Ok(Some(
            super::maps::token_guid(lua, &token.to_string_lossy()).unwrap_or(0),
        )),
        Value::Integer(_) | Value::Number(_) => Ok(Some(0)),
        _ => Err(bad_argument(slot, None, None, usage)),
    }
}

fn text(name: Option<&str>, method: Option<&str>, message: &str) -> String {
    cut(match (name, method) {
        (_, None) => message.to_string(),
        (Some(name), Some(method)) => format!("{name}:{method}(): {message}"),
        (None, Some(method)) => format!("{method}(): {message}"),
    })
}

fn cut(mut text: String) -> String {
    let kept = (0..=KEPT.min(text.len()))
        .rev()
        .find(|&n| text.is_char_boundary(n));
    text.truncate(kept.unwrap_or(0));
    text
}
