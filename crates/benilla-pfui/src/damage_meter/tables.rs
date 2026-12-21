//! The `C_DamageMeter` tables, as the 3.80.2 client builds them, with retail's field names. 1.12
//! has no specializations, so `specIconID` is 0, and no avoidable-spell list, so `isAvoidable` is
//! false.
//!
//! Numbers: durations are whole seconds, nil for none; a source's `amountPerSecond` is its amount
//! over those whole seconds (0 under a second), a line's over the exact seconds, both 0 for
//! Interrupts, Dispels and Deaths; `deathTimeSeconds` is the whole seconds from the session's
//! start, -1 in Overall.
//!
//! Refill (a ClassicAPI extension): with a caller's table the session or source is written into
//! it, every nested table already there refilled in place, the entries past the new end and the
//! optional fields a source lacks set to nil.
//!
//! The tables are built in two steps: [`session`] and [`source`] read the meter into owned rows
//! while its lock is held, and the `push_` functions write them to Lua after it is let go.
//!
//! Follows ClassicAPI's `damagemeter/Tables.cpp`.

use std::collections::BTreeMap;

use mlua::{Lua, Table, Value};

use super::totals::{
    details_of, storage_of, Details as Kind, MeterUnit, Source, View, DISPLAY_ALLY, DISPLAY_ENEMY,
    DISPLAY_NONE, STORAGE_DEATHS, TYPE_DEATHS, TYPE_DISPELS, TYPE_INTERRUPTS,
};

/// A creature has a creature ID; a player or a pet is keyed by its GUID.
fn player_like(u: &MeterUnit) -> bool {
    u.creature_id == 0
}

fn has_per_second(kind: i64) -> bool {
    !matches!(kind, TYPE_INTERRUPTS | TYPE_DISPELS | TYPE_DEATHS)
}

fn whole_seconds(view: &View) -> i64 {
    view.duration_ms / 1000
}

fn source_per_second(amount: f64, view: &View, kind: i64) -> f64 {
    let seconds = whole_seconds(view);
    if has_per_second(kind) && seconds > 0 {
        amount / seconds as f64
    } else {
        0.0
    }
}

fn line_per_second(amount: f64, view: &View, kind: i64) -> f64 {
    if has_per_second(kind) && view.duration_ms > 0 {
        amount / (view.duration_ms as f64 * 0.001)
    } else {
        0.0
    }
}

