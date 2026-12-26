//! Mouse input a script makes, on every frame, texture and font string:
//! `FocusEnter([fromMouseMotion])`, `FocusExit([fromMouseMotion])`, `MouseDown([button])` and
//! `MouseUp([button])`. A gamepad interface drives the windows with them: it leaves the button it
//! was on, enters the next, and presses and releases what it clicks.
//!
//! A frame runs what the mouse runs on its type: the enter and leave notifies, a disabled Button
//! skipping them and a locked highlight staying on; the press and release slots at the centre of
//! its mouse rect ([`super::mouse_press`]), so the pair clicks a Button. A texture and a font string
//! run their own scripts, `OnMouseUp` with `upInside` true. `fromMouseMotion` is the scripts'
//! `motion`, on by default; the button is `"LeftButton"` by default, any case, and one the client
//! does not know reaches the scripts as `"UNKNOWN"`. The hover, `GetMouseFoci()` and a press in
//! progress stay as they are.
//!
//! Deviation: a press on the world frame runs its scripts and no binding, because the bindings of
//! the world's buttons run where the mouse is read, past the interface.
//!
//! Follows ClassicAPI's `frame/ScriptedInput.cpp`.

use mlua::{Function, Lua, Table, Value};

use super::client_errors::{bool_arg, string_arg};
use super::own_methods::{object_of, on_every_object};
use super::pointer_order::Target;
use super::{enter_leave_motion, motion_focus, mouse_input, mouse_press, region_input};

/// The engine's name of the button a script named: the button of its mask bit, else "UNKNOWN".
fn engine_name(button: &str) -> &'static str {
    match mouse_input::bit(button) {
        Some(1) => "LeftButton",
        Some(2) => "RightButton",
        Some(4) => "MiddleButton",
        Some(8) => "Button4",
        Some(16) => "Button5",
        _ => "UNKNOWN",
    }
}

fn focus(lua: &Lua, enter: bool, usage: &'static str) -> mlua::Result<Function> {
    lua.create_function(move |lua, (this, motion): (Table, Value)| {
        let object = object_of(lua, &this)?;
        let motion = motion.is_nil() || bool_arg(&motion, 2, usage)?;
        match object {
            Target::Frame(h) => {
                let _offer = enter_leave_motion::offer(lua, h, motion);
                motion_focus::notify_frame(lua, h, enter);
            }
            Target::Region(rh) => {
                let script = if enter { "OnEnter" } else { "OnLeave" };
                region_input::motion(lua, rh, script, motion);
            }
        }
        Ok(())
    })
}

fn press(lua: &Lua, down: bool, usage: &'static str) -> mlua::Result<Function> {
    lua.create_function(move |lua, (this, button): (Table, Value)| {
        let object = object_of(lua, &this)?;
        let button = string_arg(lua, button, 2, usage)?;
        let button = button.map_or("LeftButton", |name| engine_name(&name.to_string_lossy()));
        match object {
            Target::Frame(h) if down => mouse_press::scripted_press(lua, h, button),
            Target::Frame(h) => mouse_press::scripted_release(lua, h, button),
            Target::Region(rh) => region_input::scripted_click(lua, rh, button, down),
        }
        Ok(())
    })
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    let enter = focus(lua, true, "self:FocusEnter([fromMouseMotion])")?;
    on_every_object(lua, "FocusEnter", enter)?;
    let exit = focus(lua, false, "self:FocusExit([fromMouseMotion])")?;
    on_every_object(lua, "FocusExit", exit)?;
    let down = press(lua, true, "self:MouseDown([button])")?;
    on_every_object(lua, "MouseDown", down)?;
    let up = press(lua, false, "self:MouseUp([button])")?;
    on_every_object(lua, "MouseUp", up)
}
