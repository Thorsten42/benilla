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
pub(crate) fn bad_argument(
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
