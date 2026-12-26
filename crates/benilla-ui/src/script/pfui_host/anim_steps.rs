//! The frames whose animation groups step in the update walk right after the frame's own
//! `OnUpdate`, as ClassicAPI ticks a region's groups from its frame's update: a frame's own, a
//! texture's or font string's parent. A frame the walk passes (hidden) steps nothing, so its
//! groups wait.
//!
//! Follows ClassicAPI's `animation/Region.cpp`.

use mlua::{Function, Lua, Table};

use crate::script::object::frame_handle_of;
use crate::script::Model;

/// Registry key of the layer's step, `fn(frameId, elapsed)`.
const STEP: &str = "benilla.pfui.anim_step";

/// Watch `frame` (`on`) or stop: its walk turn then steps its regions' groups. Answers the frame's
/// id, which the step names it by.
pub fn watch(lua: &Lua, frame: &Table, on: bool) -> mlua::Result<u32> {
    let h = frame_handle_of(lua, frame)?;
    let mut model = lua.app_data_mut::<Model>().expect("model");
    if on {
        model.anim_frames.insert(h);
    } else {
        model.anim_frames.remove(&h);
    }
    Ok(model.frame_id(h))
}

/// The layer's step, which the walk calls with a watched frame's id and the tick's elapsed time,
/// and with nothing at its head ([`begin_pass`]).
pub fn set_step(lua: &Lua, step: Function) -> mlua::Result<()> {
    lua.set_named_registry_value(STEP, step)
}

/// The walk's head: the layer counts a new pass, in which each animated region gets its stored
/// state back once.
pub(crate) fn begin_pass(lua: &Lua) -> mlua::Result<()> {
    match lua.named_registry_value::<Option<Function>>(STEP)? {
        Some(step) => step.call::<()>(()),
        None => Ok(()),
    }
}

/// Run the step for frame `id`.
pub(crate) fn step(lua: &Lua, id: u32, elapsed: f32) -> mlua::Result<()> {
    match lua.named_registry_value::<Option<Function>>(STEP)? {
        Some(step) => step.call::<()>((id, f64::from(elapsed))),
        None => Ok(()),
    }
}
