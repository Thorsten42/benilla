//! The `OnMinMaxChanged(self, min, max)` script of a StatusBar and a Slider, as 4.3.4 runs it: a
//! range that differs from the one set is stored, the script runs, and only then is the held value
//! applied again, which 1.12 does on every call. The range that is set already goes to 1.12's own
//! setter, with no script. A script's write, an XML range (read after the level's `<Scripts>`), a
//! slider's step and the engine's health bars all come through here.
//!
//! A bar leaving a timer is always given a new range and keeps no value: the script runs, a value
//! it sets is applied, and otherwise `GetValue` reads the minimum.
//!
//! Follows ClassicAPI's `frame/MinMaxChanged.cpp`.

use crate::script::object::frame_handle_of;
use crate::script::statusbar::{run_fire, BarFire};
use crate::script::Model;
use crate::widget::{FrameHandle, KindState};
use mlua::{Lua, Table};

/// `SetMinMaxValues(min, max)` on the bar or slider `this`. `false` leaves it to the stock setter:
/// the range is set already, or the client is a stock one.
pub(crate) fn set_range(lua: &Lua, this: &Table, min: f32, max: f32) -> mlua::Result<bool> {
    Ok(write_range(lua, frame_handle_of(lua, this)?, min, max))
}

/// [`set_range`] on a frame of the engine's.
pub(crate) fn write_range(lua: &Lua, frame: FrameHandle, min: f32, max: f32) -> bool {
    let ((min, max), had_value) = {
        let mut model = lua.app_data_mut::<Model>().expect("model");
        if !model.classicapi {
            return false;
        }
        let stored = match model.arena.frame_mut(frame).map(|f| &mut f.kind_state) {
            Some(KindState::StatusBar(bar)) => bar
                .new_range(min, max)
                .map(|range| (range, bar.store_range(min, max))),
            Some(KindState::Slider(slider)) => slider
                .new_range(min, max)
                .map(|range| (range, slider.store_range(min, max))),
            _ => None,
        };
        let Some(stored) = stored else {
            return false;
        };
        stored
    };
    run_fire(lua, frame, BarFire::Range(min, max));
    // The value held before, or set by the script.
    let value = with_state(lua, frame, |state| match state {
        KindState::StatusBar(bar) => bar.reapply(had_value).map(|value| (value, false)),
        KindState::Slider(slider) => slider.reapply().map(|value| (value, true)),
        _ => None,
    });
    match value {
        Some((value, true)) => crate::script::slider::run_changed(lua, frame, value, false),
        Some((value, false)) => run_fire(lua, frame, BarFire::Value(value)),
        None => {}
    }
    true
}

/// `SetMinMaxValues(min, max)` on a bar whose timer has just gone.
pub(super) fn end_timer(lua: &Lua, frame: FrameHandle, min: f32, max: f32) {
    let range = with_state(lua, frame, |state| match state {
        KindState::StatusBar(bar) => Some(bar.end_timer(min, max)),
        _ => None,
    });
    let Some((min, max)) = range else {
        return;
    };
    run_fire(lua, frame, BarFire::Range(min, max));
    let value = with_state(lua, frame, |state| match state {
        KindState::StatusBar(bar) => bar.settle_timer_end(),
        _ => None,
    });
    if let Some(value) = value {
        run_fire(lua, frame, BarFire::Value(value));
    }
}

fn with_state<T>(
    lua: &Lua,
    frame: FrameHandle,
    f: impl FnOnce(&mut KindState) -> Option<T>,
) -> Option<T> {
    let mut model = lua.app_data_mut::<Model>().expect("model");
    f(&mut model.arena.frame_mut(frame)?.kind_state)
}
