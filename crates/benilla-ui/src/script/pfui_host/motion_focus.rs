//! ClassicAPI's motion focus, the hover as a list: the hover pass takes the first object under the
//! cursor that takes motion, a frame or a region ([`super::pointer_order`]), and keeps going while
//! the last one taken propagates it (`SetPropagateMouseMotion(true)`). The next one taken is the
//! next one under the cursor, not the parent. All of them are hovered (`IsMouseMotionFocus`,
//! `GetMouseFoci`).
//!
//! One that stays in the list across a change gets neither leave nor enter; the ones that drop out
//! leave, then the ones that join enter, each top first, with the new list in place before any
//! script runs, and one a script took out meanwhile is not entered.
//!
//! [`Model::mouseover`] is the list's first frame, so `GetMouseFocus` and every engine reader keep
//! seeing one frame. A region alone over the world leaves it empty, and the pass still answers that
//! the interface has the cursor ([`pass`]).
//!
//! A frame or region that hides, or whose motion is turned off, is out at once with
//! `OnLeave(self, false)`, wherever in the list it is; the next listed frame is then the first, and
//! the update picks again. Entering freelook makes the world frame the whole list.
//!
//! In a VM of the layer the list is the hover's one state: each writer of [`Model::mouseover`] comes
//! here first ([`installed`]).
//!
//! Follows ClassicAPI's `frame/MotionFocus.cpp`, `frame/MouseInput.cpp`, `frame/RegionInput.cpp`.

use mlua::{Lua, Table};

use super::pointer_order::{takes_point, walk, Target};
use super::{enter_leave_motion, mouse_input, mouse_press, region_input};
use crate::script::object::{frame_handle_of, frame_wrapper};
use crate::script::region::{region_handle_of, region_wrapper};
use crate::script::{button, mouseover, Model};
use crate::widget::FrameHandle;

/// The hovered objects, top first.
#[derive(Default)]
struct Focus(Vec<Target>);

/// Whether this VM keeps the hover as a list.
pub(crate) fn installed(lua: &Lua) -> bool {
    lua.app_data_ref::<Focus>().is_some()
}

pub(super) fn holds(lua: &Lua, object: Target) -> bool {
    lua.app_data_ref::<Focus>()
        .is_some_and(|focus| focus.0.contains(&object))
}

fn first_frame(list: &[Target]) -> Option<FrameHandle> {
    list.iter().find_map(|&object| match object {
        Target::Frame(h) => Some(h),
        Target::Region(_) => None,
    })
}

/// The list for a cursor at `at`, where the engine's sweep picked `first`.
fn under(lua: &Lua, at: (f32, f32), first: Option<FrameHandle>) -> Vec<Target> {
    let regions = region_input::candidates(lua, at, |region| region.motion);
    if regions.is_empty() && mouse_input::idle(lua) {
        return first.map(Target::Frame).into_iter().collect();
    }
    let model = lua.app_data_ref::<Model>().expect("model");
    walk(
        &model,
        |h| takes_point(lua, &model, h, at) && !mouse_input::of(lua, h).motion_off,
        regions,
        |object| match object {
            Target::Frame(h) => mouse_input::of(lua, h).propagates_motion(),
            Target::Region(rh) => region_input::of(lua, rh).propagates_motion,
        },
    )
}

/// The hover pass for a cursor at `at`, where the engine's sweep picked `first`. Answers the id of
/// the frame that has the cursor: the list's first, or the owner of a region that has it alone.
pub(crate) fn pass(lua: &Lua, at: (f32, f32), first: Option<FrameHandle>) -> Option<u32> {
    let list = under(lua, at, first);
    let answer = {
        let model = lua.app_data_ref::<Model>().expect("model");
        let owner = || match list.first() {
            Some(&Target::Region(rh)) => model.arena.region(rh).map(|r| r.owner),
            _ => None,
        };
        first_frame(&list)
            .or_else(owner)
            .and_then(|h| model.frame_to_id.get(&h).copied())
    };
    apply(lua, list, true);
    answer
}

/// The world frame `h` takes the hover as freelook starts (`SetMouseFocus`, `0x764dc0`).
pub(crate) fn set(lua: &Lua, h: FrameHandle) {
    apply(lua, vec![Target::Frame(h)], false);
}

/// The pointer left the window: nothing is hovered.
pub(crate) fn clear(lua: &Lua) {
    apply(lua, Vec::new(), false);
}

/// Make `list` the hover. `moved` says the pass does it, whose frames' notifies are the ones a
/// mouse move causes ([`enter_leave_motion`]).
fn apply(lua: &Lua, list: Vec<Target>, moved: bool) {
    let old = {
        let mut focus = lua.app_data_mut::<Focus>().expect("installed");
        std::mem::replace(&mut focus.0, list.clone())
    };
    lua.app_data_mut::<Model>().expect("model").mouseover = first_frame(&list);
    for &object in old.iter().filter(|object| !list.contains(object)) {
        notify(lua, object, false, true, moved);
    }
    for &object in list.iter().filter(|object| !old.contains(object)) {
        if holds(lua, object) {
            notify(lua, object, true, true, moved);
        }
    }
}

