//! ClassicAPI's damage meter: retail's `C_DamageMeter` and its three events over 1.12's combat
//! log, for the stock-shaped meter window ClassicAPI ships (`ClassicAPI_DamageMeter`).
//!
//! Sessions follow the 1.60.1 client's collector. One starts when the player or a group member in
//! view goes into combat, or at a hit between an ally and an enemy, which can come before the
//! server's combat flag (a tick starts none). When combat ends it closes for 3 seconds: hits still
//! count and combat that starts in that time goes on with it; then it ends, at the time the combat
//! ended. A session a hit started waits for the combat flag first. An encounter (a hostile boss
//! fights the group) takes over a session that has run for 3 seconds or less, else starts its own,
//! named after its first boss; its end does nothing to the session. Entering an instance map other
//! than the last one entered drops every session while `damageMeterResetOnNewInstance` is on;
//! turning `damageMeterEnabled` off drops them too, and a logout forgets them with no event.
//!
//! Units. What a pet or a guardian does is credited to its owner, with the minion's name as the
//! spell's `creatureName`; a minion that is hit, or dies, stays its own unit. Players and pets are
//! keyed by GUID and pushed with it; creatures by creature ID, pushed with `sourceCreatureID`.
//!
//! Events. `DAMAGE_METER_RESET`, `DAMAGE_METER_CURRENT_SESSION_UPDATED` and
//! `DAMAGE_METER_COMBAT_SESSION_UPDATED` go out at most once a frame, at the frame's end; a data
//! change sends the last twice for each type whose storage changed: `(type, 0)` for Overall and
//! `(type, sessionID)`.
//!
//! The sessions live as long as the process, as the DLL's do: a `/reload` keeps them.
//!
//! Follows ClassicAPI's `damagemeter/Live.cpp`, `damagemeter/Api.cpp`, `damagemeter/Units.cpp`.

pub(crate) mod tables;
pub mod totals;

use std::collections::BTreeMap;
use std::time::Instant;

use benilla_ui::script::pfui_host::{self, session, units};
use benilla_ui::script::ScriptValue;
use mlua::{Lua, Value};

use crate::combat_log::{Event, Unit};
use totals::{Actor, EventKind, Meter, MeterEvent, MeterUnit};

/// The meter's melee line: Auto Attack.
pub(crate) const MELEE_SPELL: u32 = 6603;
/// The combat log's group affiliations and its hostile and neutral reactions.
pub(crate) const AFFILIATION_GROUP: u32 = 0x1 | 0x2 | 0x4;
pub(crate) const REACTION_ENEMY: u32 = 0x20 | 0x40;
pub(crate) const TYPE_PET: u32 = 0x1000;
pub(crate) const TYPE_GUARDIAN: u32 = 0x2000;

/// The live meter and its session rules, kept in the process's store.
#[derive(Default)]
pub struct Live {
    meter: Meter,
    clock: Option<Instant>,
    /// The serial of the last encounter that has its session, 0 for none.
    encounter: u32,
    /// The group was in combat since the running session started or closed.
    saw_fighting: bool,
    last_instance_map: Option<u32>,
    pending_reset: bool,
    pending_current: bool,
    /// The storages changed since the last send, by session ID.
    dirty: BTreeMap<u32, u32>,
    /// `damageMeterEnabled` at the last look, to drop the sessions when it turns off.
    was_enabled: bool,
}

impl Live {
    fn now_ms(&mut self) -> i64 {
        let start = *self.clock.get_or_insert_with(Instant::now);
        start.elapsed().as_millis() as i64
    }

    /// A new session runs.
    fn started(&mut self) {
        self.saw_fighting = false;
        self.pending_current = true;
    }

    fn open(&mut self) {
        let now = self.now_ms();
        self.meter.open(now, "");
        self.started();
    }

    /// Ends a session that closed long enough ago. It has its final duration then, which changes
    /// every amount per second with no new data, so its storages are sent once more.
    fn expire(&mut self, now_ms: i64) {
        let held = self.meter.expire(now_ms);
        if held != 0 {
            self.mark(held);
        }
    }

    /// The storages `changed` of the latest session have to be sent.
    fn mark(&mut self, changed: u32) {
        if let Some(id) = self.meter.current().map(|s| s.id) {
            *self.dirty.entry(id).or_default() |= changed;
        }
    }

    /// Drops every session; `announce` false sends no reset when there was nothing to drop.
    fn clear(&mut self, announce: bool) {
        if announce || !self.meter.sessions().is_empty() {
            self.pending_reset = true;
        }
        self.meter.reset();
        self.encounter = 0;
        self.saw_fighting = false;
        self.dirty.clear();
        self.pending_current = false;
    }

