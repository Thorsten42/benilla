//! A frame's clicks and its motion as two inputs, as the later client has them:
//! `SetMouseClickEnabled`, `SetMouseMotionEnabled` (`EnableMouseMotion` is the same), their getters,
//! `SetPropagateMouseClicks`, `SetPropagateMouseMotion` and `SetPassThroughButtons`.
//!
//! 1.12 has one mouse bit. It is on while either half is, and a frame with one half off is noted
//! here; `EnableMouse` sets both halves, and `IsMouseEnabled` is nil while one is off. What a half,
//! a propagation and a passed button mean for a press is [`super::mouse_press`]'s, for the hover
//! [`super::motion_focus`]'s.
//!
//! Turning a half off while the other stays on acts at once: clicks off takes the frame out of the
//! press in progress, whose release it does not get, and motion off out of the hover, with
//! `OnLeave(self, false)`. Motion turned on is looked for at the next re-pick, and a propagation
//! at the next move.
//!
//! The setters read the engine's loose flag with none meaning false; the propagate setters require
//! theirs. `SetPassThroughButtons` replaces the frame's set with the buttons it names, none
//! clearing it: a name that is no button passes nothing, and an argument that is no string raises
//! the usage error.
//!
//! The XML attributes come through the same setters (`pfui_host::frame_attributes`).
//!
//! Follows ClassicAPI's `frame/MouseInput.cpp`, `frame/MotionFocus.cpp`, `frame/ClickEvents.cpp`.

use std::collections::HashMap;

use mlua::{Function, Lua, MultiValue, Table, Value};

use super::pointer_order::Target;
use super::{motion_focus, mouse_press};
use crate::script::binding_abi::bool_or_default;
use crate::script::object::frame_handle_of;
use crate::script::{Model, REG_FRAME_METHODS};
use crate::widget::FrameHandle;

/// What a frame does with the mouse beside taking it.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Input {
    /// A half that is off while the frame's mouse bit stays on for the other.
    pub click_off: bool,
    pub motion_off: bool,
    /// `SetPropagateMouseClicks(true)` and `SetPropagateMouseMotion(true)`, and the XML
    /// `propagateMouseInputMask` over each.
    propagate_clicks: bool,
    propagate_motion: bool,
    mask_clicks: bool,
    mask_motion: bool,
    /// The buttons the frame lets through, as a mask ([`bit`]).
    pass: u8,
}

impl Input {
    pub(super) fn propagates_clicks(&self) -> bool {
        self.propagate_clicks && !self.mask_clicks
    }

    pub(super) fn propagates_motion(&self) -> bool {
        self.propagate_motion && !self.mask_motion
    }

    /// Whether a press of the button with the mask bit `button` goes to the frame.
    pub(super) fn takes_click(&self, button: u8) -> bool {
        !self.click_off && self.pass & button == 0
    }
}

/// The frames with any of it.
#[derive(Default)]
struct Inputs(HashMap<FrameHandle, Input>);

/// What frame `h` does with the mouse.
pub(super) fn of(lua: &Lua, h: FrameHandle) -> Input {
    lua.app_data_ref::<Inputs>()
        .and_then(|inputs| inputs.0.get(&h).copied())
        .unwrap_or_default()
}

/// Whether no frame does anything beside taking it, so that the engine's own walks stand.
pub(super) fn idle(lua: &Lua) -> bool {
    lua.app_data_ref::<Inputs>()
        .is_none_or(|inputs| inputs.0.is_empty())
}

fn update(lua: &Lua, h: FrameHandle, change: impl FnOnce(&mut Input)) {
    let Some(mut inputs) = lua.app_data_mut::<Inputs>() else {
        return;
    };
    let mut next = inputs.0.get(&h).copied().unwrap_or_default();
    change(&mut next);
    if next == Input::default() {
        inputs.0.remove(&h);
    } else {
        inputs.0.insert(h, next);
    }
}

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

/// The mask of the button names `names`, for `SetPassThroughButtons`.
pub(super) fn pass_mask(names: MultiValue) -> mlua::Result<u8> {
    let mut mask = 0u8;
    for name in names {
        let Value::String(name) = name else {
            return Err(mlua::Error::runtime(
                "Usage: self:SetPassThroughButtons([button1, ...])",
            ));
        };
        mask |= bit(&name.to_string_lossy()).unwrap_or(0);
    }
    Ok(mask)
}

/// A propagate setter's value, which is required.
pub(super) fn propagate_arg(args: &MultiValue, usage: &'static str) -> mlua::Result<bool> {
    match args.front() {
        None | Some(Value::Nil) => Err(mlua::Error::runtime(usage)),
        value => Ok(bool_or_default(value, false)),
    }
}

pub(super) const PROPAGATE_CLICKS: &str = "Usage: self:SetPropagateMouseClicks(propagate)";
pub(super) const PROPAGATE_MOTION: &str = "Usage: self:SetPropagateMouseMotion(propagate)";

