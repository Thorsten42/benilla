//! `C_Reputation` and `GetFactionInfoByID`: any `Faction.dbc` record read as ClassicAPI's
//! `ReadFactionData` reads it ([`FactionRecord`]), by id or by the stock list's index
//! ([`faction_at`]), with the header array's flags.
//!
//! Follows ClassicAPI's `faction/Info.cpp` and `faction/StandingChanged.cpp`.

use super::{faction_at, is_header_key, Model};
use mlua::{Lua, MultiValue, Table, Value};

/// One `Faction.dbc` record as ClassicAPI's `ReadFactionData` reads it: any record, a header or a
/// faction the player has no slot for too, with the slot's flags when its list index has one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FactionRecord {
    pub faction_id: u32,
    /// `RepListIndex`, -1 for none.
    pub rep_list_index: i32,
    /// The localized name and description, "" for none.
    pub name: String,
    pub description: String,
    /// The engine's band, 1..=8, and its bounds.
    pub reaction: u8,
    pub threshold: i32,
    pub next_threshold: i32,
    /// `GetFactionStanding`: the base plus the slot's wire standing, 0 without a slot.
    pub standing: i32,
    /// The slot's flag `0x02`, and `standing >= -3000` with flag `0x10` clear; false without a
    /// slot.
    pub at_war: bool,
    pub can_toggle_at_war: bool,
    /// `ParentFactionID` (`+0x48`), 0 for a top-level record.
    pub parent_id: u32,
    /// The slot's flag `0x20`, the "Inactive" bucket; false without a slot.
    pub inactive: bool,
}

/// What [`FactionRecord`] the lent host reads for a `Faction.dbc` id at the call; `None` for no
/// record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FactionRecordQuery(pub u32);

impl crate::script::live::LiveQuery for FactionRecordQuery {
    type Answer = Option<FactionRecord>;
}

/// `ReadFactionData`: the record for a positive id, from the lent host, else from the snapshot's
/// row for it.
fn record(lua: &Lua, model: &Model, faction: i64) -> Option<FactionRecord> {
    let id = u32::try_from(faction).ok().filter(|&f| f != 0)?;
    if let Some(answer) = crate::script::live::ask(lua, &FactionRecordQuery(id)) {
        return answer;
    }
    let e = super::entry_of(model, faction)?;
    Some(FactionRecord {
        faction_id: e.faction_id,
        rep_list_index: i32::try_from(e.rep_list_id).unwrap_or(-1),
        name: e.name.clone(),
        description: e.description.clone(),
        reaction: e.standing_id,
        threshold: e.bar_min,
        next_threshold: e.bar_max,
        standing: e.standing,
        at_war: e.at_war,
        can_toggle_at_war: e.can_toggle_at_war,
        parent_id: e.parent_id,
        inactive: e.inactive,
    })
}

/// `RepSlotForFaction`: the record's list index when it is a slot (0..64).
fn rep_slot(d: &FactionRecord) -> Option<u32> {
    u32::try_from(d.rep_list_index)
        .ok()
        .filter(|&slot| slot < 64)
}

/// The displayed list's faction at a 1-based index: `None` past the rows (the resolver's bound),
/// else the row's id, a header's 0 or -1 included.
fn row_faction(model: &Model, index: i64) -> Option<i64> {
    let at = usize::try_from(index.checked_sub(1)?).ok()?;
    model.reputation_rows.get(at).map(|row| row.faction)
}

/// The watched slot at the call (`[info + watched]`), `None` for none.
fn watched(lua: &Lua, model: &Model) -> Option<u32> {
    super::read_faction(lua, model, super::FactionQuery::Watched).watched
}

/// A record's place in the displayed list's header array: `(isHeader, isCollapsed)`.
fn header(model: &Model, faction: u32) -> (bool, bool) {
    let key = i64::from(faction);
    let is_header = is_header_key(model, key);
    (
        is_header,
        is_header && model.reputation_collapsed.contains(&key),
    )
}

