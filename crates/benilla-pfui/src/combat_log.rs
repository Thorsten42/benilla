//! The combat log a ClassicAPI client gives addons: `COMBAT_LOG_EVENT_UNFILTERED` for every combat
//! event the client sees ([`record`]), `COMBAT_LOG_EVENT` for those its filters pass, the event's
//! values while a handler runs (`CombatLogGetCurrentEventInfo`), and the kept entries.
//!
//! Follows ClassicAPI's `combatlog/History.cpp` and `Entry.cpp`'s `Push` and `Send`.

#[path = "death_recap.rs"]
mod death_recap;

use benilla_ui::script::pfui_host::{self, frame_extras::flag_arg as loose_flag};
use benilla_ui::script::ScriptValue;
use mlua::{Lua, MultiValue, Value};
use std::collections::VecDeque;

/// `COMBATLOG_OBJECT_NONE`: the flags of an event's missing source or target.
pub const NONE: u32 = 0x8000_0000;
pub const AFFILIATION_MINE: u32 = 0x1;
pub const AFFILIATION_PARTY: u32 = 0x2;
pub const AFFILIATION_RAID: u32 = 0x4;
pub const AFFILIATION_OUTSIDER: u32 = 0x8;
pub const REACTION_FRIENDLY: u32 = 0x10;
pub const REACTION_NEUTRAL: u32 = 0x20;
pub const REACTION_HOSTILE: u32 = 0x40;
pub const CONTROL_PLAYER: u32 = 0x100;
pub const CONTROL_NPC: u32 = 0x200;
pub const TYPE_PLAYER: u32 = 0x400;
pub const TYPE_NPC: u32 = 0x800;
pub const TYPE_PET: u32 = 0x1000;
pub const TYPE_GUARDIAN: u32 = 0x2000;
pub const TYPE_OBJECT: u32 = 0x4000;
pub const TARGET: u32 = 0x1_0000;
pub const FOCUS: u32 = 0x2_0000;
/// `SPECIAL_MASK` (`combatlog/History.cpp`): the target, focus, main tank and main assist bits, the
/// raid marks' and [`NONE`].
const SPECIAL: u32 = 0xFFFF_0000;
const GROUPS: [u32; 4] = [0xF, 0xF0, 0x300, 0xFC00];

/// A source or target as the log names it.
#[derive(Clone, Debug, PartialEq)]
pub struct Unit {
    pub guid: u64,
    /// `None` reads as `UNKNOWNOBJECT`.
    pub name: Option<String>,
    pub flags: u32,
    pub raid_flags: u32,
    /// The guid the unit answers to when that is another's (`Controller`, `combatlog/Entry.cpp`),
    /// with its name: the one the damage meter credits.
    pub controller: Option<(u64, Option<String>)>,
}

/// One combat event: its subevent, its two ends, the spell it names and the values after the
/// eleven common ones (the prefix's, then the suffix's).
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub subevent: &'static str,
    pub source: Option<Unit>,
    pub dest: Option<Unit>,
    pub spell: Option<(u32, Option<String>)>,
    pub values: Vec<ScriptValue>,
    /// The target's health when the event was logged, before a hit lands, and its maximum: the
    /// death recap's `currentHP` and `GetRecapMaxHealth`. `None` for a target with no health in
    /// view.
    pub dest_health: Option<(u32, u32)>,
}

struct Entry {
    at: f64,
    event: Event,
    args: Vec<ScriptValue>,
}

enum Who {
    Mask(u32),
    /// 0 for a string that names none, which no unit has.
    Guid(u64),
}

enum Spell {
    Id(u32),
    Name(String),
}

struct Filter {
    events: Option<Vec<String>>,
    source: Option<Who>,
    dest: Option<Who>,
    spell: Option<Spell>,
}

#[derive(Default)]
struct Log {
    entries: VecDeque<Entry>,
    filters: Vec<Filter>,
    /// The selected entry, an index into `entries`.
    current: Option<usize>,
    /// The events whose handlers run now, innermost last.
    dispatching: Vec<Vec<ScriptValue>>,
    recaps: death_recap::Recaps,
}

/// ClassicAPI's CVar for how long the log keeps its entries, in seconds.
const RETENTION_CVAR: &str = "combatLogRetentionTime";

