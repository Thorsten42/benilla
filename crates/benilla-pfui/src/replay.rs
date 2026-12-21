//! `C_CombatLogReplay`: the combat logs in the logs folder, their encounters, and one stretch of a
//! log loaded for replay. A ClassicAPI extension; no Blizzard client replays its logs.
//!
//! A raid night's log is 100 MB and more, so reading one runs on a worker thread: `GetEncounters`
//! starts the read and `COMBAT_LOG_REPLAY_ENCOUNTERS_READY` says when it is done (polled each
//! frame). The worker only reads files; the results are handed over on the main thread. The
//! state lives in the session store, so a `/reload` keeps the logs read, as the DLL's statics do.
//!
//! Times in a log are seconds from its first line.
//!
//! Follows ClassicAPI's `replay/Api.cpp`.

mod catalog;
mod getters;
mod line;
mod load;
mod meter;
mod recording;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;

use benilla_ui::script::pfui_host::{self, session};
use benilla_ui::script::ScriptValue;
use mlua::{Lua, MultiValue, Value};
use recording::{Recording, Unit};

/// The logs folder (`benilla-config/Logs`), set by the app at start.
static LOGS_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Names the folder the combat log files are written to and read from.
pub fn set_logs_dir(dir: PathBuf) {
    let _ = LOGS_DIR.set(dir);
}

fn logs_dir() -> Option<&'static PathBuf> {
    LOGS_DIR.get()
}

/// What the replay reads of the spell table. The DLL reads the table where it needs it, its
/// loader on a worker thread too; here the app hands this over once the table is read.
#[derive(Debug, Default)]
pub struct SpellFacts {
    /// The spells with an interrupt effect (`SPELL_EFFECT_INTERRUPT_CAST`): the loader names a
    /// cast's interrupter by them.
    pub interrupts: HashSet<u32>,
    /// The auras no aura display shows (`IsAuraDisplayable 0x519860`): never-display and tracking
    /// spells. A spell the table lacks is not in it.
    pub hidden: HashSet<u32>,
    /// Each spell's duration in ms, `SpellDuration.dbc`'s base, for a channel's due end.
    pub durations: HashMap<u32, i32>,
}

static FACTS: Mutex<Option<Arc<SpellFacts>>> = Mutex::new(None);

/// Whether the app still has to hand over [`set_spell_facts`].
pub fn wants_spell_facts() -> bool {
    FACTS.lock().is_ok_and(|facts| facts.is_none())
}

/// Hands over the replay's spell facts, once the spell table is read.
pub fn set_spell_facts(facts: SpellFacts) {
    if let Ok(mut slot) = FACTS.lock() {
        *slot = Some(Arc::new(facts));
    }
}

fn spell_facts() -> Arc<SpellFacts> {
    FACTS
        .lock()
        .ok()
        .and_then(|facts| facts.clone())
        .unwrap_or_default()
}

/// The replay's state across frames and reloads.
#[derive(Default)]
struct Live {
    /// Each log read, by name.
    indexes: HashMap<String, catalog::Index>,
    /// The reads under way, by log name.
    indexing: HashMap<String, JoinHandle<catalog::Index>>,
    /// The replay loaded last; `None` before one or after a load that failed.
    recording: Option<Arc<Recording>>,
    /// The load under way and its log's name. A newer load replaces it; the older thread runs
    /// out on its own.
    loading: Option<(String, JoinHandle<Option<Recording>>)>,
}

fn with<R>(lua: &Lua, f: impl FnOnce(&mut Live) -> R) -> R {
    session::with::<Live, R>(lua, f)
}

