//! `frame:SetPassThroughButtons(...)`, ClassicAPI's half of retail's (`frame/MouseInput.cpp`): the
//! named mouse buttons go through the frame. A press of one skips it, so the frame gets nothing for
//! that press and the next mouse frame under the cursor takes it, or the world when none does; its
//! other buttons and its hover are untouched. Each call replaces the frame's set, and no argument
//! clears it. A name that is no button is accepted and passes nothing; an argument that is not a
//! string raises the usage error.
//!
//! The press router asks [`passes`] for the frame its walk picked ([`crate::script::pointer`]),
//! and only when no capture holds the press: a press while another button is held goes to the
//! frame already pressed, as the engine routes it, and the walk does not run.
//!
//! A frame whose click half is off (`SetMouseClickEnabled(false)` with motion on, kept by
//! `benilla-pfui`'s `modern_widgets.lua` through [`MOUSE_HALVES`]) lets every button through the
//! same way: ClassicAPI's click walk skips a frame with clicks off, so the press reaches the
//! click-enabled frame under it.
//!
//! Deviation: the XML attribute `passThroughButtons` (with `enableMouseClicks`,
//! `enableMouseMotion` and `propagateMouseInput`, `OnFrameNode`) is not read: the XML half of
//! ClassicAPI's frame mouse input is FINAL.md's D7.
//!
//! Follows ClassicAPI's `frame/MouseInput.cpp`, `frame/ClickEvents.cpp`.

use std::collections::{HashMap, HashSet};

use mlua::{Lua, MultiValue, Table, Value};

use crate::script::object::frame_handle_of;
use crate::widget::FrameHandle;

/// The frames that let buttons through, each with its set as a mask ([`bit`]).
#[derive(Default)]
struct PassThrough(HashMap<FrameHandle, u8>);

/// The frames whose click half is off while their mouse bit stays on for motion.
#[derive(Default)]
struct ClickOff(HashSet<FrameHandle>);

/// Registry key of the table `modern_widgets.lua` takes: `setClickOff(frame, off)`.
pub const MOUSE_HALVES: &str = "benilla.pfui.mouse_halves";

/// The mask bit of a WoW button name, any case (`ParseButtonName`): the three named buttons or
/// `Button1`-`Button3`, `Button4`, `Button5`; `Button6`-`Button31` are buttons with no bit, and
/// anything else is none.
fn bit(button: &str) -> Option<u8> {
    let is = |word: &str| button.eq_ignore_ascii_case(word);
    if is("LeftButton") || is("Button1") {
        return Some(1);
    }
    if is("RightButton") || is("Button2") {
        return Some(2);
    }
    if is("MiddleButton") || is("Button3") {
        return Some(4);
    }
    let digits = button
        .get(..6)
        .filter(|head| head.eq_ignore_ascii_case("Button"))
        .and(button.get(6..))
        .filter(|d| matches!(d.len(), 1 | 2) && d.bytes().all(|b| b.is_ascii_digit()))
        .filter(|d| !d.starts_with('0'))?;
    match digits.parse::<u8>().ok()? {
        4 => Some(8),
        5 => Some(16),
        6..=31 => Some(0),
        _ => None,
    }
}

/// Whether `frame` lets a press of `button` through.
pub(crate) fn passes(lua: &Lua, frame: FrameHandle, button: &str) -> bool {
    if lua
        .app_data_ref::<ClickOff>()
        .is_some_and(|off| off.0.contains(&frame))
    {
        return true;
    }
    let Some(bit) = bit(button) else {
        return false;
    };
    lua.app_data_ref::<PassThrough>()
        .is_some_and(|set| set.0.get(&frame).is_some_and(|mask| mask & bit != 0))
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(PassThrough::default());
    lua.set_app_data(ClickOff::default());
    let halves = lua.create_table()?;
    halves.set(
        "setClickOff",
        lua.create_function(|lua, (this, off): (Table, bool)| {
            let h = frame_handle_of(lua, &this)?;
            let mut set = lua.app_data_mut::<ClickOff>().expect("installed");
            if off {
                set.0.insert(h);
            } else {
                set.0.remove(&h);
            }
            Ok(())
        })?,
    )?;
    lua.set_named_registry_value(MOUSE_HALVES, halves)?;
    let frames: Table = lua.named_registry_value(super::super::REG_FRAME_METHODS)?;
    frames.set(
        "SetPassThroughButtons",
        lua.create_function(|lua, (this, buttons): (Table, MultiValue)| {
            let h = frame_handle_of(lua, &this)?;
            let mut mask = 0u8;
            for button in buttons {
                let Value::String(name) = button else {
                    return Err(mlua::Error::runtime(
                        "Usage: self:SetPassThroughButtons([button1, ...])",
                    ));
                };
                mask |= bit(&name.to_string_lossy()).unwrap_or(0);
            }
            let mut set = lua.app_data_mut::<PassThrough>().expect("installed");
            if mask == 0 {
                set.0.remove(&h);
            } else {
                set.0.insert(h, mask);
            }
            Ok(())
        })?,
    )?;
    Ok(())
}