/// The DLL's `IsNumber` check and `(int)` truncation of argument 1, else its usage error.
fn number_arg(lua: &Lua, value: Value, usage: &str) -> mlua::Result<i64> {
    match lua.coerce_number(value)? {
        Some(n) => Ok(i64::from(super::binding_abi::ftol(n))),
        None => Err(mlua::Error::RuntimeError(usage.into())),
    }
}

fn data(lua: &Lua, d: &FactionRecord, model: &Model, watched: Option<u32>) -> mlua::Result<Table> {
    let (is_header, collapsed) = header(model, d.faction_id);
    let data = lua.create_table()?;
    data.set("factionID", d.faction_id)?;
    data.set("name", d.name.as_str())?;
    data.set("description", d.description.as_str())?;
    data.set("reaction", d.reaction)?;
    data.set("currentReactionThreshold", d.threshold)?;
    data.set("nextReactionThreshold", d.next_threshold)?;
    data.set("currentStanding", d.standing)?;
    data.set("atWarWith", d.at_war)?;
    data.set("canToggleAtWar", d.can_toggle_at_war)?;
    data.set("isHeader", is_header)?;
    data.set("isCollapsed", collapsed)?;
    data.set("isWatched", is_watched(d, watched))?;
    data.set("canSetInactive", !is_header && d.rep_list_index >= 0)?;
    for name in [
        "isHeaderWithRep",
        "isChild",
        "hasBonusRepGain",
        "isAccountWide",
    ] {
        data.set(name, false)?;
    }
    Ok(data)
}

fn is_watched(d: &FactionRecord, watched: Option<u32>) -> bool {
    d.rep_list_index >= 0 && u32::try_from(d.rep_list_index).ok() == watched
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    let namespace = lua.create_table()?;
    namespace.set(
        "GetFactionDataByIndex",
        lua.create_function(|lua, index: Value| {
            let usage = "Usage: C_Reputation.GetFactionDataByIndex(factionSortIndex)";
            let index = number_arg(lua, index, usage)?;
            let model = lua.app_data_ref::<Model>().expect("model");
            let faction = usize::try_from(index).map_or(0, |i| faction_at(&model, i));
            let watched = watched(lua, &model);
            record(lua, &model, faction)
                .map(|d| data(lua, &d, &model, watched))
                .transpose()
        })?,
    )?;
    namespace.set(
        "GetWatchedFactionData",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model");
            let read = super::read_faction(lua, &model, super::FactionQuery::Watched);
            let Some(entry) = read.entry else {
                return Ok(None);
            };
            let Some(d) = record(lua, &model, i64::from(entry.faction_id)) else {
                return Ok(None);
            };
            let table = data(lua, &d, &model, Some(entry.rep_list_id))?;
            table.set("isWatched", true)?;
            Ok(Some(table))
        })?,
    )?;
    // The eleven GetFactionInfo values of any named `Faction.dbc` record: a faction the player has
    // not met reads its standing 0, a header its header and fold flags.
    lua.globals().set(
        "GetFactionInfoByID",
        lua.create_function(|lua, id: Value| {
            use super::binding_abi::flag;
            use Value::Integer;
            let id = number_arg(lua, id, "Usage: GetFactionInfoByID(factionID)")?;
            let model = lua.app_data_ref::<Model>().expect("model");
            let Some(d) = record(lua, &model, id).filter(|d| !d.name.is_empty()) else {
                return Ok(MultiValue::new());
            };
            let (is_header, collapsed) = header(&model, d.faction_id);
            let watched = watched(lua, &model);
            Ok(MultiValue::from_vec(vec![
                Value::String(lua.create_string(&d.name)?),
                Value::String(lua.create_string(&d.description)?),
                Integer(i64::from(d.reaction)),
                Integer(i64::from(d.threshold)),
                Integer(i64::from(d.next_threshold)),
                Integer(i64::from(d.standing)),
                flag(d.at_war),
                flag(d.can_toggle_at_war),
                flag(is_header),
                flag(collapsed),
                flag(is_watched(&d, watched)),
            ]))
        })?,
    )?;
    install_by_id(lua, &namespace)?;
    lua.globals().set("C_Reputation", namespace)
}

