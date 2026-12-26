//! ClassicAPI's interface style, keyboard and mouse or gamepad: the CVar
//! `InputDeviceInterfaceStyle`, "0" or "1" and refused otherwise, and
//! `C_InputInterfaceStyle.GetCurrentStyle()`, the style the interface was built with. A write that
//! changes the CVar once the interface runs rebuilds the interface at the next frame, whoever calls
//! and without `ReloadUI`'s test of the input event ([`step`]).
//!
//! The style is read once per interface state, at the first question or the first frame, so a CVar
//! the client seats from its file before then is the state's own. "INPUT_DEVICE_INTERFACE_TRANSITION"
//! is known and never fires.
//!
//! Follows ClassicAPI's `input/InterfaceStyle.cpp`.

use mlua::Lua;

use crate::script::{calls, cvar_text, CvarRows, CvarVerdict, Model, ScriptCall, SessionRequest};

/// The CVar's name.
pub const CVAR: &str = "InputDeviceInterfaceStyle";

/// The state's style, once read.
#[derive(Default)]
struct Style(Option<i32>);

/// The style a CVar's text names (`ParseStyle`): the number 0 or 1 and nothing after it.
fn parse(text: &str) -> Option<i32> {
    let digits = text.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    let digits = digits.strip_prefix('+').unwrap_or(digits);
    (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
        .then(|| digits.parse::<u64>().ok())
        .flatten()
        .filter(|n| *n <= 1)
        .map(|n| n as i32)
}

/// The CVar's change callback: any other text is refused, with nothing said.
pub fn check(value: &str, _applied: &str, _rows: CvarRows<'_>) -> CvarVerdict {
    CvarVerdict {
        accept: parse(value).is_some(),
        lines: Vec::new(),
    }
}

/// The style of this state, read off the CVar the first time.
fn current(lua: &Lua) -> i32 {
    if let Some(style) = lua.app_data_ref::<Style>().and_then(|style| style.0) {
        return style;
    }
    let style = cvar_text(lua, CVAR)
        .and_then(|text| parse(&text))
        .unwrap_or(0);
    if let Some(mut kept) = lua.app_data_mut::<Style>() {
        kept.0 = Some(style);
    }
    style
}

/// The frame's look at the CVar, with the host lent: a write that changed it since the last one asks
/// for the rebuild, once the state's style is settled.
pub fn step(lua: &Lua) {
    let settled = lua
        .app_data_ref::<Style>()
        .is_some_and(|style| style.0.is_some());
    let moved = lua
        .app_data_mut::<Model>()
        .is_some_and(|mut model| std::mem::take(&mut model.interface_style_moved));
    if !settled {
        current(lua);
        return;
    }
    if moved {
        if let Err(error) = calls::submit(lua, ScriptCall::Session(SessionRequest::ReloadUi)) {
            super::report_error(lua, error.to_string());
        }
    }
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(Style::default());
    super::data_loads::namespace(lua, "C_InputInterfaceStyle")?.set(
        "GetCurrentStyle",
        lua.create_function(|lua, ()| Ok(current(lua)))?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_style_is_zero_or_one_alone() {
        assert_eq!(
            [parse("0"), parse(" 1"), parse("01")],
            [Some(0), Some(1), Some(1)]
        );
        for text in ["", "2", "1x", "-1", "gamepad", "1 "] {
            assert_eq!(parse(text), None, "{text:?}");
        }
    }
}
