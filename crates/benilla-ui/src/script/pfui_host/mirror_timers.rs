//! `GetMirrorTimerInfo(index)` and `GetMirrorTimerProgress(timer)`, ClassicAPI's readers for the
//! fatigue, breath and feign-death bars (`unit/MirrorTimer.cpp`). 1.12's handler (`0x5e7990`)
//! only signals the edges; ClassicAPI keeps 3.3.5's per-type slot beside it, and so does this:
//! a start writes its type's slot and stamps the time, a pause writes nothing (vmangos and
//! Tortoise never send one, restating with a start instead), a stop empties the slot. The app
//! records each edge before it raises it, as ClassicAPI's packet subscriber runs before the
//! engine's handler, so a `MIRROR_TIMER_*` handler already reads the new state.
//!
//! ClassicAPI also empties every slot on `PLAYER_LEAVING_WORLD`, in an observer that runs before
//! the event's walk (after a release, `StopMirrorTimers` `0x5e9b90` has signalled a stop for each
//! type without a packet, which comes through [`stop`]); here that is the event's before-walk
//! pass, so a worldport and a `/reload` empty them as well. The time is a monotonic clock read at
//! the start and at each progress call, as ClassicAPI reads the tick count, not `GetTime()`'s
//! per-frame clock.
//!
//! Follows ClassicAPI's `unit/MirrorTimer.cpp`.

use std::time::Instant;

use mlua::{Lua, MultiValue, Value};

/// The three types the wire names, in its order: fatigue (`EXHAUSTION`), breath, feign death.
const NAMES: [&str; 3] = ["EXHAUSTION", "BREATH", "FEIGNDEATH"];

/// 3.3.5's `MirrorTimerInfo`; an empty slot is all zero and reads `"UNKNOWN"`.
#[derive(Clone, Default, PartialEq, Debug)]
struct Timer {
    active: bool,
    /// ms, as of `start`.
    value: i32,
    /// ms.
    max: i32,
    /// ms of value per ms of time: negative drains, positive refills.
    scale: i32,
    paused: bool,
    label: String,
    spell_id: u32,
    /// The clock at the start; `None` in an empty slot.
    start: Option<Instant>,
}

#[derive(Default)]
struct State([Timer; 3]);

/// One start as the packet carries it, with the bar's caption the app resolved for its event.
#[derive(Clone, Copy)]
pub struct MirrorTimerStart<'a> {
    pub kind: u32,
    pub value: i32,
    pub max: i32,
    pub scale: i32,
    pub paused: bool,
    pub spell_id: u32,
    pub label: &'a str,
}

/// Record a start in its type's slot; a type past the three is dropped, as ClassicAPI drops it.
pub fn start(lua: &Lua, start: MirrorTimerStart) {
    let now = Instant::now();
    let Some(mut state) = lua.app_data_mut::<State>() else {
        return;
    };
    let Some(slot) = state.0.get_mut(start.kind as usize) else {
        return;
    };
    *slot = Timer {
        active: true,
        value: start.value,
        max: start.max,
        scale: start.scale,
        paused: start.paused,
        label: start.label.to_string(),
        spell_id: start.spell_id,
        start: Some(now),
    };
}

/// Empty `kind`'s slot.
pub fn stop(lua: &Lua, kind: u32) {
    if let Some(mut state) = lua.app_data_mut::<State>() {
        if let Some(slot) = state.0.get_mut(kind as usize) {
            *slot = Timer::default();
        }
    }
}

/// Empty every slot: ClassicAPI's `PLAYER_LEAVING_WORLD` observer.
fn clear(lua: &Lua) {
    if let Some(mut state) = lua.app_data_mut::<State>() {
        *state = State::default();
    }
}

/// 3.3.5's `value + scale * (now - start)`, except that a paused timer holds its value, which
/// 3.3.5 keeps extrapolating; an empty slot reads 0. Whole milliseconds in 32 bits, as
/// ClassicAPI's ints and its tick count wrap.
fn progress(timer: &Timer, now: Instant) -> f64 {
    let Some(start) = timer.start.filter(|_| !timer.paused) else {
        return f64::from(timer.value);
    };
    let elapsed = now.saturating_duration_since(start).as_millis() as u32 as i32;
    f64::from(timer.value.wrapping_add(timer.scale.wrapping_mul(elapsed)))
}

/// A Lua number or a string that reads as one, as `lua_isnumber` takes it.
fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Integer(i) => Some(*i as f64),
        Value::Number(n) => Some(*n),
        Value::String(s) => s.to_str().ok()?.trim().parse().ok(),
        _ => None,
    }
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(State::default());
    super::set_before_walk(
        lua,
        "PLAYER_LEAVING_WORLD",
        lua.create_function(|lua, ()| {
            clear(lua);
            Ok(())
        })?,
    )?;
    let g = lua.globals();
    // Six values as 3.3.5 returns them plus retail's spell id; an empty slot answers "UNKNOWN" and
    // zeros, an index outside 1 to 3 answers nothing.
    g.set(
        "GetMirrorTimerInfo",
        lua.create_function(|lua, index: Value| {
            let Some(index) = number(&index) else {
                return Err(mlua::Error::runtime("Usage: GetMirrorTimerInfo(index)"));
            };
            let index = index as i64 - 1;
            let state = lua
                .app_data_ref::<State>()
                .expect("mirror timers installed");
            let Some(timer) = usize::try_from(index).ok().and_then(|i| state.0.get(i)) else {
                return Ok(MultiValue::new());
            };
            let name = if timer.active {
                NAMES[index as usize]
            } else {
                "UNKNOWN"
            };
            Ok(MultiValue::from_vec(vec![
                Value::String(lua.create_string(name)?),
                Value::Number(f64::from(timer.value)),
                Value::Number(f64::from(timer.max)),
                Value::Number(f64::from(timer.scale)),
                Value::Number(if timer.paused { 1.0 } else { 0.0 }),
                Value::String(lua.create_string(&timer.label)?),
                Value::Number(f64::from(timer.spell_id)),
            ]))
        })?,
    )?;
    // The name matches case-insensitively; one that names no timer answers nothing.
    g.set(
        "GetMirrorTimerProgress",
        lua.create_function(|lua, timer: Value| {
            let name = match &timer {
                Value::String(s) => s.to_string_lossy(),
                Value::Integer(_) | Value::Number(_) => timer.to_string()?,
                _ => {
                    return Err(mlua::Error::runtime(
                        "Usage: GetMirrorTimerProgress(\"timer\")",
                    ))
                }
            };
            let Some(kind) = NAMES.iter().position(|n| n.eq_ignore_ascii_case(&name)) else {
                return Ok(MultiValue::new());
            };
            let now = Instant::now();
            let state = lua
                .app_data_ref::<State>()
                .expect("mirror timers installed");
            Ok(MultiValue::from_vec(vec![Value::Number(progress(
                &state.0[kind],
                now,
            ))]))
        })?,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{progress, Timer};

    #[test]
    fn progress_runs_by_the_scale_from_the_start_and_a_paused_timer_holds() {
        let start = Instant::now();
        let mut timer = Timer {
            active: true,
            value: 60_000,
            max: 60_000,
            scale: -1,
            start: Some(start),
            ..Default::default()
        };
        let later = start + Duration::from_millis(2_500);
        assert_eq!(progress(&timer, later), 57_500.0);
        assert_eq!(progress(&timer, start), 60_000.0);
        timer.paused = true;
        assert_eq!(progress(&timer, later), 60_000.0);
        assert_eq!(progress(&Timer::default(), later), 0.0);
    }
}
