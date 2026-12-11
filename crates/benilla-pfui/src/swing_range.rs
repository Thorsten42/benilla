//! `C_SwingTimer`: whether the current target is in range for each `Enum.PlayerSwingType`, as the
//! client measures it each frame ([`set`]), and `PLAYER_SWING_RANGE_UPDATE` when an enabled
//! type's answer changes.
//!
//! Follows ClassicAPI's `combat/SwingRange.cpp`.

use benilla_ui::script::{pfui_host, ScriptValue};
use mlua::{Lua, Value};

/// Each swing type's answer, `None` where none is possible (no target, an unattackable one, no
/// weapon for the type), and whether its range check is on.
#[derive(Default)]
struct Ranges {
    now: [Option<bool>; 3],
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
            if let (Some(i), Some(mut ranges)) = (i, lua.app_data_mut::<Ranges>()) {
                ranges.enabled[i] = !matches!(enable, Value::Nil | Value::Boolean(false));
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
            // Deviation: the answer is this frame's evaluation, not one made at the call, so a
            // target changed earlier in the same frame reads the old target's range.
            Ok(i.and_then(|i| lua.app_data_ref::<Ranges>().and_then(|r| r.now[i])))
        })?,
    )?;
    lua.globals().set("C_SwingTimer", api)
}

/// This frame's answers; an enabled type whose answer changed fires
/// `PLAYER_SWING_RANGE_UPDATE(swingType, isInRange, checksRange)`.
pub fn set(lua: &Lua, now: [Option<bool>; 3]) {
    let changed: Vec<(usize, Option<bool>)> = {
        let Some(mut ranges) = lua.app_data_mut::<Ranges>() else {
            return;
        };
        let changed = (0..3)
            .filter(|&i| ranges.enabled[i] && ranges.now[i] != now[i])
            .map(|i| (i, now[i]))
            .collect();
        ranges.now = now;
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
