//! ClassicAPI's `UnitPosition(unit)` and `C_PlayerInfo.UnitPosition` (`unit/Position.cpp`): the
//! world position of any unit in view in stored order, x (north), y (west), z (up), and the map
//! you are on; a group member out of view reads its party-stats record (whole yards, z 0, the map
//! of the record's area, nil for an unknown area); always four values, four nils for anyone else.
//! The host reads the position at the call ([`UnitPositionQuery`]). pfUI's radar and its Prayer
//! of Healing prediction read it.
//!
//! Also ClassicAPI's `UnitCombatReach(unit)` (`unit/CombatReach.cpp`): the unit's combat reach in
//! yards, nothing when the token names no unit in view ([`UnitCombatReachQuery`]). pfUI takes its
//! presence as the sign that `UnitPosition` returns x first.
//!
//! Also ClassicAPI's `GetPlayerFacing()` (`player/Facing.cpp`): the player's world facing in
//! radians, 0 to 2π counter-clockwise from north, nothing with no player ([`PlayerFacingQuery`]).
//! And `IsIndoors()` / `IsOutdoors()` (`unit/State.cpp`): 1 when the player is under a WMO roof
//! (or not), nil for the other and before the player exists ([`PlayerIndoorsQuery`]); ClassicAPI's
//! `[indoors]` / `[outdoors]` macro conditions call them.

use mlua::{Lua, MultiValue, Value};

use crate::script::live::{ask, LiveQuery};

/// The unit `guid`'s world position (x north, y west, z up) and the map it is on (`None` for a
/// member record whose area names no map), `None` when the client holds no position for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnitPositionQuery(pub u64);

impl LiveQuery for UnitPositionQuery {
    type Answer = Option<([f32; 3], Option<u32>)>;
}

/// The unit `guid`'s facing in radians, 0 to 2π counter-clockwise from north, as its mover holds
/// it (`Unit::Position::Facing`); `None` when the client holds no unit for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnitFacingQuery(pub u64);

impl LiveQuery for UnitFacingQuery {
    type Answer = Option<f32>;
}

/// `Object::ClosestByEntry` for creatures: the visible creature whose GUID packs template `entry`
/// nearest the player, as its world position and its distance in yards; `None` for none or no
/// player.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClosestCreatureQuery(pub u32);

impl LiveQuery for ClosestCreatureQuery {
    type Answer = Option<([f32; 3], f32)>;
}

/// [`ClosestCreatureQuery`] for game objects (`0xF110` GUIDs), `ClosestGameObjectPosition`'s.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClosestGameObjectQuery(pub u32);

impl LiveQuery for ClosestGameObjectQuery {
    type Answer = Option<([f32; 3], f32)>;
}

/// `IsActiveBattlefieldArena`'s condition: the current map is a PvP map (`Map.dbc` instance type
/// 3, which battlegrounds and arenas share) and the player's zone carries `AreaTable.dbc`'s arena
/// flag (0x80).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InArenaQuery;

impl LiveQuery for InArenaQuery {
    type Answer = bool;
}

/// Whether the current map is a PvP map (`Map.dbc` instance type 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OnPvpMapQuery;

impl LiveQuery for OnPvpMapQuery {
    type Answer = bool;
}

/// The unit `guid`'s combat reach (`UNIT_FIELD_COMBATREACH`), `None` when the client holds no unit
/// for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnitCombatReachQuery(pub u64);

impl LiveQuery for UnitCombatReachQuery {
    type Answer = Option<f32>;
}

/// The active mover's guid (`CGUnit_C::s_activeMover`): the unit the client moves, the player or
/// the unit it controls (Mind Control, Eyes of the Beast); `None` while control is lost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActiveMoverQuery;

impl LiveQuery for ActiveMoverQuery {
    type Answer = Option<u64>;
}

/// The player's facing as the wire orientation carries it, `None` with no player.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlayerFacingQuery;

impl LiveQuery for PlayerFacingQuery {
    type Answer = Option<f32>;
}

