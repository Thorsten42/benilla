//! ClassicAPI's motion focus as a list: the hover walk takes the first frame under the cursor that
//! takes motion and keeps going while the last frame taken propagates it
//! (`frame:SetPropagateMouseMotion(true)`), the next frame taken being the next one under the
//! cursor, not the parent. Every frame in the list is hovered (`IsMouseMotionFocus`,
//! `GetMouseFoci`); one that stays in the list across a change gets neither leave nor enter; the
//! ones that drop out leave, then the ones that join enter, each top first. `GetMouseFocus` and
//! every engine reader keep the first frame.
//!
//! A frame whose motion half is off (`SetMouseMotionEnabled(false)` with clicks on) is passed over
//! by the walk, so the frame under it takes the hover; its clicks are untouched.
//!
//! Deviation: a frame of the list below the first that hides or is destroyed leaves at the next
//! move or re-pick, not at once; the regions merge with the first frame only, so a region under a
//! propagating frame does not join the list.
//!
//! Follows ClassicAPI's `frame/MotionFocus.cpp`, `frame/MouseInput.cpp`.

use std::collections::HashSet;

use mlua::{Lua, Table, Value};

use crate::script::object::frame_handle_of;
use crate::script::Model;
use crate::widget::FrameHandle;

/// The frames with motion off or propagating it, those whose XML `propagateMouseInputMask` keeps
/// them from it, and the list's frames below the first.
#[derive(Default)]
struct Motion {
    off: HashSet<FrameHandle>,
    propagates: HashSet<FrameHandle>,
    masked: HashSet<FrameHandle>,
    below: Vec<FrameHandle>,
}

impl Motion {
    fn idle(&self) -> bool {
        self.off.is_empty() && self.propagates.is_empty() && self.below.is_empty()
    }

    fn propagates(&self, frame: &FrameHandle) -> bool {
        self.propagates.contains(frame) && !self.masked.contains(frame)
    }
}

/// `frame` never propagates its motion, whatever `SetPropagateMouseMotion` says.
pub(super) fn never_propagates(lua: &Lua, frame: FrameHandle) {
    if let Some(mut motion) = lua.app_data_mut::<Motion>() {
        motion.masked.insert(frame);
    }
}

/// The hover walk's list for the frame order `probe` (the frames taking the point at the cursor,
/// in probe order, as the engine's walk tests them) and the engine's own pick `first`: the first
/// frame with motion on, then while the last one propagates, the next ones with motion on.
/// Answers `None` when nothing changes the engine's pick.
pub(crate) fn walk(
    lua: &Lua,
    first: Option<FrameHandle>,
    probe: impl Iterator<Item = FrameHandle>,
) -> Option<(Option<FrameHandle>, Vec<FrameHandle>)> {
    let motion = lua.app_data_ref::<Motion>()?;
    if motion.idle() {
        return None;
    }
    let first_on = first.is_some_and(|h| !motion.off.contains(&h));
    if first_on && !first.is_some_and(|h| motion.propagates(&h)) {
        return Some((first, Vec::new()));
    }
    let mut taken: Vec<FrameHandle> = Vec::new();
    for h in probe.filter(|h| !motion.off.contains(h)) {
        let more = taken.last().is_none_or(|last| motion.propagates(last));
        if !more {
            break;
        }
        taken.push(h);
    }
    let mut taken = taken.into_iter();
    Some((taken.next(), taken.collect()))
}

/// The list's change from (`old_first`, the kept frames below it) to (`new_first`, `below`): the
/// frames to leave and to enter, each top first, the first frames' own included only when they
/// leave or join the whole list.
pub(crate) struct Change {
    pub leaves: Vec<FrameHandle>,
    pub enters: Vec<FrameHandle>,
}

