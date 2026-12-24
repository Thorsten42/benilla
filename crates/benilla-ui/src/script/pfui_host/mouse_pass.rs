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
//! The XML `passThroughButtons` sets it at load (`pfui_host::frame_attributes`).
//!
//! Follows ClassicAPI's `frame/MouseInput.cpp`, `frame/ClickEvents.cpp`.

use std::collections::{HashMap, HashSet};

use mlua::{Lua, MultiValue, Table, Value};

use crate::script::object::frame_handle_of;
use crate::widget::FrameHandle;

/// What the frames do with a mouse button beside taking it.
#[derive(Default)]
struct Clicks {
    /// The buttons a frame lets through, as a mask ([`bit`]).
    pass: HashMap<FrameHandle, u8>,
    /// The frames whose click half is off while their mouse bit stays on for motion.
    off: HashSet<FrameHandle>,
    /// `SetPropagateMouseClicks(true)`, and the XML `propagateMouseInputMask` over it.
    propagates: HashSet<FrameHandle>,
    masked: HashSet<FrameHandle>,
}

/// Registry key of the table `modern_widgets.lua` takes: `setClickOff(frame, off)`,
/// `setPropagatesClicks(frame, on)` and `propagatesClicks(frame)`, and `motion_focus`'s three.
pub const MOUSE_HALVES: &str = "benilla.pfui.mouse_halves";

/// The mask bit of a WoW button name, any case (`ParseButtonName`): the three named buttons or
/// `Button1`-`Button3`, `Button4`, `Button5`; `Button6`-`Button31` are buttons with no bit, and
/// anything else is none.
pub(crate) fn bit(button: &str) -> Option<u8> {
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
    let Some(clicks) = lua.app_data_ref::<Clicks>() else {
        return false;
    };
    clicks.off.contains(&frame)
        || bit(button).is_some_and(|bit| clicks.pass.get(&frame).is_some_and(|m| m & bit != 0))
}

/// Whether a press `frame` takes goes on to the next one under it.
pub(crate) fn propagates(lua: &Lua, frame: FrameHandle) -> bool {
    lua.app_data_ref::<Clicks>()
        .is_some_and(|c| c.propagates.contains(&frame) && !c.masked.contains(&frame))
}

/// The XML `propagateMouseInputMask`: `frame` never propagates its clicks or its motion, whatever
/// the setters say.
pub(super) fn never_propagates(lua: &Lua, frame: FrameHandle, clicks: bool, motion: bool) {
    if clicks {
        let mut state = lua.app_data_mut::<Clicks>().expect("installed");
        state.masked.insert(frame);
    }
    if motion {
        super::motion_focus::never_propagates(lua, frame);
    }
}

/// A setter of `halves` that adds a frame to one of the sets or takes it out.
fn member(
    lua: &Lua,
    set: fn(&mut Clicks) -> &mut HashSet<FrameHandle>,
) -> mlua::Result<mlua::Function> {
    lua.create_function(move |lua, (this, on): (Table, bool)| {
        let h = frame_handle_of(lua, &this)?;
        let mut clicks = lua.app_data_mut::<Clicks>().expect("installed");
        if on {
            set(&mut clicks).insert(h);
        } else {
            set(&mut clicks).remove(&h);
        }
        Ok(())
    })
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(Clicks::default());
    let halves = lua.create_table()?;
    halves.set("setClickOff", member(lua, |c| &mut c.off)?)?;
    halves.set("setPropagatesClicks", member(lua, |c| &mut c.propagates)?)?;
    halves.set(
        "propagatesClicks",
        lua.create_function(|lua, this: Table| Ok(propagates(lua, frame_handle_of(lua, &this)?)))?,
    )?;
    super::motion_focus::install(lua, &halves)?;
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
            let mut clicks = lua.app_data_mut::<Clicks>().expect("installed");
            if mask == 0 {
                clicks.pass.remove(&h);
            } else {
                clicks.pass.insert(h, mask);
            }
            Ok(())
        })?,
    )?;
    Ok(())
}