    /// Gives the encounter under way its session, once: at the entry that starts it, or at the
    /// next frame after a reset.
    fn start_encounter(&mut self, encounter: Option<(u32, String)>) {
        let Some((serial, name)) = encounter.filter(|(serial, _)| *serial != self.encounter) else {
            return;
        };
        self.encounter = serial;
        let now = self.now_ms();
        if self.meter.start_encounter(now, &name) {
            self.started();
        }
    }

    fn combat_boundary(&mut self, fighting: bool) {
        let now = self.now_ms();
        if fighting {
            if self.meter.is_open() {
                self.meter.resume(now);
            } else {
                self.open();
            }
            self.saw_fighting = true;
        } else if self.saw_fighting {
            self.meter.begin_closing(now);
            self.saw_fighting = false;
        }
    }

    /// The events to send this frame, in the DLL's order; clears what they carry.
    fn take_sends(&mut self) -> Vec<(&'static str, Vec<ScriptValue>)> {
        let mut out = Vec::new();
        if std::mem::take(&mut self.pending_reset) {
            out.push(("DAMAGE_METER_RESET", Vec::new()));
        }
        if std::mem::take(&mut self.pending_current) {
            out.push(("DAMAGE_METER_CURRENT_SESSION_UPDATED", Vec::new()));
        }
        let dirty = std::mem::take(&mut self.dirty);
        let overall = dirty.values().fold(0, |a, b| a | b);
        for kind in 0..totals::TYPE_COUNT {
            let Some(storage) = totals::storage_of(kind) else {
                continue;
            };
            let bit = 1u32 << storage;
            if overall & bit == 0 {
                continue;
            }
            out.push((
                "DAMAGE_METER_COMBAT_SESSION_UPDATED",
                vec![ScriptValue::Int(kind), ScriptValue::Int(0)],
            ));
            for (id, storages) in &dirty {
                if storages & bit != 0 {
                    out.push((
                        "DAMAGE_METER_COMBAT_SESSION_UPDATED",
                        vec![ScriptValue::Int(kind), ScriptValue::Int(i64::from(*id))],
                    ));
                }
            }
        }
        out
    }
}

fn with<R>(lua: &Lua, f: impl FnOnce(&mut Live) -> R) -> R {
    session::with::<Live, R>(lua, f)
}

pub(crate) fn enabled(lua: &Lua) -> bool {
    cvar_on(lua, "damageMeterEnabled")
}

/// A CVar read as the engine's integer value: its leading digits, on when not 0.
fn cvar_on(lua: &Lua, name: &str) -> bool {
    let text = benilla_ui::script::cvar_text(lua, name).unwrap_or_default();
    let text = text.trim_start();
    let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
    digits
        .bytes()
        .take_while(u8::is_ascii_digit)
        .any(|b| b != b'0')
}

/// The encounter on, with its first boss's name.
fn encounter(lua: &Lua) -> Option<(u32, String)> {
    let (serial, boss) = units::encounter::current(lua)?;
    let name = units::meter_facts(lua, boss)
        .name
        .unwrap_or_else(|| units::unknown_name(lua));
    Some((serial, name))
}

fn guid_text(guid: u64) -> String {
    format!("0x{guid:016X}")
}

/// `UnitOf`: the meter's unit for an end of an entry, by its flags.
fn unit_of(lua: &Lua, guid: u64, name: Option<&str>, flags: u32) -> MeterUnit {
    if guid == 0 {
        return MeterUnit::default();
    }
    let facts = units::meter_facts(lua, guid);
    let high = guid >> 48;
    let is_pet = high == 0xf140 || flags & (TYPE_PET | TYPE_GUARDIAN) != 0;
    let creature_id = if is_pet { 0 } else { facts.creature_id };
    let name = name
        .map(str::to_string)
        .or(facts.name)
        .unwrap_or_else(|| units::unknown_name(lua));
    let (key, guid_string) = if creature_id != 0 {
        ((0xf130u64 << 48) | u64::from(creature_id), String::new())
    } else {
        (guid, guid_text(guid))
    };
    MeterUnit {
        key,
        guid: guid_string,
        name,
        class_filename: facts.class_file,
        classification: if creature_id != 0 {
            facts.classification.to_string()
        } else {
            "normal".to_string()
        },
        faction_group: facts.faction_group,
        creature_id,
        is_player: high == 0,
        is_pet,
        is_local_player: guid == units::player_guid(lua),
        ally: flags & AFFILIATION_GROUP != 0,
        enemy: flags & REACTION_ENEMY != 0,
    }
}

