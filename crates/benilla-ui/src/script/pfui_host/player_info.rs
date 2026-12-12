//! `C_PlayerInfo`'s GUID classifiers and the player's display. `GUIDIsPlayer`, `GUIDIsCreature`,
//! `GUIDIsPet` and `GUIDIsGameObject` read a GUID string (`0x` and 8 or 16 hex digits) by its high
//! word's prefix, false for anything else, never an error. `GetDisplayID` and
//! `GetNativeDisplayID` read the active player's `UNIT_FIELD_DISPLAYID` and
//! `UNIT_FIELD_NATIVEDISPLAYID` at the call, 0 with no player; `IsDisplayRaceNative` is false with
//! no player, true for a display with no dressed extra record (a creature's, such as a form's),
//! and else whether the extra record's race is the player's.
//!
//! Follows ClassicAPI's `guid/PlayerInfo.cpp`, `player/Display.cpp`.

use std::collections::BTreeMap;

use mlua::{Lua, Table, Value};

use crate::script::live::{ask, LiveQuery};

/// The active player's display fields as they stand at the call: `UNIT_FIELD_DISPLAYID`,
/// `UNIT_FIELD_NATIVEDISPLAYID` and the race byte of `UNIT_FIELD_BYTES_0`; `None` with no active
/// player held.
#[derive(Clone, Copy, Debug)]
pub struct PlayerDisplayQuery;

/// [`PlayerDisplayQuery`]'s answer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlayerDisplay {
    pub display_id: u32,
    pub native_display_id: u32,
    pub race: u32,
}

impl LiveQuery for PlayerDisplayQuery {
    type Answer = Option<PlayerDisplay>;
}

fn player_display(lua: &Lua) -> Option<PlayerDisplay> {
    ask(lua, &PlayerDisplayQuery).flatten()
}

/// `CreatureDisplayInfo.dbc` ID to the race of its dressed extra record, as the creature catalog
/// reads it.
struct DisplayRaces(BTreeMap<u32, u32>);

/// `Guid::Type`, by the GUID's high 16 bits.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Prefix {
    Player = 0x0000,
    Creature = 0xF130,
    Pet = 0xF140,
    GameObject = 0xF110,
}

/// `TestType`: a string that parses as a GUID other than 0 and carries `expected`'s prefix.
fn is_type(value: &Value, expected: Prefix) -> bool {
    let Value::String(text) = value else {
        return false;
    };
    super::guid_events::parse_guid(&text.to_string_lossy())
        .is_some_and(|guid| (guid >> 48) as u16 == expected as u16)
}

/// The classifiers and the display getters, into `C_PlayerInfo`.
pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    let api = namespace(lua)?;
    for (name, prefix) in [
        ("GUIDIsPlayer", Prefix::Player),
        ("GUIDIsCreature", Prefix::Creature),
        ("GUIDIsPet", Prefix::Pet),
        ("GUIDIsGameObject", Prefix::GameObject),
    ] {
        api.set(
            name,
            lua.create_function(move |_, guid: Value| Ok(is_type(&guid, prefix)))?,
        )?;
    }
    api.set(
        "GetDisplayID",
        lua.create_function(|lua, ()| Ok(player_display(lua).map_or(0, |p| p.display_id)))?,
    )?;
    api.set(
        "GetNativeDisplayID",
        lua.create_function(|lua, ()| Ok(player_display(lua).map_or(0, |p| p.native_display_id)))?,
    )?;
    api.set(
        "IsDisplayRaceNative",
        lua.create_function(|lua, ()| {
            let Some(player) = player_display(lua) else {
                return Ok(false);
            };
            let race = lua
                .app_data_ref::<DisplayRaces>()
                .and_then(|races| races.0.get(&player.display_id).copied());
            Ok(race.is_none_or(|race| race == player.race))
        })?,
    )
}

/// The creature catalog's display races, for `IsDisplayRaceNative`.
pub fn install_display_races(lua: &Lua, races: BTreeMap<u32, u32>) -> mlua::Result<()> {
    lua.set_app_data(DisplayRaces(races));
    Ok(())
}

fn namespace(lua: &Lua) -> mlua::Result<Table> {
    match lua.globals().get::<Value>("C_PlayerInfo")? {
        Value::Table(table) => Ok(table),
        _ => {
            let table = lua.create_table()?;
            lua.globals().set("C_PlayerInfo", table.clone())?;
            Ok(table)
        }
    }
}