/// The window in seconds, as `History.cpp`'s `Record` takes it: the CVar's integer, clamped to
/// 0 and to the largest that still fits in milliseconds.
fn retention(lua: &Lua) -> f64 {
    f64::from(retention_cvar(lua).clamp(0, i32::MAX / 1000))
}

/// The CVar as `CVar::Factory::GetInt` reads it: `atoi` of its text (leading blanks, a sign, then
/// digits; 0 when there are none).
fn retention_cvar(lua: &Lua) -> i32 {
    let text = benilla_ui::script::cvar_text(lua, RETENTION_CVAR).unwrap_or_default();
    let text = text.trim_start();
    let (negative, digits) = match text.as_bytes().first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    let value = digits
        .bytes()
        .take_while(u8::is_ascii_digit)
        .fold(0i64, |n, d| {
            (n * 10 + i64::from(d - b'0')).min(i64::from(i32::MAX) + 1)
        });
    let value = if negative { -value } else { value };
    value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// Whether `flags` match `mask` (`CombatLog_Object_IsA`, `FlagsMatch`): one special bit they
/// share, a missing unit's [`NONE`] among them, else one bit of each of the four groups.
pub fn object_is_a(flags: u32, mask: u32) -> bool {
    complete(flags & mask)
}

/// Whether a mask names enough to match anything: a special bit, or one bit of each group.
fn complete(mask: u32) -> bool {
    mask & SPECIAL != 0 || GROUPS.iter().all(|group| mask & group != 0)
}

fn guid_text(guid: u64) -> String {
    format!("0x{guid:016X}")
}

/// `StringToGuid`: an optional `0x`, then up to 16 hex digits, to the first other character.
fn guid_of(text: &str) -> u64 {
    let digits = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .unwrap_or(text);
    digits
        .chars()
        .map_while(|c| c.to_digit(16))
        .take(16)
        .fold(0, |guid, digit| (guid << 4) | u64::from(digit))
}

impl Who {
    fn matches(&self, unit: Option<&Unit>) -> bool {
        match self {
            Who::Mask(mask) => object_is_a(unit.map_or(NONE, |u| u.flags), *mask),
            Who::Guid(guid) => *guid != 0 && unit.is_some_and(|u| u.guid == *guid),
        }
    }
}

impl Filter {
    fn matches(&self, event: &Event) -> bool {
        self.events.as_ref().is_none_or(|names| {
            names
                .iter()
                .any(|name| name.eq_ignore_ascii_case(event.subevent))
        }) && self
            .source
            .as_ref()
            .is_none_or(|w| w.matches(event.source.as_ref()))
            && self
                .dest
                .as_ref()
                .is_none_or(|w| w.matches(event.dest.as_ref()))
            && self.spell.as_ref().is_none_or(|s| match (s, &event.spell) {
                (Spell::Id(id), Some((spell, _))) => id == spell,
                (Spell::Name(name), Some((_, Some(spell)))) => spell.eq_ignore_ascii_case(name),
                _ => false,
            })
    }
}

impl Log {
    fn passes(&self, event: &Event) -> bool {
        self.filters.is_empty() || self.filters.iter().any(|f| f.matches(event))
    }

    /// The indices of the entries a call counts, oldest first.
    fn counted(&self, ignore_filter: bool) -> Vec<usize> {
        (0..self.entries.len())
            .filter(|&i| ignore_filter || self.passes(&self.entries[i].event))
            .collect()
    }
}

/// `Push`: the event's values. A missing end is the empty guid with no name, and [`NONE`] for both
/// its flags.
fn args_of(timestamp: f64, event: &Event) -> Vec<ScriptValue> {
    let end = |unit: Option<&Unit>| -> [ScriptValue; 4] {
        match unit {
            Some(u) => [
                ScriptValue::Str(guid_text(u.guid)),
                u.name.clone().map_or(ScriptValue::Nil, ScriptValue::Str),
                ScriptValue::Int(i64::from(u.flags)),
                ScriptValue::Int(i64::from(u.raid_flags)),
            ],
            None => [
                ScriptValue::Str(guid_text(0)),
                ScriptValue::Nil,
                ScriptValue::Int(i64::from(NONE)),
                ScriptValue::Int(i64::from(NONE)),
            ],
        }
    };
    let mut args = vec![
        ScriptValue::Number(timestamp),
        ScriptValue::Str(event.subevent.to_string()),
        ScriptValue::Bool(event.source.is_none()),
    ];
    args.extend(end(event.source.as_ref()));
    args.extend(end(event.dest.as_ref()));
    args.extend(event.values.iter().cloned());
    args
}

fn now(lua: &Lua) -> f64 {
    lua.globals()
        .get::<mlua::Function>("GetTime")
        .and_then(|f| f.call::<f64>(()))
        .unwrap_or(0.0)
}

fn unix_time() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| (d.as_millis() as f64) / 1000.0)
}

