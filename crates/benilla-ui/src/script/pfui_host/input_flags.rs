//! Three input flags of a ClassicAPI client, each a gate on an engine path that 1.12 already has:
//!
//! - `frame:SetPropagateKeyboardInput([propagate])`: the frame's key-down and char slots still run
//!   their scripts but answer "not taken", so the key walk goes on to the frames below and the
//!   bindings ([`propagates_keys`], read by `script::keyboard`). An EditBox passes its key-down on
//!   too, never its char. A frame that passes a key down on is not recorded as the key's owner, so
//!   the key's up goes to the frame that took it.
//! - `button:SetMotionScriptsWhileDisabled([enabled])`: 1.12's button enter and leave notifies do
//!   nothing on a disabled button; with the flag, they run the bare `OnEnter`/`OnLeave` script after
//!   the engine's (empty) notify: no highlight, no label refresh ([`motion_while_disabled`], read by
//!   `script::mouseover`).
//! - `button:RegisterForMouse(...)`: which mouse buttons the button takes at all. A press whose
//!   down is not registered skips the button's press slot (no `OnMouseDown`, drag arm, Down click or
//!   pushed art); a release whose up is not registered skips its release slot (no `OnMouseUp`, drag
//!   stop, Up click or return to normal); `OnMouseUp` also needs the down registered
//!   ([`slot_takes`], [`fires_mouse_up`], read by `script::pointer`). Each call replaces the last,
//!   no argument registers nothing, and the default is every press and release.
//!
//! The XML attributes `propagateKeyboardInput` and `motionScriptsWhileDisabled` set the first two
//! at load (`pfui_host::xml`).
//!
//! Follows ClassicAPI's `frame/KeyboardPropagation.cpp`, `frame/MotionScriptsWhileDisabled.cpp`,
//! `frame/MouseRegistration.cpp`.

use mlua::{Lua, Table};

use crate::script::object::frame_handle_of;
use crate::script::Model;
use crate::widget::{FrameHandle, KindState};

/// The down bits of every button (`AnyDown`), and the same `<< 8` for `AnyUp`.
const ANY_DOWN: u16 = 0x1f;
const ANY_UP: u16 = ANY_DOWN << 8;

/// The mask of one `RegisterForMouse` name, any case (`ParseName`): `AnyDown`, `AnyUp`, or a button
/// name ([`super::mouse_input::bit`]) with `Down` or `Up`; `Button6Down` and kin are names with no
/// bit. `None` for anything else.
pub fn mouse_name_mask(name: &str) -> Option<u16> {
    if name.eq_ignore_ascii_case("AnyDown") {
        return Some(ANY_DOWN);
    }
    if name.eq_ignore_ascii_case("AnyUp") {
        return Some(ANY_UP);
    }
    let split = |suffix: &str| {
        let cut = name.len().checked_sub(suffix.len()).filter(|&c| c > 0)?;
        name.get(cut..)
            .filter(|tail| tail.eq_ignore_ascii_case(suffix))
            .and_then(|_| name.get(..cut))
    };
    if let Some(button) = split("Down") {
        return super::mouse_input::bit(button).map(u16::from);
    }
    split("Up")
        .and_then(super::mouse_input::bit)
        .map(|b| u16::from(b) << 8)
}

/// The `RegisterForClicks` names of a mask of [`mouse_name_mask`]'s bits.
pub(super) fn click_names(mask: u16) -> Vec<String> {
    let buttons = [
        "LeftButton",
        "RightButton",
        "MiddleButton",
        "Button4",
        "Button5",
    ];
    let mut names = Vec::new();
    for (i, button) in buttons.into_iter().enumerate() {
        for (half, shift) in [("Down", 0), ("Up", 8)] {
            if mask & (1 << (i + shift)) != 0 {
                names.push(format!("{button}{half}"));
            }
        }
    }
    names
}

