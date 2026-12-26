//! The highlight lock on every frame: `SetHighlightLocked(locked)`, `IsHighlightLocked()`,
//! `LockHighlight()` and `UnlockHighlight()`. While it is on the frame's HIGHLIGHT layer shows
//! whether or not the cursor is over it, and the hover leaves the layer alone
//! (`crate::script::mouseover`). 1.12 gives the last two to Buttons alone, whose own they stay: a
//! Button's lock refreshes its label too.
//!
//! Follows ClassicAPI's `frame/HighlightLock.cpp`.

use mlua::{Lua, Table, Value};

use super::client_errors::bool_arg;
use super::own_methods;
use crate::order::DrawLayer;
use crate::script::object::frame_handle_of;
use crate::script::{Model, REG_FRAME_METHODS};
use crate::widget::KindState;

const USAGE: &str = "self:SetHighlightLocked(locked)";

/// The lock's setter (`0x76c2e0`), which does nothing on an unchanged value: a lock turns the layer
/// on, an unlock turns it off unless the frame holds the hover (`0x76c309`).
fn set(lua: &Lua, frame: &Table, on: bool) -> mlua::Result<()> {
    let h = frame_handle_of(lua, frame)?;
    let button = {
        let mut model = lua.app_data_mut::<Model>().expect("model");
        let hovered = model.mouseover == Some(h);
        let Some(f) = model.arena.frame_mut(h) else {
            return Ok(());
        };
        let button = matches!(f.kind_state, KindState::Button(_));
        if !button && std::mem::replace(&mut f.locked_highlight, on) != on && (on || !hovered) {
            f.set_layer_enabled(DrawLayer::Highlight, on);
        }
        button
    };
    if button {
        let own = if on {
            "LockHighlight"
        } else {
            "UnlockHighlight"
        };
        own_methods::call::<()>(lua, frame, own, ())?;
    }
    Ok(())
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    let frames: Table = lua.named_registry_value(REG_FRAME_METHODS)?;
    frames.set(
        "SetHighlightLocked",
        lua.create_function(|lua, (this, locked): (Table, Value)| {
            frame_handle_of(lua, &this)?;
            set(lua, &this, bool_arg(&locked, 2, USAGE)?)
        })?,
    )?;
    frames.set(
        "IsHighlightLocked",
        lua.create_function(|lua, this: Table| {
            let h = frame_handle_of(lua, &this)?;
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(model.arena.frame(h).is_some_and(|f| match &f.kind_state {
                KindState::Button(bs) => bs.locked_highlight,
                _ => f.locked_highlight,
            }))
        })?,
    )?;
    for (name, on) in [("LockHighlight", true), ("UnlockHighlight", false)] {
        frames.set(
            name,
            lua.create_function(move |lua, this: Table| set(lua, &this, on))?,
        )?;
    }
    Ok(())
}