/// Keep `event` and raise `COMBAT_LOG_EVENT` with its values when the filters pass it, then
/// `COMBAT_LOG_EVENT_UNFILTERED` (`Send`).
pub fn record(lua: &Lua, mut event: Event) {
    let names: Vec<(u64, Option<String>)> = [&event.source, &event.dest]
        .into_iter()
        .flatten()
        .map(|u| (u.guid, u.name.clone()))
        .collect();
    // `SetName`: a unit nothing names is logged under `UNKNOWNOBJECT`.
    for end in [&mut event.source, &mut event.dest].into_iter().flatten() {
        if end.name.is_none() {
            end.name = Some(pfui_host::units::unknown_name(lua));
        }
    }
    // A death's suffix: its recap ID (the player's, made from the log before this entry is kept;
    // -1 for any other) and unconsciousOnDeath, which 1.12 never has.
    if matches!(event.subevent, "UNIT_DIED" | "UNIT_DESTROYED") {
        let max_health = event.dest_health.map_or(0, |(_, max)| max);
        let recap = death_recap::on_death(lua, event.dest.as_ref().map(|d| d.guid), max_health);
        event
            .values
            .extend([ScriptValue::Int(recap), ScriptValue::Int(0)]);
    }
    // The Classic combat log file's copy, while its writer holds the file open.
    let fed = lua
        .app_data_mut::<crate::combat_file::Feed>()
        .is_some_and(|mut feed| {
            if feed.open {
                feed.events.push((
                    std::time::SystemTime::now(),
                    crate::combat_file::Fed::Event(event.clone()),
                ));
            }
            feed.open
        });
    let at = now(lua);
    let args = args_of(unix_time(), &event);
    // The damage meter's copy, while it is on.
    let meter = crate::damage_meter::enabled(lua).then(|| event.clone());
    let ends = |u: &Option<Unit>| u.as_ref().map(|u| (u.guid, u.flags));
    let (subevent, source, dest) = (event.subevent, ends(&event.source), ends(&event.dest));
    let window = retention(lua);
    let passes = {
        let Some(mut log) = lua.app_data_mut::<Log>() else {
            return;
        };
        // One entry goes per new entry, and only when it is as old as the window or older, as
        // `History.cpp`'s `Record`: a window made shorter empties the log over the next entries.
        if log.entries.front().is_some_and(|e| at - e.at >= window) {
            log.entries.pop_front();
            // The selection keeps its entry; when its own goes, it moves to the next one, which
            // takes the front, and is lost with the last (`DropOldest`).
            log.current = log
                .current
                .filter(|_| !log.entries.is_empty())
                .map(|c| c.saturating_sub(1));
        }
        let passes = log.passes(&event);
        log.entries.push_back(Entry {
            at,
            event,
            args: args.clone(),
        });
        passes
    };
    // The event's values stay current around its raises, which wait for the host when none is
    // lent.
    pfui_host::run_hosted(lua, move |lua| {
        // The encounter sees the entry first: a boss it engages is `boss1` in the entry's handlers.
        pfui_host::units::encounter::observe(lua, subevent, source, dest);
        // The damage meter after it, so a pull that starts an encounter is the encounter's.
        if let Some(event) = &meter {
            crate::damage_meter::observe(lua, event);
        }
        let lines = pfui_host::units::encounter::take_file_lines(lua);
        if !lines.is_empty() {
            if let Some(mut feed) = lua.app_data_mut::<crate::combat_file::Feed>() {
                let name = |guid: u64| {
                    names
                        .iter()
                        .find(|(g, _)| *g == guid)
                        .and_then(|(_, n)| n.clone())
                };
                feed.encounter_lines(lines, &name, fed);
            }
        }
        if let Some(mut log) = lua.app_data_mut::<Log>() {
            log.dispatching.push(args.clone());
        }
        if passes {
            pfui_host::fire_pfui_event(lua, "COMBAT_LOG_EVENT", args.clone());
        }
        pfui_host::fire_pfui_event(lua, "COMBAT_LOG_EVENT_UNFILTERED", args);
        if let Some(mut log) = lua.app_data_mut::<Log>() {
            log.dispatching.pop();
        }
    });
}

