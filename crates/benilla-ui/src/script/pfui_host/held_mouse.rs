//! ClassicAPI's `IsMouseButtonDown([button])` and `GetMouseButtonName(button)`.
//!
//! The held buttons are the engine's mask: LeftButton 0x01, MiddleButton 0x02, RightButton 0x04,
//! Button4 0x08, Button5 0x10, the names a click hands its handlers. The host feeds the mask once
//! a frame and at each press and release ([`set_held`]). `IsMouseButtonDown` takes a name or an
//! ID from 1 (LeftButton, then RightButton, MiddleButton, Button4, Button5), and with none asks
//! for any button; an unknown button is not held. `GetMouseButtonName` names an ID ("UNKNOWN"
//! past 5), hands a string back as it is, and answers nil for anything else.
//!
//! Follows ClassicAPI's `input/GlobalMouse.cpp`.

use mlua::{Lua, Value};

#[derive(Default)]
struct Held(u32);

/// The mask bit of each 1-based ID.
const ID_BITS: [u32; 5] = [0x01, 0x04, 0x02, 0x08, 0x10];

/// `Frame::ClickEvents::ButtonNameForMask`.
pub fn button_name(mask: u32) -> &'static str {
    match mask {
        0x01 => "LeftButton",
        0x02 => "MiddleButton",
        0x04 => "RightButton",
        0x08 => "Button4",
        0x10 => "Button5",
        _ => "UNKNOWN",
    }
}

/// The held buttons now, as the engine's mask.
pub fn set_held(lua: &Lua, mask: u32) {
    if let Some(mut held) = lua.app_data_mut::<Held>() {
        held.0 = mask & 0x1f;
    }
}

/// The held buttons as the engine's mask.
pub(super) fn held(lua: &Lua) -> u32 {
    lua.app_data_ref::<Held>().map_or(0, |held| held.0)
}

/// One button pressed or released, by its name.
pub fn set_button(lua: &Lua, name: &str, down: bool) {
    let Some(bit) = (0..5)
        .map(|i| 1u32 << i)
        .find(|bit| button_name(*bit) == name)
    else {
        return;
    };
    if let Some(mut held) = lua.app_data_mut::<Held>() {
        if down {
            held.0 |= bit;
        } else {
            held.0 &= !bit;
        }
    }
}

fn id_bit(v: f64) -> u32 {
    let id = v as i32;
    if (1..=5).contains(&id) {
        ID_BITS[(id - 1) as usize]
    } else {
        0
    }
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(Held::default());
    lua.globals().set(
        "IsMouseButtonDown",
        lua.create_function(|lua, button: Value| {
            let held = lua.app_data_ref::<Held>().map_or(0, |h| h.0);
            let bit = match &button {
                Value::Nil => return Ok(held & 0x1f != 0),
                Value::Integer(i) => id_bit(*i as f64),
                Value::Number(n) => id_bit(*n),
                Value::String(s) => match lua.coerce_number(button.clone())? {
                    Some(n) => id_bit(n),
                    None => {
                        let name = s.to_string_lossy();
                        (0..5)
                            .map(|i| 1u32 << i)
                            .find(|bit| button_name(*bit) == name)
                            .unwrap_or(0)
                    }
                },
                _ => 0,
            };
            Ok(held & bit != 0)
        })?,
    )?;
    lua.globals().set(
        "GetMouseButtonName",
        lua.create_function(|lua, button: Value| {
            let number = match &button {
                Value::Integer(i) => Some(*i as f64),
                Value::Number(n) => Some(*n),
                Value::String(_) => lua.coerce_number(button.clone())?,
                _ => None,
            };
            Ok(match (number, button) {
                (Some(n), _) => Value::String(lua.create_string(button_name(id_bit(n)))?),
                (None, s @ Value::String(_)) => s,
                _ => Value::Nil,
            })
        })?,
    )
}