/// Whether the player stands indoors (not `CWorld::IsEntityOutdoors`, the spell validator's place
/// answer), `None` with no player.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlayerIndoorsQuery;

impl LiveQuery for PlayerIndoorsQuery {
    type Answer = Option<bool>;
}

/// The current map (`VAR_CURRENT_MAP_ID`) with its `Map.dbc` name and `InstanceType`, each `None`
/// for a map with no row; `None` before the world is entered. ClassicAPI's `GetInstanceInfo`
/// (`instance/Info.cpp`) reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CurrentMapQuery;

impl LiveQuery for CurrentMapQuery {
    type Answer = Option<(u32, Option<String>, Option<u32>)>;
}

/// Registry key of `currentMap()`: the map id, its `Map.dbc` name and its instance type, nothing
/// before the world is entered ([`CurrentMapQuery`]).
pub const CURRENT_MAP: &str = "benilla.pfui.current_map";

fn unit_position(lua: &Lua, unit: Value) -> mlua::Result<MultiValue> {
    let Value::String(token) = unit else {
        return Err(mlua::Error::runtime(r#"Usage: UnitPosition("unit")"#));
    };
    let token = token.to_str()?.to_ascii_lowercase();
    let at = super::auras::unit_guid(lua, &token)
        .and_then(|guid| ask(lua, &UnitPositionQuery(guid)).flatten());
    let Some(([x, y, z], map)) = at else {
        return Ok(MultiValue::from_vec(vec![Value::Nil; 4]));
    };
    Ok(MultiValue::from_vec(vec![
        Value::Number(f64::from(x)),
        Value::Number(f64::from(y)),
        Value::Number(f64::from(z)),
        map.map_or(Value::Nil, |map| Value::Integer(i64::from(map))),
    ]))
}

fn unit_combat_reach(lua: &Lua, unit: Value) -> mlua::Result<MultiValue> {
    let Value::String(token) = unit else {
        return Err(mlua::Error::runtime(r#"Usage: UnitCombatReach("unit")"#));
    };
    let token = token.to_str()?.to_ascii_lowercase();
    let reach = super::auras::unit_guid(lua, &token)
        .and_then(|guid| ask(lua, &UnitCombatReachQuery(guid)).flatten());
    Ok(match reach {
        Some(reach) => MultiValue::from_vec(vec![Value::Number(f64::from(reach))]),
        None => MultiValue::new(),
    })
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let f = lua.create_function(unit_position)?;
    lua.globals().set("UnitPosition", f.clone())?;
    let info = match lua.globals().get::<Value>("C_PlayerInfo")? {
        Value::Table(t) => t,
        _ => lua.create_table()?,
    };
    info.set("UnitPosition", f)?;
    lua.globals().set("C_PlayerInfo", info)?;
    lua.globals()
        .set("UnitCombatReach", lua.create_function(unit_combat_reach)?)?;
    lua.globals().set(
        "GetPlayerFacing",
        lua.create_function(|lua, ()| {
            Ok(ask(lua, &PlayerFacingQuery)
                .flatten()
                .map(|f| f64::from(f).rem_euclid(std::f64::consts::TAU)))
        })?,
    )?;
    lua.set_named_registry_value(
        CURRENT_MAP,
        lua.create_function(|lua, ()| {
            let Some((id, name, kind)) = ask(lua, &CurrentMapQuery).flatten() else {
                return Ok(MultiValue::new());
            };
            Ok(MultiValue::from_vec(vec![
                Value::Integer(i64::from(id)),
                match name {
                    Some(name) => Value::String(lua.create_string(name)?),
                    None => Value::Nil,
                },
                kind.map_or(Value::Nil, |k| Value::Integer(i64::from(k))),
            ]))
        })?,
    )?;
    for (name, indoors) in [("IsIndoors", true), ("IsOutdoors", false)] {
        lua.globals().set(
            name,
            lua.create_function(move |lua, ()| {
                let here = ask(lua, &PlayerIndoorsQuery).flatten();
                Ok((here == Some(indoors)).then_some(1))
            })?,
        )?;
    }
    Ok(())
}