/// The file writer's turn: the feed stays open while `open` (closed, it keeps nothing), and the
/// events recorded since the last turn.
pub fn take_file_feed(
    lua: &Lua,
    open: bool,
) -> Vec<(std::time::SystemTime, crate::combat_file::Fed)> {
    // The lines a frame's check or a loading screen queued since the last entry.
    let lines = pfui_host::units::encounter::take_file_lines(lua);
    let Some(mut feed) = lua.app_data_mut::<crate::combat_file::Feed>() else {
        return Vec::new();
    };
    feed.encounter_lines(lines, &|_| None, false);
    if !open {
        feed.close();
        return Vec::new();
    }
    feed.open = true;
    std::mem::take(&mut feed.events)
}

/// Whether a loading screen ended since the last call: the file writes its header again then
/// (`File.cpp`'s `OnEnterWorld`).
pub fn take_world_entry(lua: &Lua) -> bool {
    lua.app_data_mut::<crate::combat_file::Feed>()
        .is_some_and(|mut feed| std::mem::take(&mut feed.entered))
}

/// Forget the entries and filters: a logout.
pub fn clear(lua: &Lua) {
    if let Some(mut log) = lua.app_data_mut::<Log>() {
        *log = Log::default();
    }
}

fn lua_value(lua: &Lua, v: &ScriptValue) -> mlua::Result<Value> {
    Ok(match v {
        ScriptValue::Nil => Value::Nil,
        ScriptValue::Bool(b) => Value::Boolean(*b),
        ScriptValue::Int(i) => Value::Integer(*i),
        ScriptValue::Number(n) => Value::Number(*n),
        ScriptValue::Str(s) => Value::String(lua.create_string(s)?),
    })
}

fn multi(lua: &Lua, args: &[ScriptValue]) -> mlua::Result<MultiValue> {
    args.iter()
        .map(|v| lua_value(lua, v))
        .collect::<mlua::Result<Vec<_>>>()
        .map(MultiValue::from_vec)
}

/// `CombatLogAddFilter`'s source or target: a flag mask by a number, a guid by a string, every
/// unit by anything else.
fn who(v: &Value, which: &str) -> mlua::Result<Option<Who>> {
    let mask = match v {
        Value::String(s) => return Ok(Some(Who::Guid(guid_of(&s.to_string_lossy())))),
        Value::Integer(n) => *n as u32,
        Value::Number(n) => *n as i64 as u32,
        _ => return Ok(None),
    };
    if !complete(mask) {
        return Err(mlua::Error::runtime(format!(
            "CombatLogAddFilter(): incomplete filter for {which}"
        )));
    }
    Ok(Some(Who::Mask(mask)))
}

