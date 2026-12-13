//! `C_DateAndTime` and `GetServerTime`. The realm's wall clock read as UTC is what ClassicAPI
//! builds from the broadcast game time (`EpochFromGameTime`): the minute's start, plus the whole
//! seconds since the client saw that minute begin, at most 59; nothing before the realm gave a
//! time. The instant (`CurrentEpoch`) is the server's own clock as `CMSG_QUERY_TIME` answered it,
//! else that realm clock. Calendar times are 3.80.2's WowTime: monthDay, month and weekday stored
//! 0-based, the year less 2000, a negative field unset; dates move in the system's zone.
//!
//! Follows ClassicAPI's `time/DateAndTime.cpp`, `time/Server.cpp`.

use benilla_ui::civil;
use mlua::{Lua, MultiValue, Table, Value, Variadic};

/// The minute the host fed last and the client time it was first seen at, and the server's
/// synced clock.
#[derive(Default)]
struct Clock {
    minute: Option<f64>,
    anchor: f64,
    now: f64,
    synced: Option<f64>,
}

impl Clock {
    /// `RealmClockEpoch`: the broadcast minute plus the seconds since it began, at most 59.
    fn realm(&self) -> Option<i64> {
        let minute = self.minute?;
        let seconds = (self.now - self.anchor).max(0.0).floor().min(59.0);
        Some((minute + seconds) as i64).filter(|e| *e > 0)
    }

    /// `CurrentEpoch`: the synced server clock, else the realm clock.
    fn instant(&self) -> Option<i64> {
        self.synced
            .map(|s| s.floor() as i64)
            .filter(|e| *e > 0)
            .or_else(|| self.realm())
    }
}

const SECONDS_PER_DAY: i64 = 86_400;
const MINUTES_PER_DAY: i32 = 1_440;
const USAGE_ADJUST_DAYS: &str = "Usage: local newDate = C_DateAndTime.AdjustTimeByDays(date, days)";
const USAGE_ADJUST_MINUTES: &str =
    "Usage: local newDate = C_DateAndTime.AdjustTimeByMinutes(date, minutes)";
const USAGE_COMPARE: &str =
    "Usage: local comparison = C_DateAndTime.CompareCalendarTime(lhsCalendarTime, rhsCalendarTime)";
const USAGE_FROM_EPOCH: &str = "Usage: local date = C_DateAndTime.GetCalendarTimeFromEpoch(epoch)";

/// 3.80.2's WowTime: monthDay, month and weekday 0-based, year - 2000, a negative field unset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct WowTime {
    minute: i32,
    hour: i32,
    weekday: i32,
    month_day: i32,
    month: i32,
    year: i32,
}

/// 5.0's `luaL_argerror` from a C function: no position.
fn arg_error(n: usize, function: &str, message: &str) -> mlua::Error {
    mlua::Error::runtime(format!("bad argument #{n} to `{function}' ({message})"))
}

/// cvttsd2si into 32 bits: out of range is `i32::MIN`.
fn trunc_int(v: f64) -> i32 {
    if v > -2_147_483_649.0 && v < 2_147_483_648.0 {
        v as i32
    } else {
        i32::MIN
    }
}

fn number(lua: &Lua, v: &Value) -> Option<f64> {
    match v {
        Value::Integer(i) => Some(*i as f64),
        Value::Number(n) => Some(*n),
        Value::String(_) => lua.coerce_number(v.clone()).ok().flatten(),
        _ => None,
    }
}

#[derive(Clone, Copy)]
enum Kind {
    /// 0..4294967295, stored as v - 1.
    Index,
    /// 0..4294967295.
    Uint,
    /// int32.
    Int,
}

/// `ReadField`: `table[field]`, read at stack slot `slot`; `None` for a missing optional one.
#[allow(clippy::too_many_arguments)]
fn read_field(
    lua: &Lua,
    table: &Table,
    field: &str,
    kind: Kind,
    required: bool,
    slot: usize,
    function: &str,
    usage: &str,
) -> mlua::Result<Option<i32>> {
    let v: Value = table.get(field)?;
    if v.is_nil() {
        if !required {
            return Ok(None);
        }
        return Err(arg_error(
            slot,
            function,
            &format!("Current Field: [{field}], {usage}"),
        ));
    }
    let (lo, hi, range) = match kind {
        Kind::Int => (
            -2_147_483_648.0,
            2_147_483_647.0,
            "-2147483648 to 2147483647",
        ),
        _ => (0.0, 4_294_967_295.0, "0 to 4294967295"),
    };
    let n = number(lua, &v).unwrap_or(-1e300);
    if !(n >= lo && n <= hi) {
        return Err(arg_error(
            slot,
            function,
            &format!("Current Field: [{field}], outside of expected range {range} - {usage}"),
        ));
    }
    Ok(Some(match kind {
        Kind::Index => trunc_int(n - 1.0),
        _ => trunc_int(n),
    }))
}

