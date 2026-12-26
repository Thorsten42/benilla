//! ClassicAPI's `motion` argument of `OnEnter` and `OnLeave`, `function(self, motion)` as 3.3.5
//! passes it: true when a real mouse move changed the focus and the handler belongs to the frame
//! the hover walk is notifying; false for the walk's re-run at the saved cursor (something moved
//! under a still cursor) and for every other enter or leave: a frame hidden or disabled under the
//! cursor, `SetMouseFocus`, a handler's own nested change. A scripted enter or leave
//! ([`super::scripted_input`]) offers its own to the frame it runs for. 1.12 runs both scripts
//! bare, so a stock VM keeps that.
//!
//! Follows ClassicAPI's `frame/EnterLeaveMotion.cpp`.

use crate::script::Model;
use crate::widget::FrameHandle;
use mlua::Lua;

/// The hover walk in progress.
#[derive(Clone, Copy, Default)]
struct Pass {
    /// The walk runs at the saved cursor, not for a mouse move.
    repick: bool,
    /// The frame the walk is notifying now.
    notifying: Option<FrameHandle>,
    /// The frame a script enters or leaves now, and the `motion` it gave.
    offered: Option<(FrameHandle, bool)>,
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

/// The walk notifies no frame until the guard drops: a removal's leave, which a handler the walk
/// runs may cause.
pub(super) fn removing(lua: &Lua) -> Notifying<'_> {
    let mut now = pass(lua);
    let saved = now.notifying.take();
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

/// Puts an outer offer back when the scripted enter or leave ends.
pub(super) struct Offer<'lua> {
    lua: &'lua Lua,
    saved: Option<(FrameHandle, bool)>,
}

/// A script enters or leaves `h` with `motion` until the guard drops.
pub(super) fn offer(lua: &Lua, h: FrameHandle, motion: bool) -> Offer<'_> {
    let mut now = pass(lua);
    let saved = now.offered.replace((h, motion));
    lua.set_app_data(now);
    Offer { lua, saved }
}

impl Drop for Offer<'_> {
    fn drop(&mut self) {
        let mut now = pass(self.lua);
        now.offered = self.saved;
        self.lua.set_app_data(now);
    }
}

/// `motion`, for the `OnEnter` or `OnLeave` of frame `id` that starts now
/// ([`super::script_args`]).
pub(super) fn motion(lua: &Lua, id: u32) -> bool {
    let now = pass(lua);
    if now.offered.is_none() && now.notifying.is_none() {
        return false;
    }
    let h = lua
        .app_data_ref::<Model>()
        .and_then(|model| model.id_to_frame.get(&id).copied());
    match now.offered {
        Some((offered, motion)) if Some(offered) == h => motion,
        _ => !now.repick && h.is_some() && now.notifying == h,
    }
}