fn classification_of(u: &MeterUnit) -> String {
    if player_like(u) {
        String::new()
    } else {
        u.classification.clone()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct DetailsRow {
    unit_name: String,
    unit_class_filename: String,
    classification: String,
    is_pet: bool,
    is_mob: bool,
    amount: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct LineRow {
    pub spell_id: u32,
    pub amount: f64,
    per_second: f64,
    pub creature_name: String,
    overkill: f64,
    pub deadly: bool,
    details: DetailsRow,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct SourceRow {
    pub guid: Option<String>,
    pub creature_id: Option<u32>,
    pub name: String,
    class_filename: String,
    pub total: f64,
    pub per_second: f64,
    is_local_player: bool,
    pub death_recap_id: i64,
    pub death_time_seconds: f64,
    classification: String,
    pub display: i64,
    faction_group: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct SessionRows {
    pub sources: Vec<SourceRow>,
    pub max: f64,
    pub total: f64,
    pub duration_seconds: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct SourceRows {
    pub lines: Vec<LineRow>,
    pub max: f64,
    pub total: f64,
}

/// The sources in rank order: the most first, then by name; deaths in the order they came.
fn ranked<'a>(view: &View<'a>, kind: i64) -> Vec<&'a Source> {
    let (Some(totals), Some(storage)) = (view.totals, storage_of(kind)) else {
        return Vec::new();
    };
    if storage == STORAGE_DEATHS {
        return totals.deaths.iter().collect();
    }
    let mut out: Vec<&Source> = totals.storages[storage].values().collect();
    out.sort_by(|a, b| {
        b.total
            .partial_cmp(&a.total)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.unit.name.cmp(&b.unit.name))
    });
    out
}

fn attacker_details(attacker: &MeterUnit, source_is_pet: bool, amount: f64) -> DetailsRow {
    DetailsRow {
        unit_name: attacker.name.clone(),
        unit_class_filename: attacker.class_filename.clone(),
        classification: classification_of(attacker),
        is_pet: source_is_pet,
        is_mob: !player_like(attacker),
        amount,
    }
}

/// A source's lines by the type's kind. `by_guid`: the source was asked for by its GUID, when
/// 3.80.2's EnemyDamageTaken lines carry no `amountPerSecond` and no class.
fn lines(source: &Source, view: &View, kind: i64, by_guid: bool) -> Vec<LineRow> {
    let mut out = Vec::new();
    match details_of(kind) {
        Kind::SpellCasted => {
            for (key, spell) in &source.spells {
                out.push(LineRow {
                    spell_id: key.spell_id,
                    amount: spell.amount,
                    per_second: line_per_second(spell.amount, view, kind),
                    creature_name: key.creature_name.clone(),
                    ..LineRow::default()
                });
            }
        }
        Kind::UnitSpecificSpellCasted => {
            for (key, spell) in &source.spells {
                for target in spell.targets.values() {
                    out.push(LineRow {
                        spell_id: key.spell_id,
                        amount: target.amount,
                        per_second: line_per_second(target.amount, view, kind),
                        details: attacker_details(&target.unit, source.unit.is_pet, target.amount),
                        ..LineRow::default()
                    });
                }
            }
        }
        Kind::SpellAffected => {
            for (key, spell) in &source.spells {
                out.push(LineRow {
                    spell_id: key.spell_id,
                    amount: spell.amount,
                    ..LineRow::default()
                });
            }
        }
        Kind::Deaths => {
            for hit in &source.hits {
                if hit.attacker.unit.key == 0 {
                    continue;
                }
                out.push(LineRow {
                    spell_id: hit.spell_id,
                    amount: hit.amount,
                    overkill: hit.overkill,
                    deadly: hit.deadly,
                    details: DetailsRow {
                        unit_name: hit.attacker.unit.name.clone(),
                        ..DetailsRow::default()
                    },
                    ..LineRow::default()
                });
            }
        }
        Kind::EnemyDamageTaken => {
            let mut attackers: BTreeMap<u64, (&MeterUnit, f64)> = BTreeMap::new();
            for spell in source.spells.values() {
                for (unit_key, target) in &spell.targets {
                    let a = attackers.entry(*unit_key).or_insert((&target.unit, 0.0));
                    a.0 = &target.unit;
                    a.1 += target.amount;
                }
            }
            for (unit, amount) in attackers.into_values() {
                let mut line = LineRow {
                    amount,
                    details: DetailsRow {
                        unit_name: unit.name.clone(),
                        ..DetailsRow::default()
                    },
                    ..LineRow::default()
                };
                if !by_guid {
                    line.per_second = line_per_second(amount, view, kind);
                    line.details.unit_class_filename = unit.class_filename.clone();
                }
                out.push(line);
            }
        }
    }
    // A stable sort, the most first, as `std::stable_sort` keeps the key order of ties.
    out.sort_by(|a, b| {
        b.amount
            .partial_cmp(&a.amount)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    out
}

fn matches(u: &MeterUnit, by_guid: bool, guid: &str, creature_id: u32) -> bool {
    if by_guid {
        u.guid == guid
    } else {
        u.creature_id == creature_id
    }
}

/// The source a `SourceFrom*` call names: by GUID, else by creature ID, else none; a death, the
/// unit's latest in the view.
fn find_source<'a>(
    view: &View<'a>,
    kind: i64,
    by_guid: bool,
    guid: &str,
    creature_id: u32,
) -> Option<&'a Source> {
    let (totals, storage) = (view.totals?, storage_of(kind)?);
    if !by_guid && creature_id == 0 {
        return None;
    }
    if storage == STORAGE_DEATHS {
        return totals
            .deaths
            .iter()
            .rev()
            .find(|d| matches(&d.unit, by_guid, guid, creature_id));
    }
    // In key order, as the DLL's map walk.
    totals.storages[storage]
        .values()
        .find(|s| matches(&s.unit, by_guid, guid, creature_id))
}

fn death_time_seconds(source: &Source, view: &View) -> f64 {
    if !view.timed_deaths {
        return -1.0;
    }
    let ms = (source.death_ms - view.start_ms).max(0);
    (ms / 1000) as f64
}

fn display_type(u: &MeterUnit) -> i64 {
    if !player_like(u) {
        DISPLAY_NONE
    } else if u.ally {
        DISPLAY_ALLY
    } else if u.enemy {
        DISPLAY_ENEMY
    } else {
        DISPLAY_NONE
    }
}

fn source_row(source: &Source, view: &View, kind: i64) -> SourceRow {
    let u = &source.unit;
    let player_like = player_like(u);
    let deaths = kind == TYPE_DEATHS;
    let display = display_type(u);
    SourceRow {
        guid: (player_like && !u.guid.is_empty()).then(|| u.guid.clone()),
        creature_id: (u.creature_id != 0).then_some(u.creature_id),
        name: u.name.clone(),
        class_filename: if player_like {
            u.class_filename.clone()
        } else {
            String::new()
        },
        total: source.total,
        per_second: source_per_second(source.total, view, kind),
        is_local_player: player_like && u.is_local_player,
        death_recap_id: if deaths { source.death_recap_id } else { 0 },
        death_time_seconds: if deaths {
            death_time_seconds(source, view)
        } else {
            0.0
        },
        classification: classification_of(u),
        display,
        faction_group: (display == DISPLAY_ENEMY && !u.faction_group.is_empty())
            .then(|| u.faction_group.clone()),
    }
}

/// `GetCombatSessionFrom*`'s rows.
pub(crate) fn session(view: &View, kind: i64) -> SessionRows {
    let sources = ranked(view, kind);
    SessionRows {
        max: sources.first().map_or(0.0, |s| s.total),
        total: sources.iter().map(|s| s.total).sum(),
        sources: sources.iter().map(|s| source_row(s, view, kind)).collect(),
        duration_seconds: (view.duration_ms > 0).then(|| whole_seconds(view)),
    }
}

/// `GetCombatSessionSourceFrom*`'s rows.
pub(crate) fn source(view: &View, kind: i64, guid: Option<&str>, creature_id: u32) -> SourceRows {
    let guid = guid.filter(|g| !g.is_empty());
    let by_guid = guid.is_some();
    let lines = find_source(view, kind, by_guid, guid.unwrap_or(""), creature_id)
        .map(|s| lines(s, view, kind, by_guid))
        .unwrap_or_default();
    SourceRows {
        max: lines.first().map_or(0.0, |l| l.amount),
        total: lines.iter().map(|l| l.amount).sum(),
        lines,
    }
}

/// The result table: the caller's when it is a table (a refill), else a new one.
fn open_result(lua: &Lua, buf: Value) -> mlua::Result<(Table, bool)> {
    match buf {
        Value::Table(t) => Ok((t, true)),
        _ => Ok((lua.create_table()?, false)),
    }
}

/// `t[key]`: the table already there when refilling, else a new one.
fn open_field(lua: &Lua, t: &Table, key: &str, refill: bool) -> mlua::Result<Table> {
    if refill {
        if let Value::Table(inner) = t.raw_get::<Value>(key)? {
            return Ok(inner);
        }
    }
    let inner = lua.create_table()?;
    t.raw_set(key, inner.clone())?;
    Ok(inner)
}

/// `t[i]`: the table already there when refilling, else a new one.
fn open_element(lua: &Lua, t: &Table, i: usize, refill: bool) -> mlua::Result<Table> {
    if refill {
        if let Value::Table(inner) = t.raw_get::<Value>(i)? {
            return Ok(inner);
        }
    }
    let inner = lua.create_table()?;
    t.raw_set(i, inner.clone())?;
    Ok(inner)
}

/// Clears the array part from `from` on.
fn clear_from(t: &Table, from: usize) -> mlua::Result<()> {
    let mut i = from;
    while !matches!(t.raw_get::<Value>(i)?, Value::Nil) {
        t.raw_set(i, Value::Nil)?;
        i += 1;
    }
    Ok(())
}

fn set_optional<V: mlua::IntoLua>(
    t: &Table,
    key: &str,
    value: Option<V>,
    refill: bool,
) -> mlua::Result<()> {
    match value {
        Some(v) => t.raw_set(key, v),
        None if refill => t.raw_set(key, Value::Nil),
        None => Ok(()),
    }
}

fn fill_source(t: &Table, s: &SourceRow, refill: bool) -> mlua::Result<()> {
    set_optional(t, "sourceGUID", s.guid.clone(), refill)?;
    set_optional(t, "sourceCreatureID", s.creature_id, refill)?;
    t.raw_set("name", s.name.as_str())?;
    t.raw_set("classFilename", s.class_filename.as_str())?;
    t.raw_set("specIconID", 0)?;
    t.raw_set("totalAmount", s.total)?;
    t.raw_set("amountPerSecond", s.per_second)?;
    t.raw_set("isLocalPlayer", s.is_local_player)?;
    t.raw_set("deathRecapID", s.death_recap_id)?;
    t.raw_set("deathTimeSeconds", s.death_time_seconds)?;
    t.raw_set("classification", s.classification.as_str())?;
    t.raw_set("sourceDisplayType", s.display)?;
    set_optional(t, "factionGroup", s.faction_group.clone(), refill)
}

fn fill_line(lua: &Lua, t: &Table, line: &LineRow, refill: bool) -> mlua::Result<()> {
    t.raw_set("spellID", line.spell_id)?;
    t.raw_set("totalAmount", line.amount)?;
    t.raw_set("amountPerSecond", line.per_second)?;
    t.raw_set("creatureName", line.creature_name.as_str())?;
    t.raw_set("overkillAmount", line.overkill)?;
    t.raw_set("isAvoidable", false)?;
    t.raw_set("isDeadly", line.deadly)?;
    let d = open_field(lua, t, "combatSpellDetails", refill)?;
    d.raw_set("unitName", line.details.unit_name.as_str())?;
    d.raw_set(
        "unitClassFilename",
        line.details.unit_class_filename.as_str(),
    )?;
    d.raw_set("classification", line.details.classification.as_str())?;
    d.raw_set("isPet", line.details.is_pet)?;
    d.raw_set("isMob", line.details.is_mob)?;
    d.raw_set("amount", line.details.amount)?;
    d.raw_set("specIconID", 0)
}

pub(crate) fn push_session(lua: &Lua, rows: &SessionRows, buf: Value) -> mlua::Result<Table> {
    let (t, refill) = open_result(lua, buf)?;
    let sources = open_field(lua, &t, "combatSources", refill)?;
    for (i, s) in rows.sources.iter().enumerate() {
        let e = open_element(lua, &sources, i + 1, refill)?;
        fill_source(&e, s, refill)?;
    }
    if refill {
        clear_from(&sources, rows.sources.len() + 1)?;
    }
    t.raw_set("maxAmount", rows.max)?;
    t.raw_set("totalAmount", rows.total)?;
    set_optional(&t, "durationSeconds", rows.duration_seconds, refill)?;
    Ok(t)
}

pub(crate) fn push_source(lua: &Lua, rows: &SourceRows, buf: Value) -> mlua::Result<Table> {
    let (t, refill) = open_result(lua, buf)?;
    let spells = open_field(lua, &t, "combatSpells", refill)?;
    for (i, line) in rows.lines.iter().enumerate() {
        let e = open_element(lua, &spells, i + 1, refill)?;
        fill_line(lua, &e, line, refill)?;
    }
    if refill {
        clear_from(&spells, rows.lines.len() + 1)?;
    }
    t.raw_set("maxAmount", rows.max)?;
    t.raw_set("totalAmount", rows.total)?;
    Ok(t)
}

/// `GetAvailableCombatSessions`: each session's ID, name and whole seconds, oldest first.
pub(super) fn available_sessions(
    lua: &Lua,
    sessions: &[(u32, String, i64)],
) -> mlua::Result<Table> {
    let out = lua.create_table()?;
    for (i, (id, name, ms)) in sessions.iter().enumerate() {
        let t = lua.create_table()?;
        t.raw_set("sessionID", *id)?;
        t.raw_set("name", name.as_str())?;
        if *ms > 0 {
            t.raw_set("durationSeconds", ms / 1000)?;
        }
        out.raw_set(i + 1, t)?;
    }
    Ok(out)
}