/// The count or index the two selecting calls take: a number, or a string that reads as one, cut
/// to an integer.
fn whole(lua: &Lua, v: &Value, usage: &str) -> mlua::Result<i64> {
    let number = match v {
        Value::Integer(_) | Value::Number(_) | Value::String(_) => lua.coerce_number(v.clone())?,
        _ => None,
    };
    number
        .map(|n| i64::from(n as i32))
        .ok_or_else(|| mlua::Error::runtime(usage.to_string()))
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(Log::default());
    lua.set_app_data(crate::combat_file::Feed::default());
    death_recap::install(lua)?;
    crate::damage_meter::install(lua)?;
    crate::replay::install(lua)?;
    let g = lua.globals();
    g.set(
        "CombatLogGetCurrentEventInfo",
        lua.create_function(|lua, ()| {
            let top = lua
                .app_data_ref::<Log>()
                .and_then(|log| log.dispatching.last().cloned());
            multi(lua, &top.unwrap_or_default())
        })?,
    )?;
    g.set(
        "CombatLogAddFilter",
        lua.create_function(
            |lua, (events, source, dest, spell): (Value, Value, Value, Value)| {
                // `ToString`: a number is its text, which names no event.
                let events = match &events {
                    Value::String(names) => Some(names.to_string_lossy()),
                    Value::Integer(_) | Value::Number(_) => Some(events.to_string()?),
                    _ => None,
                };
                let events = events.map(|names| {
                    let names = names.split([' ', ',']).filter(|name| !name.is_empty());
                    names.map(str::to_string).collect()
                });
                let source = who(&source, "srcMask")?;
                let dest = who(&dest, "dstMask")?;
                // The spell ID 0 is every spell's.
                let spell = match spell {
                    Value::String(s) => Some(Spell::Name(s.to_string_lossy())),
                    Value::Integer(n) => Some(n as u32).filter(|id| *id != 0).map(Spell::Id),
                    Value::Number(n) => Some(n as i64 as u32).filter(|id| *id != 0).map(Spell::Id),
                    _ => None,
                };
                if let Some(mut log) = lua.app_data_mut::<Log>() {
                    log.filters.push(Filter {
                        events,
                        source,
                        dest,
                        spell,
                    });
                }
                Ok(())
            },
        )?,
    )?;
    g.set(
        "CombatLogResetFilter",
        lua.create_function(|lua, ()| {
            if let Some(mut log) = lua.app_data_mut::<Log>() {
                log.filters.clear();
            }
            Ok(())
        })?,
    )?;
    g.set(
        "CombatLog_Object_IsA",
        lua.create_function(|lua, (flags, mask): (Value, Value)| {
            let flags = lua.coerce_number(flags)?.unwrap_or(0.0) as i64 as u32;
            let mask = lua.coerce_number(mask)?.unwrap_or(0.0) as i64 as u32;
            Ok(object_is_a(flags, mask).then_some(1))
        })?,
    )?;
    g.set(
        "CombatLogGetRetentionTime",
        lua.create_function(|lua, ()| Ok(f64::from(retention_cvar(lua))))?,
    )?;
    // The setter writes the CVar through the stock `SetCVar` as it stood at install, as the DLL's
    // `Factory::SetInt`: the number cut to an integer, any integer; the window clamps it on use.
    let set_cvar: mlua::Function = g.get("SetCVar")?;
    g.set(
        "CombatLogSetRetentionTime",
        lua.create_function(move |lua, seconds: Value| {
            let Some(seconds) = (match &seconds {
                Value::String(_) | Value::Integer(_) | Value::Number(_) => {
                    lua.coerce_number(seconds)?
                }
                _ => None,
            }) else {
                return Err(mlua::Error::runtime(
                    "Usage: CombatLogSetRetentionTime(seconds)",
                ));
            };
            set_cvar.call::<()>((RETENTION_CVAR, (seconds as i32).to_string()))
        })?,
    )?;
    g.set(
        "CombatLogGetNumEntries",
        lua.create_function(|lua, ignore: Value| {
            Ok(lua
                .app_data_ref::<Log>()
                .map_or(0, |log| log.counted(loose_flag(&ignore)).len()))
        })?,
    )?;
    // Index 1 is the oldest entry the filter counts, 0 the newest and -1 the one before it.
    g.set(
        "CombatLogSetCurrentEntry",
        lua.create_function(|lua, (index, ignore): (Value, Value)| {
            let usage = "Usage: CombatLogSetCurrentEntry(index [,ignoreFilter])";
            let index = whole(lua, &index, usage)?;
            let Some(mut log) = lua.app_data_mut::<Log>() else {
                return Ok(None);
            };
            let counted = log.counted(loose_flag(&ignore));
            let at = if index >= 1 {
                usize::try_from(index - 1).ok()
            } else {
                usize::try_from(counted.len() as i64 - 1 + index).ok()
            };
            log.current = at.and_then(|i| counted.get(i).copied());
            Ok(log.current.map(|_| 1))
        })?,
    )?;
    g.set(
        "CombatLogAdvanceEntry",
        // The walk starts at the selection, which counts when the filter passes it; 0 stays.
        lua.create_function(|lua, (count, ignore): (Value, Value)| {
            let usage = "Usage: CombatLogAdvanceEntry(count [,ignoreFilter])";
            let count = whole(lua, &count, usage)?;
            let Some(mut log) = lua.app_data_mut::<Log>() else {
                return Ok(None);
            };
            let Some(current) = log.current else {
                return Ok(None);
            };
            if count != 0 {
                let counted = log.counted(loose_flag(&ignore));
                let steps = usize::try_from(count.unsigned_abs()).unwrap_or(usize::MAX);
                log.current = if count > 0 {
                    counted.into_iter().filter(|i| *i >= current).nth(steps)
                } else {
                    let back = counted.into_iter().rev();
                    back.filter(|i| *i <= current).nth(steps)
                };
            }
            Ok(log.current.map(|_| 1))
        })?,
    )?;
    g.set(
        "CombatLogGetCurrentEntry",
        lua.create_function(|lua, ()| {
            let args = lua.app_data_ref::<Log>().and_then(|log| {
                log.current
                    .and_then(|i| log.entries.get(i))
                    .map(|e| e.args.clone())
            });
            multi(lua, &args.unwrap_or_default())
        })?,
    )?;
    g.set(
        "CombatLogClearEntries",
        lua.create_function(|lua, ()| {
            if let Some(mut log) = lua.app_data_mut::<Log>() {
                log.entries.clear();
                log.current = None;
            }
            Ok(())
        })?,
    )?;
    lua.load(CONSTANTS)
        .set_name("@benilla-pfui/combat_log.lua")
        .exec()
}