/// `ReadCalendarTime` of argument `n`; its fields are read at the slot past the arguments.
fn read_calendar_time(
    lua: &Lua,
    args: &[Value],
    n: usize,
    function: &str,
    usage: &str,
) -> mlua::Result<WowTime> {
    let Some(Value::Table(table)) = args.get(n - 1) else {
        return Err(arg_error(n, function, usage));
    };
    let slot = args.len() + 1;
    let field =
        |name, kind, required| read_field(lua, table, name, kind, required, slot, function, usage);
    field("day", Kind::Uint, false)?;
    let month_day = field("monthDay", Kind::Index, true)?.unwrap_or_default();
    let month = field("month", Kind::Index, true)?.unwrap_or_default();
    let weekday = field("weekday", Kind::Index, true)?.unwrap_or_default();
    let year = field("year", Kind::Int, true)?.unwrap_or_default();
    let hour = field("hour", Kind::Int, true)?.unwrap_or_default();
    let minute = field("minute", Kind::Int, true)?.unwrap_or_default();
    Ok(WowTime {
        minute,
        hour,
        weekday,
        month_day,
        month,
        year: year.wrapping_sub(2000),
    })
}

/// The days / minutes argument: a required int32, truncated.
fn read_int_arg(
    lua: &Lua,
    args: &[Value],
    n: usize,
    function: &str,
    usage: &str,
) -> mlua::Result<i32> {
    let v = args.get(n - 1).cloned().unwrap_or(Value::Nil);
    if v.is_nil() {
        return Err(arg_error(n, function, usage));
    }
    let x = number(lua, &v).unwrap_or(-1e300);
    if !(-2_147_483_648.0..=2_147_483_647.0).contains(&x) {
        return Err(arg_error(
            n,
            function,
            &format!("outside of expected range -2147483648 to 2147483647 - {usage}"),
        ));
    }
    Ok(x as i32)
}

fn push_calendar_time(lua: &Lua, t: WowTime) -> mlua::Result<Table> {
    let out = lua.create_table()?;
    out.set("day", 0)?;
    out.set("monthDay", t.month_day.wrapping_add(1))?;
    out.set("month", t.month.wrapping_add(1))?;
    out.set("weekday", t.weekday.wrapping_add(1))?;
    out.set("year", t.year.wrapping_add(2000))?;
    out.set("hour", t.hour)?;
    out.set("minute", t.minute)?;
    Ok(out)
}

/// Days since 1970 of a proleptic Gregorian date (month 1-12; a day past its month rolls on).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// The system zone's offset east of UTC at `secs`, in seconds; none outside the zone's range.
fn east_at(secs: i64) -> i64 {
    if !(0..=i64::from(i32::MAX)).contains(&secs) {
        return 0;
    }
    let (c, _) = civil::local(secs);
    let local = days_from_civil(c.year, i64::from(c.month), i64::from(c.day)) * SECONDS_PER_DAY
        + i64::from(c.hour) * 3600
        + i64::from(c.min) * 60
        + i64::from(c.sec);
    local - secs
}

/// `_mktime64` of a local date's midnight, the zone (and its daylight time) found by the date.
fn local_midnight(year: i64, month0: i64, month_day: i64) -> i64 {
    let year = year + month0.div_euclid(12);
    let month = month0.rem_euclid(12) + 1;
    let as_utc = days_from_civil(year, month, month_day) * SECONDS_PER_DAY;
    let guess = as_utc - east_at(as_utc);
    as_utc - east_at(guess)
}

/// `localtime` of an epoch second: UTC moved by the zone's offset then.
fn local_civil(secs: i64) -> civil::Civil {
    civil::from_unix(secs + east_at(secs))
}

/// FUN_142A78440, local-time path: the date moves, hour and minute stay.
fn adjust_days(t: &mut WowTime, days: i32) {
    if t.year < 0 || t.month < 0 || t.month_day < 0 {
        return;
    }
    let midnight = local_midnight(
        2000 + i64::from(t.year),
        i64::from(t.month),
        i64::from(t.month_day) + 1,
    );
    let when = midnight + i64::from(days) * SECONDS_PER_DAY + 3600;
    let out = local_civil(when);
    t.month = out.month as i32 - 1;
    t.year = (out.year - 2000) as i32;
    t.month_day = out.day as i32 - 1;
    t.weekday = out.weekday as i32;
}

/// FUN_142A786E0.
fn adjust_minutes(t: &mut WowTime, minutes: i32) {
    let mut total = if t.hour < 0 || t.minute < 0 {
        0
    } else {
        ((t.hour as u32).wrapping_mul(60) as i32).wrapping_add(t.minute)
    };
    total = total.wrapping_add(minutes);
    let days = total / MINUTES_PER_DAY;
    if days != 0 {
        total %= MINUTES_PER_DAY;
        adjust_days(t, days);
    }
    if total < 0 {
        adjust_days(t, -1);
        total += MINUTES_PER_DAY;
    }
    t.hour = total / 60;
    t.minute = total % 60;
}