/// Take `object` out of the hover at once, where it is in it.
pub(super) fn remove(lua: &Lua, object: Target) {
    let first = {
        let Some(mut focus) = lua.app_data_mut::<Focus>() else {
            return;
        };
        let Some(at) = focus.0.iter().position(|&held| held == object) else {
            return;
        };
        focus.0.remove(at);
        first_frame(&focus.0)
    };
    {
        let mut model = lua.app_data_mut::<Model>().expect("model");
        model.mouseover = first;
        model.hover_repick = true;
    }
    if let Target::Frame(h) = object {
        // The notify's argument 1 clears the frame's drag arm (`0x76b725`).
        mouse_press::disarm(lua, h);
    }
    let _removing = enter_leave_motion::removing(lua);
    notify(lua, object, false, false, false);
}

/// Frame `h` left the mouse index, hidden or its mouse turned off: it is out of the press and of
/// the hover. `engine` is the leave the engine would run for it, answered unless the list has run
/// its own.
pub(crate) fn removed(
    lua: &Lua,
    h: FrameHandle,
    engine: Option<Option<u32>>,
) -> Option<Option<u32>> {
    if !installed(lua) {
        return engine;
    }
    mouse_press::forget(lua, Target::Frame(h));
    remove(lua, Target::Frame(h));
    None
}

/// `object`'s enter or leave notify. A region's script takes `motion`, true for any change of the
/// list and false for a removal; a frame's is marked as the pass's own when `moved`. One destroyed
/// meanwhile gets nothing.
fn notify(lua: &Lua, object: Target, enter: bool, motion: bool, moved: bool) {
    let h = match object {
        Target::Region(rh) => {
            let script = if enter { "OnEnter" } else { "OnLeave" };
            return region_input::motion(lua, rh, script, motion);
        }
        Target::Frame(h) => h,
    };
    let _notifying = moved.then(|| enter_leave_motion::notifying(lua, h));
    notify_frame(lua, h, enter);
}

/// Frame `h`'s own enter or leave notify, by its type; one destroyed gets nothing.
pub(super) fn notify_frame(lua: &Lua, h: FrameHandle, enter: bool) {
    // A disabled Button is hovered and runs neither script ([`button::hover_notify_runs`]), read
    // as its notify runs, after what the ones before it did.
    let script = {
        let model = lua.app_data_ref::<Model>().expect("model");
        if model.arena.frame(h).is_none() {
            return;
        }
        button::hover_notify_runs(&model, Some(h))
            .then(|| model.frame_to_id.get(&h).copied())
            .flatten()
    };
    match script {
        _ if !enter => mouseover::leave(lua, h, script),
        Some(id) => mouseover::enter(lua, h, id),
        // One with motion scripts while disabled runs its bare `OnEnter`.
        None => mouseover::disabled_motion(lua, h, "OnEnter"),
    }
}

/// `object` as Lua has it; none for one destroyed.
pub(super) fn wrapper(lua: &Lua, object: Target) -> mlua::Result<Option<Table>> {
    match object {
        Target::Frame(h) => {
            let id = {
                let mut model = lua.app_data_mut::<Model>().expect("model");
                if model.arena.frame(h).is_none() {
                    return Ok(None);
                }
                model.frame_id(h)
            };
            frame_wrapper(lua, id).map(Some)
        }
        Target::Region(rh) => {
            let id = {
                let mut model = lua.app_data_mut::<Model>().expect("model");
                if model.arena.region(rh).is_none() {
                    return Ok(None);
                }
                model.region_id(rh)
            };
            region_wrapper(lua, id).map(Some)
        }
    }
}

/// The hovered frame's id.
pub(super) fn hovered(lua: &Lua) -> Option<u32> {
    let model = lua.app_data_ref::<Model>().expect("model");
    let hovered = model.mouseover?;
    model.frame_to_id.get(&hovered).copied()
}

/// The frame a drag is dropped on, `hit` the top one at the cursor: the hovered one, which a frame
/// without motion over it is not.
pub(crate) fn receiver(lua: &Lua, hit: Option<u32>) -> Option<u32> {
    if !installed(lua) || (mouse_input::idle(lua) && region_input::idle(lua)) {
        return hit;
    }
    hovered(lua)
}

/// `GetMouseFoci()`, and `IsMouseMotionFocus()` of frames, textures and font strings.
pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(Focus::default());
    lua.globals().set(
        "GetMouseFoci",
        lua.create_function(|lua, ()| {
            let objects = lua
                .app_data_ref::<Focus>()
                .map(|focus| focus.0.clone())
                .unwrap_or_default();
            let list = lua.create_table()?;
            for object in objects {
                if let Some(object) = wrapper(lua, object)? {
                    list.raw_push(object)?;
                }
            }
            Ok(list)
        })?,
    )?;
    let frames: Table = lua.named_registry_value(crate::script::REG_FRAME_METHODS)?;
    frames.set(
        "IsMouseMotionFocus",
        lua.create_function(|lua, this: Table| {
            Ok(holds(lua, Target::Frame(frame_handle_of(lua, &this)?)))
        })?,
    )?;
    for registry in [
        crate::script::REG_TEXTURE_METHODS,
        crate::script::REG_FONTSTRING_METHODS,
    ] {
        let regions: Table = lua.named_registry_value(registry)?;
        regions.set(
            "IsMouseMotionFocus",
            lua.create_function(|lua, this: Table| {
                Ok(holds(lua, Target::Region(region_handle_of(lua, &this)?)))
            })?,
        )?;
    }
    Ok(())
}
