//! `C_Reputation` and `GetFactionInfoByID`: any `Faction.dbc` record read as ClassicAPI's
//! `ReadFactionData` reads it ([`FactionRecord`]), by id or by the stock list's index
//! ([`faction_at`]), with the header array's flags.
//!
//! Follows ClassicAPI's `faction/Info.cpp`.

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
    })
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
    lua.globals().set("C_Reputation", namespace)
}
