//! The error texts ClassicAPI writes as the later client's: the object and the method that failed,
//! and for an error that client keeps "pending" the taint of the code that ran into it.
//!
//! Follows ClassicAPI's `Game.cpp` (`FormatClientMethodError`, `FormatClientPendingError`).

use mlua::{Function, Lua};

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

fn text(name: Option<&str>, method: Option<&str>, message: &str) -> String {
    let mut text = match (name, method) {
        (_, None) => message.to_string(),
        (Some(name), Some(method)) => format!("{name}:{method}(): {message}"),
        (None, Some(method)) => format!("{method}(): {message}"),
    };
    let kept = (0..=KEPT.min(text.len()))
        .rev()
        .find(|&n| text.is_char_boundary(n));
    text.truncate(kept.unwrap_or(0));
    text
}
