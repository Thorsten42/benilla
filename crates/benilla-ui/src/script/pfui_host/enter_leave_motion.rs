//! ClassicAPI's `motion` argument of `OnEnter` and `OnLeave`, `function(self, motion)` as 3.3.5
//! passes it: true when a real mouse move changed the focus and the handler belongs to the frame
//! the hover walk is notifying; false for the walk's re-run at the saved cursor (something moved
//! under a still cursor) and for every other enter or leave: a frame hidden or disabled under the
//! cursor, `SetMouseFocus`, a handler's own nested change. 1.12 runs both scripts bare, so a stock
//! VM keeps that.
//!
//! Follows ClassicAPI's `frame/EnterLeaveMotion.cpp`.

use crate::script::Model;
use crate::widget::FrameHandle;
use mlua::{Lua, Value};

/// The hover walk in progress.
#[derive(Clone, Copy, Default)]
struct Pass {
    /// The walk runs at the saved cursor, not for a mouse move.
    repick: bool,
    /// The frame the walk is notifying now.
    notifying: Option<FrameHandle>,
}

fn pass(lua: &Lua) -> Pass {
    lua.app_data_ref::<Pass>().map(|p| *p).unwrap_or_default()
}

/// The update's re-run of the walk at the saved cursor starts (`true`) or ended.
pub(crate) fn repick(lua: &Lua, on: bool) {
    let mut now = pass(lua);
    now.repick = on;
    lua.set_app_data(now);
}

/// The walk notifies `h` until the guard drops.
pub(crate) struct Notifying<'lua> {
    lua: &'lua Lua,
    saved: Option<FrameHandle>,
}

pub(crate) fn notifying(lua: &Lua, h: FrameHandle) -> Notifying<'_> {
    let mut now = pass(lua);
    let saved = now.notifying.replace(h);
    lua.set_app_data(now);
    Notifying { lua, saved }
}

impl Drop for Notifying<'_> {
    fn drop(&mut self) {
        let mut now = pass(self.lua);
        now.notifying = self.saved;
        self.lua.set_app_data(now);
    }
}

/// A bare `OnEnter` or `OnLeave` of frame `id` takes `motion` as its one argument where the layer
/// is installed; every other run keeps `extra`.
pub(crate) fn with_motion(lua: &Lua, id: u32, script: &str, extra: Vec<Value>) -> Vec<Value> {
    if !extra.is_empty() || !matches!(script, "OnEnter" | "OnLeave") || !super::xml::active(lua) {
        return extra;
    }
    let now = pass(lua);
    let motion = !now.repick
        && now.notifying.is_some()
        && lua
            .app_data_ref::<Model>()
            .is_some_and(|model| model.id_to_frame.get(&id).copied() == now.notifying);
    vec![Value::Boolean(motion)]
}
