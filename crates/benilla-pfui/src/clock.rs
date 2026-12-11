//! `C_DateAndTime.GetServerTimeLocal`: the realm's wall clock read as UTC, as ClassicAPI builds it
//! from the broadcast game time (`EpochFromGameTime`): the minute's start, plus the whole seconds
//! since the client saw that minute begin, at most 59; nothing before the realm gave a time.
//!
//! Follows ClassicAPI's `time/DateAndTime.cpp`, `time/Server.cpp`.

use mlua::{Lua, MultiValue, Value};

/// The minute the host fed last and the client time it was first seen at.
#[derive(Default)]
struct Clock {
    minute: Option<f64>,
    anchor: f64,
    now: f64,
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(Clock::default());
    let api = lua.create_table()?;
    api.set(
        "GetServerTimeLocal",
        lua.create_function(|lua, ()| {
            let Some(clock) = lua.app_data_ref::<Clock>() else {
                return Ok(MultiValue::new());
            };
            let Some(minute) = clock.minute else {
                return Ok(MultiValue::new());
            };
            let seconds = (clock.now - clock.anchor).max(0.0).floor().min(59.0);
            Ok(MultiValue::from_iter([Value::Number(minute + seconds)]))
        })?,
    )?;
    lua.globals().set("C_DateAndTime", api)
}

/// The host feeds the realm's calendar minute ([`epoch`]) and the client's clock in seconds; a
/// minute that differs from the last one re-anchors the seconds, as `EpochFromGameTime` does.
pub fn update(lua: &Lua, epoch: Option<f64>, now: f64) -> mlua::Result<()> {
    if epoch.is_some_and(|n| !n.is_finite()) {
        return Err(mlua::Error::runtime("invalid server calendar time"));
    }
    let Some(mut clock) = lua.app_data_mut::<Clock>() else {
        return Ok(());
    };
    let minute = epoch.map(f64::floor);
    if minute != clock.minute {
        clock.minute = minute;
        clock.anchor = now;
    }
    clock.now = now;
    Ok(())
}

/// Convert the packet's zero-based 31-day serial to its actual Gregorian calendar date. Advance
/// elapsed game minutes from this anchor, rather than interpreting a synthetic February 31.
pub fn epoch(day_serial: u32, minute: u32) -> Option<f64> {
    if minute >= 1440 {
        return None;
    }
    let year = 2000 + i64::from(day_serial / 372);
    let month = i64::from(day_serial % 372 / 31) + 1;
    let day = i64::from(day_serial % 31) + 1;
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if month > 12 || day > days[(month - 1) as usize] {
        return None;
    }
    let adjusted_year = year - i64::from(month <= 2);
    let era = adjusted_year.div_euclid(400);
    let yoe = adjusted_year - era * 400;
    let shifted_month = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * shifted_month + 2) / 5 + day - 1;
    let serial = era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468;
    Some((serial * 86400 + i64::from(minute) * 60) as f64)
}