/// `ActorOf`: a minion's end credited to its controller, with the minion's name kept.
fn actor_of(lua: &Lua, unit: &Unit) -> Actor {
    let Some((owner, owner_name)) = &unit.controller else {
        return Actor {
            unit: unit_of(lua, unit.guid, unit.name.as_deref(), unit.flags),
            pet_name: String::new(),
        };
    };
    Actor {
        unit: unit_of(
            lua,
            *owner,
            owner_name.as_deref(),
            unit.flags & !(TYPE_PET | TYPE_GUARDIAN),
        ),
        pet_name: unit
            .name
            .clone()
            .unwrap_or_else(|| units::unknown_name(lua)),
    }
}

/// How many values the subevent's prefix has before its suffix.
fn prefix_len(subevent: &str) -> usize {
    if subevent.starts_with("SWING_") || subevent.starts_with("UNIT_") {
        0
    } else if subevent.starts_with("ENVIRONMENTAL_") {
        1
    } else {
        3
    }
}

fn num(v: Option<&ScriptValue>) -> f64 {
    match v {
        Some(ScriptValue::Int(n)) => *n as f64,
        Some(ScriptValue::Number(n)) => *n,
        _ => 0.0,
    }
}

/// `EventOf`: the meter's event for an entry, `None` for one it does not count (environmental
/// damage has no source).
fn event_of(lua: &Lua, e: &Event, time_ms: i64) -> Option<MeterEvent> {
    let p = prefix_len(e.subevent);
    let v = |i: usize| num(e.values.get(p + i));
    let mut out = MeterEvent::new(EventKind::Damage);
    out.spell_id = e.spell.as_ref().map_or(0, |s| s.0);
    match e.subevent {
        "SWING_DAMAGE"
        | "RANGE_DAMAGE"
        | "SPELL_DAMAGE"
        | "SPELL_PERIODIC_DAMAGE"
        | "DAMAGE_SHIELD"
        | "DAMAGE_SPLIT" => {
            if e.subevent == "SWING_DAMAGE" {
                out.spell_id = MELEE_SPELL;
            }
            out.amount = v(0);
            out.overkill = v(1);
            out.absorbed = v(5);
        }
        // A hit that was absorbed whole is logged as a miss.
        "SWING_MISSED" | "RANGE_MISSED" | "SPELL_MISSED" | "SPELL_PERIODIC_MISSED" if matches!(e.values.get(p), Some(ScriptValue::Str(kind)) if kind == "ABSORB") =>
        {
            if e.subevent == "SWING_MISSED" {
                out.spell_id = MELEE_SPELL;
            }
            out.absorbed = v(2);
        }
        "SPELL_HEAL" | "SPELL_PERIODIC_HEAL" => {
            out.kind = EventKind::Heal;
            out.amount = v(0);
            out.overhealing = v(1);
        }
        // An interrupt or a dispel is listed under the spell it stopped or removed.
        "SPELL_INTERRUPT" => {
            out.kind = EventKind::Interrupt;
            out.spell_id = v(0) as u32;
        }
        "SPELL_DISPEL" => {
            out.kind = EventKind::Dispel;
            out.spell_id = v(0) as u32;
        }
        "UNIT_DIED" => {
            out.kind = EventKind::Death;
            // The recap ID the death's suffix carries, before unconsciousOnDeath.
            let recap = e
                .values
                .len()
                .checked_sub(2)
                .map_or(0.0, |i| num(e.values.get(i)));
            if recap > 0.0 {
                out.death_recap_id = recap as i64;
            }
        }
        _ => return None,
    }
    let source = e.source.as_ref().filter(|s| s.guid != 0);
    if out.kind != EventKind::Death && source.is_none() {
        return None;
    }
    out.time_ms = time_ms;
    out.periodic = e.subevent.starts_with("SPELL_PERIODIC_");
    out.instanced = out.kind == EventKind::Damage && in_dungeon_or_raid(lua);
    if let Some(source) = source {
        out.source = actor_of(lua, source);
    }
    if let Some(dest) = e.dest.as_ref() {
        out.dest.unit = unit_of(lua, dest.guid, dest.name.as_deref(), dest.flags);
    }
    Some(out)
}

/// `Map::Instance::IsDungeonOrRaid` of the map the player is on (`Map.dbc`'s InstanceType 1 or 2).
fn in_dungeon_or_raid(lua: &Lua) -> bool {
    benilla_ui::script::live::ask(lua, &pfui_host::unit_position::CurrentMapQuery)
        .flatten()
        .is_some_and(|(_, _, kind)| matches!(kind, Some(1 | 2)))
}