/// `RegisterForMouse(...)`: the names' masks together; the default (every press and release) is
/// stored as none. The names were checked by the caller.
pub fn register_for_mouse(lua: &Lua, button: &Table, names: Vec<String>) -> mlua::Result<()> {
    let mask = names
        .iter()
        .filter_map(|n| mouse_name_mask(n))
        .fold(0u16, |m, b| m | b);
    let h = frame_handle_of(lua, button)?;
    let mut model = lua.app_data_mut::<Model>().expect("model");
    if let Some(KindState::Button(bs)) = model.arena.frame_mut(h).map(|f| &mut f.kind_state) {
        bs.mouse_mask = (mask != ANY_DOWN | ANY_UP).then_some(mask);
    }
    Ok(())
}

/// `SetMotionScriptsWhileDisabled(enabled)`.
pub fn set_motion_while_disabled(lua: &Lua, button: &Table, on: bool) -> mlua::Result<()> {
    let h = frame_handle_of(lua, button)?;
    let mut model = lua.app_data_mut::<Model>().expect("model");
    if let Some(KindState::Button(bs)) = model.arena.frame_mut(h).map(|f| &mut f.kind_state) {
        bs.motion_while_disabled = on;
    }
    Ok(())
}

/// `SetPropagateKeyboardInput(propagate)`.
pub fn set_propagates_keys(lua: &Lua, frame: &Table, on: bool) -> mlua::Result<()> {
    let h = frame_handle_of(lua, frame)?;
    let mut model = lua.app_data_mut::<Model>().expect("model");
    if let Some(f) = model.arena.frame_mut(h) {
        f.propagates_keys = on;
    }
    Ok(())
}

/// Whether `h` passes the keys its slots take on to the frames below.
pub(crate) fn propagates_keys(model: &Model, h: FrameHandle) -> bool {
    model.arena.frame(h).is_some_and(|f| f.propagates_keys)
}

/// Whether `h` is a Button that runs its motion scripts while disabled.
pub(crate) fn motion_while_disabled(model: &Model, h: FrameHandle) -> bool {
    matches!(
        model.arena.frame(h).map(|f| &f.kind_state),
        Some(KindState::Button(bs)) if bs.motion_while_disabled
    )
}

/// The registration mask of `h`, `None` for any frame that is no Button with one.
fn mask(model: &Model, h: FrameHandle) -> Option<u16> {
    match model.arena.frame(h).map(|f| &f.kind_state) {
        Some(KindState::Button(bs)) => bs.mouse_mask,
        _ => None,
    }
}

/// Whether the button slot of `h` runs for a press (`down`) or release of `button`: true for a
/// frame with no mask and for a button with no bit (`OnMouseDown_h`/`OnMouseUp_h`).
pub(crate) fn slot_takes(model: &Model, h: FrameHandle, button: &str, down: bool) -> bool {
    let Some(mask) = mask(model, h) else {
        return true;
    };
    let bit = super::mouse_input::bit(button).map_or(0, u16::from);
    bit == 0 || mask & if down { bit } else { bit << 8 } != 0
}

/// Whether a release of `button` fires `OnMouseUp` on `h`: its up slot runs and its down is
/// registered too (`Accepts`).
pub(crate) fn fires_mouse_up(model: &Model, h: FrameHandle, button: &str) -> bool {
    slot_takes(model, h, button, false) && slot_takes(model, h, button, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mouse_names_parse_as_the_dll_reads_them() {
        assert_eq!(mouse_name_mask("anydown"), Some(0x1f));
        assert_eq!(mouse_name_mask("AnyUp"), Some(0x1f00));
        assert_eq!(mouse_name_mask("LeftButtonDown"), Some(1));
        assert_eq!(mouse_name_mask("rightbuttonup"), Some(2 << 8));
        assert_eq!(mouse_name_mask("Button5Down"), Some(16));
        assert_eq!(mouse_name_mask("Button6Up"), Some(0));
        assert_eq!(mouse_name_mask("Down"), None);
        assert_eq!(mouse_name_mask("LeftButton"), None);
        assert_eq!(mouse_name_mask("Button32Down"), None);
    }
}
