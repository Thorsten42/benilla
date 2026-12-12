//! ClassicAPI's monitor list, `GetMonitorCount()`, `GetMonitorName(index)` and
//! `GetMonitorAspectRatio([index])`: slot 0 is a copy of the primary monitor (the last one
//! flagged primary, an empty record when none is), slots 1 on are the monitors in the platform's
//! order, so Lua index 1 is the primary. A record's size is the monitor's desktop rectangle. Slot
//! 0 has no name, nor has a monitor called "Generic PnP Monitor"; equal names get " [n]"
//! suffixes from a pairwise loop that appends again for a third equal name ("A [2] [1]"), kept as
//! the DLL runs it. The list is built at each call from the host's monitors
//! ([`MonitorsQuery`]); with no host it holds none, so it is slot 0 alone.
//!
//! Follows ClassicAPI's `screen/Monitor.cpp`.
// Deviation: a monitor's name is what the windowing system calls it (a connector such as "eDP-1"
// on Linux), where the DLL reads Windows' device string; the size is the monitor's physical
// pixels, which a DPI-aware Windows process also gets.

use mlua::{Lua, MultiValue, Value};

use crate::script::live::{ask, LiveQuery};

/// The record's name field holds 255 bytes.
const RAW_NAME_CAP: usize = 0xff;
/// `GetMonitorName` copies 127 bytes.
const LUA_NAME_CAP: usize = 0x7f;

/// One monitor as the host lists it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MonitorRecord {
    pub width: u32,
    pub height: u32,
    pub primary: bool,
    pub name: String,
}

/// The host's monitors at the call, in the platform's order.
pub struct MonitorsQuery;

impl LiveQuery for MonitorsQuery {
    type Answer = Vec<MonitorRecord>;
}

/// The built list: the records with the primary's copy in slot 0, and each slot's shown name
/// (empty for none).
struct List {
    records: Vec<MonitorRecord>,
    names: Vec<String>,
}

fn cut(name: &str, cap: usize) -> &[u8] {
    &name.as_bytes()[..name.len().min(cap)]
}

fn build(monitors: Vec<MonitorRecord>) -> List {
    let mut records = Vec::with_capacity(monitors.len() + 1);
    records.push(MonitorRecord::default());
    records.extend(monitors.into_iter().map(|mut m| {
        m.name = String::from_utf8_lossy(cut(&m.name, RAW_NAME_CAP)).into_owned();
        m
    }));
    let count = records.len();
    let mut names = vec![String::new(); count];
    for i in 1..count {
        if records[i].name != "Generic PnP Monitor" {
            names[i] = records[i].name.clone();
        }
        if records[i].primary {
            records[0] = records[i].clone();
        }
    }
    // The suffix pass as the DLL runs it: each slot against every later one with its raw name.
    for first in 0..count {
        let mut n = 0;
        for other in first + 1..count {
            if names[first].is_empty() || records[first].name != records[other].name {
                continue;
            }
            if n == 0 {
                n = 1;
                names[first].push_str(" [1]");
            }
            n += 1;
            names[other].push_str(&format!(" [{n}]"));
        }
    }
    List { records, names }
}

fn list(lua: &Lua) -> List {
    build(ask(lua, &MonitorsQuery).unwrap_or_default())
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

/// The record index for a Lua index, `(int)value - 1` as an unsigned slot, so 0 and negatives
/// fall outside; `fallback` without a number.
fn index_arg(value: &Value, fallback: usize) -> usize {
    match number(value) {
        Some(v) => ((v as i64 as i32).wrapping_sub(1)) as u32 as usize,
        None => fallback,
    }
}

pub fn count(lua: &Lua) -> usize {
    list(lua).records.len()
}

/// Nothing without a number; else the name (or nil) and the slot's primary flag.
pub fn name(lua: &Lua, index: Value) -> mlua::Result<MultiValue> {
    if number(&index).is_none() {
        return Ok(MultiValue::new());
    }
    let index = index_arg(&index, 0);
    let list = list(lua);
    let name = match list.names.get(index).filter(|n| !n.is_empty()) {
        Some(n) => Value::String(lua.create_string(cut(n, LUA_NAME_CAP))?),
        None => Value::Nil,
    };
    let primary = list.records.get(index).is_some_and(|r| r.primary);
    Ok(MultiValue::from_vec(vec![name, Value::Boolean(primary)]))
}

/// Width over height, each cut to 16 bits; 1.0 when the height is 0 or the index is outside the
/// list. Without a number, the primary's copy.
pub fn aspect_ratio(lua: &Lua, index: Value) -> f64 {
    let index = index_arg(&index, 0);
    let list = list(lua);
    let record = list.records.get(index).cloned().unwrap_or_default();
    let height = record.height as u16;
    if height == 0 {
        return 1.0;
    }
    f64::from(f32::from(record.width as u16) / f32::from(height))
}

#[cfg(test)]
mod tests {
    use super::{build, MonitorRecord};

    fn monitor(name: &str, primary: bool) -> MonitorRecord {
        MonitorRecord {
            width: 2560,
            height: 1440,
            primary,
            name: name.into(),
        }
    }

    #[test]
    fn slot_zero_copies_the_primary_and_equal_names_take_the_dlls_suffixes() {
        let list = build(vec![
            monitor("A", false),
            monitor("A", true),
            monitor("Generic PnP Monitor", false),
            monitor("A", false),
        ]);
        assert_eq!(list.records.len(), 5);
        assert_eq!(list.records[0], monitor("A", true));
        assert_eq!(list.names, ["", "A [1]", "A [2] [1]", "", "A [3] [2]"]);
        let none = build(vec![monitor("B", false)]);
        assert_eq!(none.records[0], MonitorRecord::default());
    }
}
