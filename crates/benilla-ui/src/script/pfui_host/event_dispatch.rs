//! Registration changes made while an event is handed out. `RegisterEvent`, `UnregisterEvent` and
//! `UnregisterAllEvents` wait, for that event, until its outermost walk ends: the walk passes a
//! frame whose removal waits, a repeated change is one, and the opposite change for the same frame
//! cancels the one waiting. `RegisterAllEvents` registers at once and cancels the frame's waiting
//! removals. A VM without the layer has no [`Dispatch`], and each change is made at once, as 1.12
//! makes it.
//!
//! Follows ClassicAPI's `event/Dispatch.cpp`.

use mlua::Lua;

use crate::script::object::{register_event, unregister_event};
use crate::script::Model;
use crate::widget::FrameHandle;

/// A frame's registration change, waiting for the walk's end.
struct Change {
    frame: FrameHandle,
    unregister: bool,
}

/// An event being handed out. A handler can raise the same event again (`ADDON_LOADED` from
/// `LoadAddOn`): the inner walk shares the queue, and the outermost applies it.
struct Active {
    event: String,
    depth: u32,
    queue: Vec<Change>,
}

impl Active {
    /// Queue a change: the same one again is nothing, the opposite one cancels the one waiting,
    /// whose place the last takes. True when that changed the queue.
    fn change(&mut self, frame: FrameHandle, unregister: bool) -> bool {
        match self.queue.iter().position(|c| c.frame == frame) {
            Some(at) if self.queue[at].unregister == unregister => return false,
            Some(at) => {
                self.queue.swap_remove(at);
            }
            None => self.queue.push(Change { frame, unregister }),
        }
        true
    }
}

/// The events being handed out, and the walks running, innermost last.
#[derive(Default)]
struct Dispatch {
    active: Vec<Active>,
    walks: Vec<String>,
    edits: u32,
}

impl Dispatch {
    fn of(&mut self, event: &str) -> Option<&mut Active> {
        self.active
            .iter_mut()
            .find(|a| a.event.eq_ignore_ascii_case(event))
    }
}

pub(super) fn install(lua: &Lua) {
    lua.set_app_data(Dispatch::default());
}

/// A walk of `event` over its listeners starts; [`end`] follows it. False without the layer, where
/// nothing waits.
pub(crate) fn begin(lua: &Lua, event: &str) -> bool {
    let Some(mut now) = lua.app_data_mut::<Dispatch>() else {
        return false;
    };
    now.walks.push(event.to_string());
    match now.of(event) {
        Some(active) => active.depth += 1,
        None => now.active.push(Active {
            event: event.to_string(),
            depth: 1,
            queue: Vec::new(),
        }),
    }
    true
}

/// Whether the innermost walk passes `frame`: its removal from the event waits.
pub(crate) fn skips(lua: &Lua, frame: FrameHandle) -> bool {
    lua.app_data_ref::<Dispatch>().is_some_and(|now| {
        now.walks
            .last()
            .and_then(|event| now.active.iter().find(|a| a.event == *event))
            .and_then(|active| active.queue.iter().find(|c| c.frame == frame))
            .is_some_and(|change| change.unregister)
    })
}

/// The innermost walk is over. The outermost of its event makes the waiting changes, in order.
pub(crate) fn end(lua: &Lua) {
    let done = {
        let Some(mut now) = lua.app_data_mut::<Dispatch>() else {
            return;
        };
        let Some(event) = now.walks.pop() else {
            return;
        };
        let Some(at) = now.active.iter().position(|a| a.event == event) else {
            return;
        };
        now.active[at].depth -= 1;
        if now.active[at].depth > 0 {
            return;
        }
        now.active.remove(at)
    };
    if done.queue.is_empty() {
        return;
    }
    let mut model = lua.app_data_mut::<Model>().expect("model");
    for change in done.queue {
        if change.unregister {
            unregister_event(&mut model, change.frame, &done.event);
        } else {
            register_event(&mut model, change.frame, &done.event);
        }
    }
}

/// `frame`'s register or unregister for `event`, when the event is being handed out: it waits for
/// the walk's end, and the caller makes no change. False when the change is the caller's to make.
pub(crate) fn defer(lua: &Lua, event: &str, frame: FrameHandle, unregister: bool) -> bool {
    let Some(mut now) = lua.app_data_mut::<Dispatch>() else {
        return false;
    };
    let Some(changed) = now.of(event).map(|active| active.change(frame, unregister)) else {
        return false;
    };
    now.edits = now.edits.wrapping_add(u32::from(changed));
    true
}

/// `UnregisterAllEvents`: a removal waits on every event being handed out, whether or not the
/// frame is on its list, so a waiting register goes too. Answers those events, which the caller
/// leaves alone.
pub(crate) fn defer_all(lua: &Lua, frame: FrameHandle) -> Vec<String> {
    let Some(mut now) = lua.app_data_mut::<Dispatch>() else {
        return Vec::new();
    };
    let mut changed = 0;
    let events = now
        .active
        .iter_mut()
        .map(|active| {
            changed += u32::from(active.change(frame, true));
            active.event.clone()
        })
        .collect();
    now.edits = now.edits.wrapping_add(changed);
    events
}

/// `RegisterAllEvents` has put `frame` on every list: its waiting removals go.
pub(crate) fn registered_all(lua: &Lua, frame: FrameHandle) {
    if let Some(mut now) = lua.app_data_mut::<Dispatch>() {
        for active in &mut now.active {
            active.queue.retain(|c| c.frame != frame || !c.unregister);
        }
    }
}

/// The count of changes to the queues, by which `RegisterUnitEvent` tells whether its call changed
/// anything, and whether `event` is being handed out, when its register can have cancelled a
/// removal and left no trace.
pub fn state(lua: &Lua, event: &str) -> (u32, bool) {
    lua.app_data_mut::<Dispatch>()
        .map_or((0, false), |mut now| (now.edits, now.of(event).is_some()))
}