/// FUN_142A78780: 1 when `lhs` is earlier, -1 when later, 0 otherwise; a field unset on either
/// side is skipped.
fn compare(lhs: &WowTime, rhs: &WowTime) -> i32 {
    let l = [
        lhs.year,
        lhs.month,
        lhs.month_day,
        lhs.weekday,
        lhs.hour,
        lhs.minute,
    ];
    let r = [
        rhs.year,
        rhs.month,
        rhs.month_day,
        rhs.weekday,
        rhs.hour,
        rhs.minute,
    ];
    for (a, b) in l.iter().zip(r.iter()) {
        if *a < 0 || *b < 0 {
            continue;
        }
        if a < b {
            return 1;
        }
        if b < a {
            return -1;
        }
    }
    0
}

/// FUN_140331430 on whole seconds already shifted to the wanted zone.
fn from_seconds(seconds: i64) -> WowTime {
    let c = civil::from_unix(seconds);
    WowTime {
        minute: c.min as i32,
        hour: c.hour as i32,
        weekday: c.weekday as i32,
        month_day: c.day as i32 - 1,
        month: c.month as i32 - 1,
        year: (c.year - 2000) as i32,
    }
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
    api.set(
        "AdjustTimeByDays",
        lua.create_function(|lua, args: Variadic<Value>| {
            let f = "AdjustTimeByDays";
            let mut t = read_calendar_time(lua, &args, 1, f, USAGE_ADJUST_DAYS)?;
            let days = read_int_arg(lua, &args, 2, f, USAGE_ADJUST_DAYS)?;
            adjust_days(&mut t, days);
            push_calendar_time(lua, t)
        })?,
    )?;
    api.set(
        "AdjustTimeByMinutes",
        lua.create_function(|lua, args: Variadic<Value>| {
            let f = "AdjustTimeByMinutes";
            let mut t = read_calendar_time(lua, &args, 1, f, USAGE_ADJUST_MINUTES)?;
            let minutes = read_int_arg(lua, &args, 2, f, USAGE_ADJUST_MINUTES)?;
            adjust_minutes(&mut t, minutes);
            push_calendar_time(lua, t)
        })?,
    )?;
    api.set(
        "CompareCalendarTime",
        lua.create_function(|lua, args: Variadic<Value>| {
            let f = "CompareCalendarTime";
            let lhs = read_calendar_time(lua, &args, 1, f, USAGE_COMPARE)?;
            let rhs = read_calendar_time(lua, &args, 2, f, USAGE_COMPARE)?;
            Ok(compare(&lhs, &rhs))
        })?,
    )?;
    // Microseconds (0..2^53-1), shown at the PC's current offset from UTC.
    api.set(
        "GetCalendarTimeFromEpoch",
        lua.create_function(|lua, args: Variadic<Value>| {
            let f = "GetCalendarTimeFromEpoch";
            let v = args.first().cloned().unwrap_or(Value::Nil);
            if v.is_nil() {
                return Err(arg_error(1, f, USAGE_FROM_EPOCH));
            }
            let micro = number(lua, &v).unwrap_or(-1.0);
            if !(0.0..=9_007_199_254_740_991.0).contains(&micro) {
                return Err(arg_error(1, f, USAGE_FROM_EPOCH));
            }
            let seconds = micro as u64 / 1_000_000;
            let offset = east_at(civil::unix_seconds());
            push_calendar_time(lua, from_seconds(seconds as i64 + offset))
        })?,
    )?;
    // The realm's clock, not the instant: its hour and minute agree with GetGameTime().
    api.set(
        "GetCurrentCalendarTime",
        lua.create_function(|lua, ()| {
            let realm = lua.app_data_ref::<Clock>().and_then(|c| c.realm());
            match realm {
                Some(epoch) => Ok(Some(push_calendar_time(lua, from_seconds(epoch))?)),
                None => Ok(None),
            }
        })?,
    )?;
    // The last second of the UTC day minus now, so 0 in the day's last second.
    api.set(
        "GetSecondsUntilDailyReset",
        lua.create_function(|lua, ()| {
            let instant = lua.app_data_ref::<Clock>().and_then(|c| c.instant());
            Ok(instant.map(|e| SECONDS_PER_DAY - 1 - e.rem_euclid(SECONDS_PER_DAY)))
        })?,
    )?;
    lua.globals().set("C_DateAndTime", api)?;
    // `GetServerTime()`: the instant as a Unix epoch, nothing before login. A Turtle FrameXML
    // that defines its own replaces it; `ClassicAPI.GetServerTime` keeps this one.
    lua.globals().set(
        "GetServerTime",
        lua.create_function(|lua, ()| Ok(lua.app_data_ref::<Clock>().and_then(|c| c.instant())))?,
    )
}

/// The host feeds the server's clock as `CMSG_QUERY_TIME` synced it (Unix seconds), none before
/// the first answer.
pub fn set_synced(lua: &Lua, synced: Option<f64>) {
    if let Some(mut clock) = lua.app_data_mut::<Clock>() {
        clock.synced = synced.filter(|s| s.is_finite());
    }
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