/// The XML `propagateMouseInputMask`: `frame` never propagates its clicks or its motion, whatever
/// the setters say.
pub(super) fn never_propagates(lua: &Lua, frame: FrameHandle, clicks: bool, motion: bool) {
    update(lua, frame, |input| {
        input.mask_clicks |= clicks;
        input.mask_motion |= motion;
    });
}

fn mouse_bit(lua: &Lua, h: FrameHandle) -> bool {
    let model = lua.app_data_ref::<Model>().expect("model");
    model.arena.is_mouse_enabled(h)
}

fn click_enabled(lua: &Lua, h: FrameHandle) -> bool {
    mouse_bit(lua, h) && !of(lua, h).click_off
}

fn motion_enabled(lua: &Lua, h: FrameHandle) -> bool {
    mouse_bit(lua, h) && !of(lua, h).motion_off
}

pub(super) fn repick(lua: &Lua) {
    lua.app_data_mut::<Model>().expect("model").hover_repick = true;
}

/// Set both halves, the mouse bit on while either is.
fn set_halves(lua: &Lua, h: FrameHandle, click: bool, motion: bool) {
    let (clicked, moved) = (click_enabled(lua, h), motion_enabled(lua, h));
    let on = click || motion;
    if on != mouse_bit(lua, h) {
        crate::script::visibility::set_mouse_enabled(lua, h, on);
    }
    update(lua, h, |input| {
        input.click_off = on && !click;
        input.motion_off = on && !motion;
    });
    // With the bit off the frame has left the mouse index, and with it the press and the hover.
    if on && clicked && !click {
        mouse_press::cancel(lua, h);
    }
    if on && moved && !motion {
        motion_focus::remove(lua, Target::Frame(h));
    } else if moved != motion {
        repick(lua);
    }
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(Inputs::default());
    let frames: Table = lua.named_registry_value(REG_FRAME_METHODS)?;

    let native: Function = frames.get("EnableMouse")?;
    frames.set(
        "EnableMouse",
        lua.create_function(move |lua, args: MultiValue| {
            let this = args.front().cloned();
            native.call::<()>(args)?;
            if let Some(Value::Table(this)) = this {
                let h = frame_handle_of(lua, &this)?;
                let input = of(lua, h);
                if input.click_off || input.motion_off {
                    update(lua, h, |input| {
                        input.click_off = false;
                        input.motion_off = false;
                    });
                    repick(lua);
                }
            }
            Ok(())
        })?,
    )?;
    let native: Function = frames.get("IsMouseEnabled")?;
    frames.set(
        "IsMouseEnabled",
        lua.create_function(move |lua, args: MultiValue| {
            if let Some(Value::Table(this)) = args.front() {
                let input = of(lua, frame_handle_of(lua, this)?);
                if input.click_off || input.motion_off {
                    return Ok(Value::Nil);
                }
            }
            native.call::<Value>(args)
        })?,
    )?;

    let half = |set: fn(&Lua, FrameHandle, bool)| {
        lua.create_function(move |lua, (this, args): (Table, MultiValue)| {
            let h = frame_handle_of(lua, &this)?;
            set(lua, h, bool_or_default(args.front(), false));
            Ok(())
        })
    };
    frames.set(
        "SetMouseClickEnabled",
        half(|lua, h, on| set_halves(lua, h, on, motion_enabled(lua, h)))?,
    )?;
    let motion = half(|lua, h, on| set_halves(lua, h, click_enabled(lua, h), on))?;
    frames.set("SetMouseMotionEnabled", motion.clone())?;
    frames.set("EnableMouseMotion", motion)?;

    let propagate = |usage: &'static str, set: fn(&mut Input, bool)| {
        lua.create_function(move |lua, (this, args): (Table, MultiValue)| {
            let h = frame_handle_of(lua, &this)?;
            let on = propagate_arg(&args, usage)?;
            update(lua, h, |input| set(input, on));
            Ok(())
        })
    };
    frames.set(
        "SetPropagateMouseClicks",
        propagate(PROPAGATE_CLICKS, |input, on| input.propagate_clicks = on)?,
    )?;
    frames.set(
        "SetPropagateMouseMotion",
        propagate(PROPAGATE_MOTION, |input, on| input.propagate_motion = on)?,
    )?;

    let asks = |answer: fn(&Lua, FrameHandle) -> bool| {
        lua.create_function(move |lua, this: Table| Ok(answer(lua, frame_handle_of(lua, &this)?)))
    };
    frames.set("IsMouseClickEnabled", asks(click_enabled)?)?;
    frames.set("IsMouseMotionEnabled", asks(motion_enabled)?)?;
    frames.set(
        "CanPropagateMouseClicks",
        asks(|lua, h| of(lua, h).propagates_clicks())?,
    )?;
    frames.set(
        "CanPropagateMouseMotion",
        asks(|lua, h| of(lua, h).propagates_motion())?,
    )?;

    frames.set(
        "SetPassThroughButtons",
        lua.create_function(|lua, (this, names): (Table, MultiValue)| {
            let h = frame_handle_of(lua, &this)?;
            let mask = pass_mask(names)?;
            update(lua, h, |input| input.pass = mask);
            Ok(())
        })?,
    )
}