/// One combat log entry, after the encounter saw it (`Live::Observe`).
pub fn observe(lua: &Lua, e: &Event) {
    if !enabled(lua) {
        return;
    }
    let now = with(lua, Live::now_ms);
    let Some(event) = event_of(lua, e, now) else {
        return;
    };
    let encounter = encounter(lua);
    with(lua, |live| {
        live.expire(event.time_ms);
        live.start_encounter(encounter);
        if !live.meter.is_open() && event.starts_session() {
            live.open();
        }
        let changed = live.meter.feed(&event);
        if changed != 0 {
            live.mark(changed);
        }
    });
}

/// The per-frame step: the session boundaries, then the events (`Live::OnFrame`).
pub fn frame(lua: &Lua) {
    let on = enabled(lua);
    let encounter = if on { encounter(lua) } else { None };
    let fighting = on && units::encounter::group_fighting_now(lua);
    let sends = with(lua, |live| {
        // Turning the meter off drops everything, as the CVar's change callback does.
        if live.was_enabled && !on {
            live.clear(false);
        }
        live.was_enabled = on;
        if on {
            let now = live.now_ms();
            live.expire(now);
            live.start_encounter(encounter);
            live.combat_boundary(fighting);
        }
        live.take_sends()
    });
    for (event, args) in sends {
        pfui_host::fire_pfui_event(lua, event, args);
    }
}

/// A loading screen's end: a new instance map drops the sessions while the reset CVar is on.
pub fn entering_world(lua: &Lua) {
    let Some(Some((map, _, Some(kind)))) =
        benilla_ui::script::live::ask(lua, &pfui_host::unit_position::CurrentMapQuery)
    else {
        return;
    };
    if kind == 0 {
        return;
    }
    let reset = enabled(lua) && cvar_on(lua, "damageMeterResetOnNewInstance");
    with(lua, |live| {
        if live.last_instance_map == Some(map) {
            return;
        }
        live.last_instance_map = Some(map);
        if reset {
            live.clear(true);
        }
    });
}

/// A logout: the character's meter is forgotten, with no event.
pub fn logout(store: &session::SessionStore) {
    store.with(|live: &mut Live| {
        let clock = live.clock;
        *live = Live {
            clock,
            ..Live::default()
        };
    });
}

/// A number from 0 to `max`, else the usage error.
fn range_arg(lua: &Lua, v: &Value, max: f64, usage: &str) -> mlua::Result<f64> {
    let n = match v {
        Value::Integer(i) => *i as f64,
        Value::Number(n) => *n,
        Value::String(_) => lua
            .coerce_number(v.clone())?
            .ok_or_else(|| mlua::Error::runtime(usage))?,
        _ => return Err(mlua::Error::runtime(usage)),
    };
    if !(n >= 0.0 && n <= max) {
        return Err(mlua::Error::runtime(usage));
    }
    Ok(n.trunc())
}

const USAGE_FROM_ID: &str =
    "Usage: local session = C_DamageMeter.GetCombatSessionFromID(sessionID, type)";
const USAGE_FROM_TYPE: &str =
    "Usage: local session = C_DamageMeter.GetCombatSessionFromType(sessionType, type)";
const USAGE_SOURCE_FROM_ID: &str = "Usage: local sessionSource = C_DamageMeter.GetCombatSessionSourceFromID(sessionID, type [, sourceGUID, sourceCreatureID])";
const USAGE_SOURCE_FROM_TYPE: &str = "Usage: local sessionSource = C_DamageMeter.GetCombatSessionSourceFromType(sessionType, type [, sourceGUID, sourceCreatureID])";
const USAGE_DURATION: &str =
    "Usage: local durationSeconds = C_DamageMeter.GetSessionDurationSeconds(sessionType)";

fn type_arg(lua: &Lua, v: &Value, usage: &str) -> mlua::Result<i64> {
    Ok(range_arg(lua, v, (totals::TYPE_COUNT - 1) as f64, usage)? as i64)
}

fn session_type_arg(lua: &Lua, v: &Value, usage: &str) -> mlua::Result<i64> {
    Ok(range_arg(lua, v, (totals::SESSION_TYPE_COUNT - 1) as f64, usage)? as i64)
}

fn session_id_arg(lua: &Lua, v: &Value, usage: &str) -> mlua::Result<u32> {
    Ok(range_arg(lua, v, 4_294_967_295.0, usage)? as u32)
}

/// A source's GUID: a string argument, else none.
pub(crate) fn guid_arg(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.to_string_lossy()),
        _ => None,
    }
}