/// The per-frame step: hands over the reads that are done and says so
/// (`COMBAT_LOG_REPLAY_ENCOUNTERS_READY`).
pub fn frame(lua: &Lua) {
    let ready = with(lua, |live| {
        let done: Vec<String> = live
            .indexing
            .iter()
            .filter(|(_, job)| job.is_finished())
            .map(|(log, _)| log.clone())
            .collect();
        for log in &done {
            if let Some(job) = live.indexing.remove(log) {
                // A read that panicked (out of memory on a huge log) leaves an empty result.
                live.indexes
                    .insert(log.clone(), job.join().unwrap_or_default());
            }
        }
        done
    });
    for log in ready {
        pfui_host::fire_pfui_event(
            lua,
            "COMBAT_LOG_REPLAY_ENCOUNTERS_READY",
            vec![ScriptValue::Str(log)],
        );
    }
    let loaded = with(lua, |live| {
        if !live
            .loading
            .as_ref()
            .is_some_and(|(_, job)| job.is_finished())
        {
            return None;
        }
        let (log, job) = live.loading.take()?;
        live.recording = job.join().ok().flatten().map(Arc::new);
        Some((log, live.recording.is_some()))
    });
    if let Some((log, success)) = loaded {
        session::with::<meter::State, _>(lua, meter::State::forget);
        pfui_host::fire_pfui_event(
            lua,
            "COMBAT_LOG_REPLAY_LOADED",
            vec![ScriptValue::Str(log), ScriptValue::Bool(success)],
        );
    }
}

/// The loaded replay, shared with the getters.
fn loaded(lua: &Lua) -> Option<Arc<Recording>> {
    with(lua, |live| live.recording.clone())
}

/// The log named by argument `v`, else the usage error.
fn log_arg(lua: &Lua, v: &Value, usage: &str) -> mlua::Result<String> {
    let name = match v {
        Value::String(s) => Some(s.to_string_lossy()),
        Value::Integer(_) | Value::Number(_) => lua
            .coerce_string(v.clone())
            .ok()
            .flatten()
            .map(|s| s.to_string_lossy()),
        _ => None,
    };
    name.filter(|n| catalog::valid_name(n))
        .ok_or_else(|| mlua::Error::runtime(usage))
}

fn seconds(ms: i64) -> f64 {
    ms as f64 / 1000.0
}

fn milliseconds(seconds: f64) -> i64 {
    (seconds * 1000.0).round() as i64
}

/// A number argument as Lua's `lua_isnumber` takes it (a numeric string too).
fn number(lua: &Lua, v: &Value) -> Option<f64> {
    match v {
        Value::Integer(i) => Some(*i as f64),
        Value::Number(n) => Some(*n),
        Value::String(_) => lua.coerce_number(v.clone()).ok().flatten(),
        _ => None,
    }
}

/// `MeterView`: the replay's one session up to the time at argument 2 (`TimeArg`), built into
/// the live meter's rows by `build`; empty rows with no replay loaded or before the first hit.
fn meter_view<R>(
    lua: &Lua,
    args: &MultiValue,
    build: impl FnOnce(&crate::damage_meter::totals::View) -> R,
) -> R {
    let Some(r) = loaded(lua) else {
        return build(&crate::damage_meter::totals::View::default());
    };
    let time = args.get(1).cloned().unwrap_or(Value::Nil);
    let t = milliseconds(number(lua, &time).unwrap_or(0.0)) as i32;
    session::with::<meter::State, _>(lua, |state| {
        let meter = state.at(lua, &r, t);
        build(&meter.view_of_type(crate::damage_meter::totals::SESSION_CURRENT, i64::from(t)))
    })
}

/// `GetDamageMeterSession(type, time [, buf])`: the replay's session as
/// `C_DamageMeter.GetCombatSessionFromType` returns one.
fn get_damage_meter_session(lua: &Lua, args: MultiValue) -> mlua::Result<mlua::Table> {
    let list: Vec<Value> = args.iter().cloned().collect();
    let kind = crate::lua51::check_number(lua, &list, 1, "GetDamageMeterSession")? as i64;
    let rows = meter_view(lua, &args, |view| {
        crate::damage_meter::tables::session(view, kind)
    });
    let buf = list.get(2).cloned().unwrap_or(Value::Nil);
    crate::damage_meter::tables::push_session(lua, &rows, buf)
}

/// `GetDamageMeterSessionSource(type, time [, sourceGUID [, sourceCreatureID [, buf]]])`: one
/// source of the replay's session as `C_DamageMeter.GetCombatSessionSourceFromType` returns it.
fn get_damage_meter_session_source(lua: &Lua, args: MultiValue) -> mlua::Result<mlua::Table> {
    let list: Vec<Value> = args.iter().cloned().collect();
    let kind = crate::lua51::check_number(lua, &list, 1, "GetDamageMeterSessionSource")? as i64;
    let at = |i: usize| list.get(i).cloned().unwrap_or(Value::Nil);
    let guid = crate::damage_meter::guid_arg(&at(2));
    let creature = crate::damage_meter::creature_arg(lua, &at(3));
    let rows = meter_view(lua, &args, |view| {
        crate::damage_meter::tables::source(view, kind, guid.as_deref(), creature)
    });
    crate::damage_meter::tables::push_source(lua, &rows, at(4))
}

