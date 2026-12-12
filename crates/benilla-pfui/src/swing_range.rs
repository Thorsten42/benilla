//! `C_SwingTimer`: whether the current target is in range for each `Enum.PlayerSwingType`, asked
//! of the host at the call ([`SwingRangeQuery`]), and `PLAYER_SWING_RANGE_UPDATE` when an enabled
//! type's answer changes, watched each frame ([`watch`]).
//!
//! Follows ClassicAPI's `combat/SwingRange.cpp`.

use benilla_ui::script::live::{ask, LiveQuery};
use benilla_ui::script::{pfui_host, ScriptValue};
use mlua::{Lua, Value};

/// The host's evaluation of swing type `.0` (0 main hand, 1 off hand, 2 ranged) against the
/// current target now: `None` where none is possible (no target, an unattackable one, no weapon
/// for the type).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SwingRangeQuery(pub u8);

impl LiveQuery for SwingRangeQuery {
    type Answer = Option<bool>;
}

fn evaluate(lua: &Lua, swing_type: usize) -> Option<bool> {
    ask(lua, &SwingRangeQuery(swing_type as u8)).flatten()
}

/// Each enabled type's last answer, the change watch's state, and whether its range check is on.
#[derive(Default)]
struct Ranges {
    last: [Option<bool>; 3],
    enabled: [bool; 3],
}

/// The swing type as `ToNumber` truncates it; a value that is no number (a numeric string is one)
/// raises `usage`. `None` outside 0..=2.
fn index(swing_type: &Value, usage: &str) -> mlua::Result<Option<usize>> {
    let n = match swing_type {
        Value::Integer(n) => *n as f64,
        Value::Number(n) => *n,
        Value::String(s) => s
            .to_str()
            .ok()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .ok_or_else(|| mlua::Error::runtime(usage))?,
        _ => return Err(mlua::Error::runtime(usage)),
    };
    let n = n as i32;
    Ok((0..3).contains(&n).then_some(n as usize))
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(Ranges::default());
    let api = lua.create_table()?;
    api.set(
        "EnableRangeCheck",
        lua.create_function(|lua, (swing_type, enable): (Value, Value)| {
            let i = index(
                &swing_type,
                "Usage: C_SwingTimer.EnableRangeCheck(swingType, enable)",
            )?;
            let Some(i) = i else { return Ok(()) };
            let enable = !matches!(enable, Value::Nil | Value::Boolean(false));
            // The watch is seeded at the call, without an event: callers read the state right
            // after enabling.
            let seed = if enable { evaluate(lua, i) } else { None };
            if let Some(mut ranges) = lua.app_data_mut::<Ranges>() {
                ranges.enabled[i] = enable;
                ranges.last[i] = seed;
            }
            Ok(())
        })?,
    )?;
    api.set(
        "IsTargetWithinSwingRange",
        lua.create_function(|lua, swing_type: Value| {
            let i = index(
                &swing_type,
                "Usage: C_SwingTimer.IsTargetWithinSwingRange(swingType)",
            )?;
            Ok(i.and_then(|i| evaluate(lua, i)))
        })?,
    )?;
    lua.globals().set("C_SwingTimer", api)
}

/// The world tick's watch: each enabled type evaluated by `evaluate`; one whose answer changed
/// fires `PLAYER_SWING_RANGE_UPDATE(swingType, isInRange, checksRange)`.
pub fn watch(lua: &Lua, evaluate: impl Fn(usize) -> Option<bool>) {
    let enabled = match lua.app_data_ref::<Ranges>() {
        Some(ranges) => ranges.enabled,
        None => return,
    };
    let now: [Option<bool>; 3] = std::array::from_fn(|i| enabled[i].then(|| evaluate(i)).flatten());
    let changed: Vec<(usize, Option<bool>)> = {
        let Some(mut ranges) = lua.app_data_mut::<Ranges>() else {
            return;
        };
        let changed = (0..3)
            .filter(|&i| enabled[i] && ranges.last[i] != now[i])
            .map(|i| (i, now[i]))
            .collect();
        for &(i, answer) in &changed {
            ranges.last[i] = answer;
        }
        changed
    };
    let flag = |on: bool| {
        if on {
            ScriptValue::Int(1)
        } else {
            ScriptValue::Nil
        }
    };
    for (swing_type, answer) in changed {
        pfui_host::fire_pfui_event(
            lua,
            "PLAYER_SWING_RANGE_UPDATE",
            vec![
                ScriptValue::Int(swing_type as i64),
                flag(answer == Some(true)),
                flag(answer.is_some()),
            ],
        );
    }
}