pub(crate) fn change(
    lua: &Lua,
    old_first: Option<FrameHandle>,
    new_first: Option<FrameHandle>,
    below: Vec<FrameHandle>,
) -> Change {
    let Some(mut motion) = lua.app_data_mut::<Motion>() else {
        return Change {
            leaves: old_first
                .filter(|&o| Some(o) != new_first)
                .into_iter()
                .collect(),
            enters: new_first
                .filter(|&n| Some(n) != old_first)
                .into_iter()
                .collect(),
        };
    };
    let old: Vec<FrameHandle> = old_first
        .into_iter()
        .chain(std::mem::replace(&mut motion.below, below.clone()))
        .collect();
    let new: Vec<FrameHandle> = new_first.into_iter().chain(below).collect();
    Change {
        leaves: old.iter().copied().filter(|h| !new.contains(h)).collect(),
        enters: new.iter().copied().filter(|h| !old.contains(h)).collect(),
    }
}

/// The list's frames below the first, live ones only.
fn below(lua: &Lua) -> Vec<FrameHandle> {
    let Some(motion) = lua.app_data_ref::<Motion>() else {
        return Vec::new();
    };
    let model = lua.app_data_ref::<Model>().expect("model");
    motion
        .below
        .iter()
        .copied()
        .filter(|&h| model.arena.frame(h).is_some())
        .collect()
}

fn set(
    lua: &Lua,
    this: &Table,
    on: bool,
    pick: fn(&mut Motion) -> &mut HashSet<FrameHandle>,
) -> mlua::Result<()> {
    let h = frame_handle_of(lua, this)?;
    let Some(mut motion) = lua.app_data_mut::<Motion>() else {
        return Ok(());
    };
    let changed = if on {
        pick(&mut motion).insert(h)
    } else {
        pick(&mut motion).remove(&h)
    };
    drop(motion);
    if changed {
        lua.app_data_mut::<Model>().expect("model").hover_repick = true;
    }
    Ok(())
}

/// `setMotionOff(frame, off)`, `setPropagatesMotion(frame, on)` and `propagatesMotion(frame)` into
/// `halves`, the table `modern_widgets.lua` keeps the mouse halves through; `GetMouseFoci()` and
/// `frame:IsMouseMotionFocus()`.
pub(crate) fn install(lua: &Lua, halves: &Table) -> mlua::Result<()> {
    lua.set_app_data(Motion::default());
    halves.set(
        "setMotionOff",
        lua.create_function(|lua, (this, off): (Table, bool)| {
            set(lua, &this, off, |m| &mut m.off)
        })?,
    )?;
    halves.set(
        "setPropagatesMotion",
        lua.create_function(|lua, (this, on): (Table, bool)| {
            set(lua, &this, on, |m| &mut m.propagates)
        })?,
    )?;
    halves.set(
        "propagatesMotion",
        lua.create_function(|lua, this: Table| {
            let h = frame_handle_of(lua, &this)?;
            let motion = lua.app_data_ref::<Motion>();
            Ok(motion.is_some_and(|motion| motion.propagates(&h)))
        })?,
    )?;
    // The regions in the focus first (they draw over the first frame), then the frames.
    lua.globals().set(
        "GetMouseFoci",
        lua.create_function(|lua, ()| {
            let list = lua.create_table()?;
            for region in super::region_input::focus_wrappers(lua)? {
                list.raw_push(region)?;
            }
            let first = lua.app_data_ref::<Model>().expect("model").mouseover;
            for h in first.into_iter().chain(below(lua)) {
                let id = lua.app_data_mut::<Model>().expect("model").frame_id(h);
                list.raw_push(crate::script::object::frame_wrapper(lua, id)?)?;
            }
            Ok(list)
        })?,
    )?;
    let frames: Table = lua.named_registry_value(super::super::REG_FRAME_METHODS)?;
    frames.set(
        "IsMouseMotionFocus",
        lua.create_function(|lua, this: Table| {
            let h = frame_handle_of(lua, &this)?;
            let first = lua.app_data_ref::<Model>().expect("model").mouseover;
            Ok(Value::Boolean(first == Some(h) || below(lua).contains(&h)))
        })?,
    )?;
    Ok(())
}