/// The unit's name: the log's, else the client's for its GUID (a player's from the name cache, a
/// creature's from the creature cache). A lookup only. Follows ClassicAPI's `replay/Names.cpp`.
fn unit_name(lua: &Lua, unit: &Unit) -> String {
    if !unit.name.is_empty() {
        return unit.name.clone();
    }
    if !unit.cached_name.is_empty() {
        return unit.cached_name.clone();
    }
    if unit.player {
        let guid = unit
            .guid
            .strip_prefix("Player-0-")
            .and_then(|hex| u64::from_str_radix(hex, 16).ok())
            .unwrap_or(0);
        if guid != 0 {
            let name =
                benilla_ui::script::live::ask(lua, &benilla_ui::script::PlayerNameQuery(guid));
            return name.flatten().unwrap_or_default();
        }
    } else if unit.creature_id != 0 {
        if let Some(record) = pfui_host::data_loads::creature_record(lua, unit.creature_id) {
            return record.name;
        }
    }
    String::new()
}

fn get_logs(lua: &Lua) -> mlua::Result<mlua::Table> {
    let out = lua.create_table()?;
    let logs = logs_dir().map(|dir| catalog::list(dir)).unwrap_or_default();
    for (i, log) in logs.iter().enumerate() {
        let t = lua.create_table()?;
        t.raw_set("name", log.name.as_str())?;
        t.raw_set("size", log.size as f64)?;
        t.raw_set("modified", log.modified as f64)?;
        t.raw_set("hasMovement", log.movement)?;
        out.raw_set(i + 1, t)?;
    }
    Ok(out)
}

fn get_encounters(lua: &Lua, name: &Value) -> mlua::Result<mlua::MultiValue> {
    let log = log_arg(lua, name, "Usage: C_CombatLogReplay.GetEncounters(logName)")?;
    let Some(dir) = logs_dir() else {
        return Ok(mlua::MultiValue::from_iter([Value::Nil]));
    };
    let now_size = catalog::size(&catalog::combat_path(dir, &log));
    let index = with(lua, |live| {
        let found = live.indexes.get(&log);
        // A log that grew since it was read (the one the game writes now) is read again.
        if found.is_none_or(|index| index.size != now_size) && !live.indexing.contains_key(&log) {
            let (dir, name) = (dir.clone(), log.clone());
            let job = std::thread::Builder::new()
                .name("combat log replay".into())
                .spawn(move || catalog::build(&dir, &name));
            if let Ok(job) = job {
                live.indexing.insert(log.clone(), job);
            }
        }
        live.indexes.get(&log).cloned()
    });
    let Some(index) = index.filter(|index| index.ok) else {
        return Ok(mlua::MultiValue::from_iter([Value::Nil]));
    };
    let out = lua.create_table()?;
    for (i, e) in index.encounters.iter().enumerate() {
        let t = lua.create_table()?;
        t.raw_set("encounterID", e.id)?;
        t.raw_set("encounterName", e.name.as_str())?;
        t.raw_set("difficultyID", e.difficulty)?;
        t.raw_set("groupSize", e.group_size)?;
        t.raw_set("mapID", e.map)?;
        if e.success >= 0 {
            t.raw_set("success", e.success != 0)?;
        }
        t.raw_set("startTime", seconds(e.start_ms - index.first_ms))?;
        t.raw_set("endTime", seconds(e.end_ms - index.first_ms))?;
        out.raw_set(i + 1, t)?;
    }
    Ok(mlua::MultiValue::from_iter([
        Value::Table(out),
        Value::Number(seconds(index.last_ms - index.first_ms)),
    ]))
}