pub(crate) fn creature_arg(lua: &Lua, v: &Value) -> u32 {
    match v {
        Value::Integer(i) => *i as u32,
        Value::Number(n) => *n as u32,
        Value::String(_) => lua
            .coerce_number(v.clone())
            .ok()
            .flatten()
            .map_or(0, |n| n as u32),
        _ => 0,
    }
}

fn arg(args: &mlua::MultiValue, i: usize) -> Value {
    args.get(i).cloned().unwrap_or(Value::Nil)
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    let api: mlua::Table = match g.get::<Value>("C_DamageMeter")? {
        Value::Table(t) => t,
        _ => {
            let t = lua.create_table()?;
            g.set("C_DamageMeter", t.clone())?;
            t
        }
    };
    api.set(
        "GetAvailableCombatSessions",
        lua.create_function(|lua, ()| {
            let sessions = with(lua, |live| {
                let now = live.now_ms();
                live.meter
                    .sessions()
                    .iter()
                    .map(|s| (s.id, s.name.clone(), s.duration_ms(now)))
                    .collect::<Vec<_>>()
            });
            tables::available_sessions(lua, &sessions)
        })?,
    )?;
    api.set(
        "GetCombatSessionFromID",
        lua.create_function(|lua, args: mlua::MultiValue| {
            let id = session_id_arg(lua, &arg(&args, 0), USAGE_FROM_ID)?;
            let kind = type_arg(lua, &arg(&args, 1), USAGE_FROM_ID)?;
            let buf = arg(&args, 2);
            let built = with(lua, |live| {
                let now = live.now_ms();
                tables::session(&live.meter.view_of_session(id, now), kind)
            });
            tables::push_session(lua, &built, buf)
        })?,
    )?;
    api.set(
        "GetCombatSessionFromType",
        lua.create_function(|lua, args: mlua::MultiValue| {
            let session_type = session_type_arg(lua, &arg(&args, 0), USAGE_FROM_TYPE)?;
            let kind = type_arg(lua, &arg(&args, 1), USAGE_FROM_TYPE)?;
            let buf = arg(&args, 2);
            let built = with(lua, |live| {
                let now = live.now_ms();
                tables::session(&live.meter.view_of_type(session_type, now), kind)
            });
            tables::push_session(lua, &built, buf)
        })?,
    )?;
    api.set(
        "GetCombatSessionSourceFromID",
        lua.create_function(|lua, args: mlua::MultiValue| {
            let id = session_id_arg(lua, &arg(&args, 0), USAGE_SOURCE_FROM_ID)?;
            let kind = type_arg(lua, &arg(&args, 1), USAGE_SOURCE_FROM_ID)?;
            let guid = guid_arg(&arg(&args, 2));
            let creature = creature_arg(lua, &arg(&args, 3));
            let buf = arg(&args, 4);
            let built = with(lua, |live| {
                let now = live.now_ms();
                tables::source(
                    &live.meter.view_of_session(id, now),
                    kind,
                    guid.as_deref(),
                    creature,
                )
            });
            tables::push_source(lua, &built, buf)
        })?,
    )?;
    api.set(
        "GetCombatSessionSourceFromType",
        lua.create_function(|lua, args: mlua::MultiValue| {
            let session_type = session_type_arg(lua, &arg(&args, 0), USAGE_SOURCE_FROM_TYPE)?;
            let kind = type_arg(lua, &arg(&args, 1), USAGE_SOURCE_FROM_TYPE)?;
            let guid = guid_arg(&arg(&args, 2));
            let creature = creature_arg(lua, &arg(&args, 3));
            let buf = arg(&args, 4);
            let built = with(lua, |live| {
                let now = live.now_ms();
                tables::source(
                    &live.meter.view_of_type(session_type, now),
                    kind,
                    guid.as_deref(),
                    creature,
                )
            });
            tables::push_source(lua, &built, buf)
        })?,
    )?;
    api.set(
        "GetSessionDurationSeconds",
        lua.create_function(|lua, session_type: Value| {
            let session_type = session_type_arg(lua, &session_type, USAGE_DURATION)?;
            let ms = with(lua, |live| {
                let now = live.now_ms();
                live.meter.view_of_type(session_type, now).duration_ms
            });
            Ok((ms > 0).then_some((ms / 1000) as f64))
        })?,
    )?;
    api.set(
        "IsDamageMeterAvailable",
        lua.create_function(|_, ()| Ok((true, "")))?,
    )?;
    api.set(
        "ResetAllCombatSessions",
        lua.create_function(|lua, ()| {
            with(lua, |live| live.clear(true));
            Ok(())
        })?,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests;