/// The flag constants, which the ClassicAPI addon defines again with the same values.
const CONSTANTS: &str = r#"
local function set(name, value) if getglobal(name) == nil then setglobal(name, value) end end
set("COMBATLOG_OBJECT_AFFILIATION_MINE", 1) set("COMBATLOG_OBJECT_AFFILIATION_PARTY", 2)
set("COMBATLOG_OBJECT_AFFILIATION_RAID", 4) set("COMBATLOG_OBJECT_AFFILIATION_OUTSIDER", 8)
set("COMBATLOG_OBJECT_AFFILIATION_MASK", 15)
set("COMBATLOG_OBJECT_REACTION_FRIENDLY", 16) set("COMBATLOG_OBJECT_REACTION_NEUTRAL", 32)
set("COMBATLOG_OBJECT_REACTION_HOSTILE", 64) set("COMBATLOG_OBJECT_REACTION_MASK", 240)
set("COMBATLOG_OBJECT_CONTROL_PLAYER", 256) set("COMBATLOG_OBJECT_CONTROL_NPC", 512)
set("COMBATLOG_OBJECT_CONTROL_MASK", 768)
set("COMBATLOG_OBJECT_TYPE_PLAYER", 1024) set("COMBATLOG_OBJECT_TYPE_NPC", 2048)
set("COMBATLOG_OBJECT_TYPE_PET", 4096) set("COMBATLOG_OBJECT_TYPE_GUARDIAN", 8192)
set("COMBATLOG_OBJECT_TYPE_OBJECT", 16384) set("COMBATLOG_OBJECT_TYPE_MASK", 64512)
set("COMBATLOG_OBJECT_TARGET", 65536) set("COMBATLOG_OBJECT_FOCUS", 131072)
set("COMBATLOG_OBJECT_MAINTANK", 262144) set("COMBATLOG_OBJECT_MAINASSIST", 524288)
set("COMBATLOG_OBJECT_SPECIAL_MASK", 983040) set("COMBATLOG_OBJECT_NONE", 2147483648)
local bits = {1, 2, 4, 8, 16, 32, 64, 128}
for i = 1, 8 do set("COMBATLOG_OBJECT_RAIDTARGET" .. i, bits[i]) end
set("COMBATLOG_OBJECT_RAIDTARGET_MASK", 255)
local others = 2 + 4 + 8
local types = 1024 + 2048 + 4096 + 8192 + 16384
set("COMBATLOG_FILTER_ME", 1 + 16 + 256 + 1024 + 16384)
set("COMBATLOG_FILTER_MINE", 1 + 16 + 256 + 1024 + 16384 + 8192 + 4096)
set("COMBATLOG_FILTER_MY_PET", 1 + 16 + 256 + 8192 + 4096)
set("COMBATLOG_FILTER_FRIENDLY_UNITS", others + 16 + 256 + 512 + types)
set("COMBATLOG_FILTER_HOSTILE_PLAYERS", others + 64 + 256 + types)
set("COMBATLOG_FILTER_HOSTILE_UNITS", others + 64 + 512 + types)
set("COMBATLOG_FILTER_NEUTRAL_UNITS", others + 32 + 256 + 512 + types)
set("COMBATLOG_FILTER_UNKNOWN_UNITS", 2147483648)
set("COMBATLOG_FILTER_EVERYTHING", 4294967295)
"#;