fn load_replay(lua: &Lua, (name, from, to): (Value, Value, Value)) -> mlua::Result<bool> {
    const USAGE: &str = "Usage: C_CombatLogReplay.LoadReplay(logName, startTime, endTime)";
    let log = log_arg(lua, &name, USAGE)?;
    let (Some(from), Some(to)) = (number(lua, &from), number(lua, &to)) else {
        return Err(mlua::Error::runtime(USAGE));
    };
    let Some(dir) = logs_dir() else {
        return Ok(false);
    };
    // The times count from the log's first line, which its read found.
    let first_ms = with(lua, |live| {
        live.indexes
            .get(&log)
            .filter(|index| index.ok)
            .map(|index| index.first_ms)
    });
    let Some(first_ms) = first_ms else {
        return Ok(false);
    };
    let start_ms = first_ms + milliseconds(from);
    let end_ms = first_ms + milliseconds(to);
    if end_ms < start_ms {
        return Ok(false);
    }
    let facts = spell_facts();
    let (dir, job_log) = (dir.clone(), log.clone());
    let job = std::thread::Builder::new()
        .name("combat log replay load".into())
        .spawn(move || load::load(&dir, &job_log, start_ms, end_ms, &facts.interrupts));
    match job {
        Ok(job) => {
            with(lua, |live| live.loading = Some((log, job)));
            Ok(true)
        }
        Err(_) => Ok(false),
    }
}

fn get_replay_info(lua: &Lua) -> mlua::Result<Value> {
    let Some(r) = loaded(lua) else {
        return Ok(Value::Nil);
    };
    let t = lua.create_table()?;
    t.raw_set("logName", r.log.as_str())?;
    t.raw_set("startTime", seconds(r.start_ms - r.log_start_ms))?;
    t.raw_set("duration", seconds(r.end_ms - r.start_ms))?;
    t.raw_set("mapID", r.map)?;
    t.raw_set("hasMovement", r.movement)?;
    t.raw_set("firstUnitTime", seconds(i64::from(r.first_unit_ms)))?;
    t.raw_set("numUnits", r.units.len())?;
    Ok(Value::Table(t))
}

/// A unit's pet owner: the player that owned it when the movement file first gave its state. A
/// pet, a guardian or a totem comes into view owned; a creature a player charms later is first
/// seen without one. -1 for none.
fn pet_owner(r: &Recording, unit: &Unit) -> i32 {
    let Some((_, state)) = unit.states.first() else {
        return -1;
    };
    let owner = state.owner;
    if owner >= 0 && r.units.get(owner as usize).is_some_and(|o| o.player) {
        owner
    } else {
        -1
    }
}

fn get_units(lua: &Lua) -> mlua::Result<mlua::Table> {
    let out = lua.create_table()?;
    let Some(r) = loaded(lua) else {
        return Ok(out);
    };
    for (i, unit) in r.units.iter().enumerate() {
        let t = lua.create_table()?;
        t.raw_set("guid", unit.guid.as_str())?;
        let name = unit_name(lua, unit);
        if !name.is_empty() {
            t.raw_set("name", name)?;
        }
        t.raw_set("isPlayer", unit.player)?;
        if unit.creature_id != 0 {
            t.raw_set("creatureID", unit.creature_id)?;
        }
        let owner = pet_owner(&r, unit);
        if owner >= 0 {
            t.raw_set("petOwnerIndex", owner + 1)?;
        }
        out.raw_set(i + 1, t)?;
    }
    Ok(out)
}

/// Installs `C_CombatLogReplay`.
pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    let api: mlua::Table = match g.get::<Value>("C_CombatLogReplay")? {
        Value::Table(t) => t,
        _ => {
            let t = lua.create_table()?;
            g.set("C_CombatLogReplay", t.clone())?;
            t
        }
    };
    api.set("GetLogs", lua.create_function(|lua, ()| get_logs(lua))?)?;
    api.set(
        "GetEncounters",
        lua.create_function(|lua, name: Value| get_encounters(lua, &name))?,
    )?;
    api.set("LoadReplay", lua.create_function(load_replay)?)?;
    api.set(
        "GetReplayInfo",
        lua.create_function(|lua, ()| get_replay_info(lua))?,
    )?;
    api.set("GetUnits", lua.create_function(|lua, ()| get_units(lua))?)?;
    api.set(
        "GetDamageMeterSession",
        lua.create_function(get_damage_meter_session)?,
    )?;
    api.set(
        "GetDamageMeterSessionSource",
        lua.create_function(get_damage_meter_session_source)?,
    )?;
    getters::install(lua, &api)?;
    Ok(())
}
