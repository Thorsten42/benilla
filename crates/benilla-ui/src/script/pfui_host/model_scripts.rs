//! The `OnModelLoaded` and `OnAnimStarted` scripts of the model panes, as 3.80.2 runs them, both
//! with no arguments. The first runs once the pane's model is there and its camera installed. The
//! second runs each time a sequence begins on the model: a play, the Stand a file arrives with
//! when it streams in, a character pane's own Stand after a build, its turns, and the Stand after
//! a sequence's end. A model whose file is resident makes its Stand before the pane owns it, which
//! raises nothing.
//!
//! A model raises them where no script may run, so they wait ([`crate::widget::ModelEvents`]) for
//! the head of the next frame; Lua's `SetModel` runs them before it returns. One is raised only
//! for a pane that has a handler for it then.
//!
//! Deviation: the host builds a character pane's copy after the call that asks for it, so the
//! scripts of `SetUnit` and `SetDisplayInfo` run at the head of a later frame, where the DLL runs
//! them inside the call.
//!
//! Deviation: a file still streaming keeps the last `SetSequence` alone, so its arrival starts
//! Stand and that one, where the DLL plays every call made meanwhile.
//!
//! Deviation: what a handler raises itself waits for the next frame. The DLL runs it in the same
//! pass, which never ends for an `OnAnimStarted` handler that plays a sequence.
//!
//! Follows ClassicAPI's `model/ModelScripts.cpp`.

use crate::script::event::fire_widget_handler;
use crate::script::Model;
use crate::widget::{FrameHandle, KindState, ModelScript};
use mlua::Lua;

/// `SetScript` gave the pane `h` a handler for `script`, or took it (`on` false).
pub(crate) fn listen(model: &mut Model, h: FrameHandle, script: &str, on: bool) {
    if !model.classicapi {
        return;
    }
    let Some(script) = ModelScript::of(script) else {
        return;
    };
    let Some(KindState::Model(m)) = model.arena.frame_mut(h).map(|f| &mut f.kind_state) else {
        return;
    };
    m.listen(script, on);
    // A pane whose last handler goes leaves at the next run, which still owes it what was raised:
    // a handler set by then runs.
    if on && !model.model_listeners.contains(&h) {
        model.model_listeners.push(h);
    }
}

/// Run what the panes' models raised since the last run. Inside a handler of its own it runs
/// nothing.
pub(crate) fn run(lua: &Lua) {
    let due: Vec<(u32, &'static str)> = {
        let mut model = lua.app_data_mut::<Model>().expect("model");
        let model = &mut *model;
        if model.model_listeners.is_empty() || model.model_scripts_run {
            return;
        }
        let mut due = Vec::new();
        let mut listeners = std::mem::take(&mut model.model_listeners);
        listeners.retain(|&h| {
            let Some(KindState::Model(m)) = model.arena.frame_mut(h).map(|f| &mut f.kind_state)
            else {
                return false;
            };
            let (raised, listens) = (m.take_raised(), m.listens());
            if !raised.is_empty() {
                let id = model.frame_id(h);
                due.extend(raised.into_iter().map(|script| (id, script.name())));
            }
            listens
        });
        model.model_listeners = listeners;
        model.model_scripts_run = !due.is_empty();
        due
    };
    if due.is_empty() {
        return;
    }
    for (id, script) in due {
        if let Err(e) = fire_widget_handler(lua, id, script, Vec::new()) {
            super::report_error(lua, e.to_string());
        }
    }
    lua.app_data_mut::<Model>()
        .expect("model")
        .model_scripts_run = false;
}