/// The ID-keyed half of `faction/Info.cpp`, and the stock index verbs mirrored into the namespace.
fn install_by_id(lua: &Lua, namespace: &Table) -> mlua::Result<()> {
    let g = lua.globals();
    // GetFactionIDByIndex(index): the row's faction, 0 for a header row, nil past the rows.
    g.set(
        "GetFactionIDByIndex",
        lua.create_function(|lua, index: Value| {
            let index = number_arg(lua, index, "Usage: GetFactionIDByIndex(factionIndex)")?;
            let model = lua.app_data_ref::<Model>().expect("model");
            // Past the rows: nothing at all (`return 0`).
            Ok(match row_faction(&model, index) {
                Some(faction) => MultiValue::from_vec(vec![Value::Integer(faction.max(0))]),
                None => MultiValue::new(),
            })
        })?,
    )?;
    // GetFactionParentID(factionID): the record's parent, 0 at the top, nil for no record.
    g.set(
        "GetFactionParentID",
        lua.create_function(|lua, id: Value| {
            let id = number_arg(lua, id, "Usage: GetFactionParentID(factionID)")?;
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(match record(lua, &model, id) {
                Some(d) => MultiValue::from_vec(vec![Value::Integer(i64::from(d.parent_id))]),
                None => MultiValue::new(),
            })
        })?,
    )?;
    namespace.set(
        "GetFactionDataByID",
        lua.create_function(|lua, id: Value| {
            let id = number_arg(lua, id, "Usage: C_Reputation.GetFactionDataByID(factionID)")?;
            let model = lua.app_data_ref::<Model>().expect("model");
            let watched = watched(lua, &model);
            record(lua, &model, id)
                .map(|d| data(lua, &d, &model, watched))
                .transpose()
        })?,
    )?;
    // GetFactionStandings(): { [factionID] = standing } over every faction with a slot.
    namespace.set(
        "GetFactionStandings",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model");
            let out = lua.create_table()?;
            for entry in &model.reputation.entries {
                if entry.rep_list_id >= 64 || entry.faction_id == 0 {
                    continue;
                }
                let standing = super::read_entry(lua, &model, i64::from(entry.faction_id))
                    .entry
                    .map_or(entry.standing, |e| e.standing);
                out.raw_set(entry.faction_id, standing)?;
            }
            Ok(out)
        })?,
    )?;
    // IsFactionActive(index) / IsFactionActiveByID(id): a slot not filed under Inactive; false for
    // a header, a row past the list or a faction with no slot.
    let active = |lua: &Lua, model: &Model, faction: i64| -> bool {
        record(lua, model, faction).is_some_and(|d| rep_slot(&d).is_some() && !d.inactive)
    };
    namespace.set(
        "IsFactionActive",
        lua.create_function(move |lua, index: Value| {
            let usage = "Usage: C_Reputation.IsFactionActive(factionSortIndex)";
            let index = number_arg(lua, index, usage)?;
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(active(lua, &model, row_faction(&model, index).unwrap_or(0)))
        })?,
    )?;
    namespace.set(
        "IsFactionActiveByID",
        lua.create_function(move |lua, id: Value| {
            let id = number_arg(
                lua,
                id,
                "Usage: C_Reputation.IsFactionActiveByID(factionID)",
            )?;
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(active(lua, &model, id))
        })?,
    )?;
    // SetFactionInactiveByID / SetFactionActiveByID: the stock setter's body for the id.
    for (name, usage, inactive) in [
        (
            "SetFactionInactiveByID",
            "Usage: C_Reputation.SetFactionInactiveByID(factionID)",
            true,
        ),
        (
            "SetFactionActiveByID",
            "Usage: C_Reputation.SetFactionActiveByID(factionID)",
            false,
        ),
    ] {
        namespace.set(
            name,
            lua.create_function(move |lua, id: Value| {
                let id = number_arg(lua, id, usage)?;
                if id <= 0 {
                    return Ok(());
                }
                super::set_inactive_of(lua, id, inactive)
            })?,
        )?;
    }
    namespace.set(
        "ToggleFactionAtWarByID",
        lua.create_function(|lua, id: Value| {
            let id = number_arg(
                lua,
                id,
                "Usage: C_Reputation.ToggleFactionAtWarByID(factionID)",
            )?;
            if id <= 0 {
                return Ok(());
            }
            super::toggle_at_war_of(lua, id)
        })?,
    )?;
    // SetSelectedFactionByID(id): the selection is a faction id already; 0 clears it.
    namespace.set(
        "SetSelectedFactionByID",
        lua.create_function(|lua, id: Value| {
            let id = number_arg(
                lua,
                id,
                "Usage: C_Reputation.SetSelectedFactionByID(factionID)",
            )?;
            if id >= 0 {
                lua.app_data_mut::<Model>()
                    .expect("model")
                    .reputation_selected = id;
            }
            Ok(())
        })?,
    )?;
    // SetWatchedFactionByID(id): the inner setter, the record's slot or -1; 0 clears.
    namespace.set(
        "SetWatchedFactionByID",
        lua.create_function(|lua, id: Value| {
            let id = number_arg(
                lua,
                id,
                "Usage: C_Reputation.SetWatchedFactionByID(factionID)",
            )?;
            if id < 0 {
                return Ok(());
            }
            let slot = {
                let model = lua.app_data_ref::<Model>().expect("model");
                record(lua, &model, id)
                    .and_then(|d| rep_slot(&d))
                    .map_or(-1, |slot| slot as i32)
            };
            super::submit(lua, super::ReputationCall::Watch(slot))
        })?,
    )?;
    // GetLastStandingChange() → factionID, newStanding, delta inside FACTION_STANDING_CHANGED.
    namespace.set(
        "GetLastStandingChange",
        lua.create_function(|lua, ()| {
            Ok(
                match crate::script::pfui_host::items::state_events::last_standing_change(lua) {
                    Some((faction, standing, delta)) => MultiValue::from_vec(vec![
                        Value::Integer(i64::from(faction)),
                        Value::Integer(i64::from(standing)),
                        Value::Integer(i64::from(delta)),
                    ]),
                    None => MultiValue::new(),
                },
            )
        })?,
    )?;
    // The stock index verbs, the engine's own handlers, under the namespace.
    for (field, stock) in [
        ("IsFactionInactive", "IsFactionInactive"),
        ("SetFactionInactive", "SetFactionInactive"),
        ("ToggleFactionAtWar", "FactionToggleAtWar"),
        ("SetSelectedFaction", "SetSelectedFaction"),
    ] {
        namespace.set(field, g.get::<mlua::Function>(stock)?)?;
    }
    // SetFactionActive(factionSortIndex, setActive): both ways through the engine's setter, where
    // the stock global of the name reads the index alone and always makes the faction active.
    namespace.set(
        "SetFactionActive",
        lua.create_function(|lua, (index, active): (Value, Value)| {
            use crate::script::pfui_host::client_errors::{bool_arg, index_arg};
            let usage = "C_Reputation.SetFactionActive(factionSortIndex, setActive)";
            let index = index_arg(lua, index, 1, usage)?;
            let active = bool_arg(&active, 2, usage)?;
            let faction = {
                let model = lua.app_data_ref::<Model>().expect("model");
                faction_at(&model, index as usize + 1)
            };
            if faction == 0 {
                return Ok(());
            }
            super::set_inactive_of(lua, faction, !active)
        })?,
    )?;
    Ok(())
}
