//! ClassicAPI's smaller unit readers: `ClosestUnitPosition`, `InCombatLockdown`,
//! `UnitCreatureFamilyID`, `UnitCreatureID`, `UnitFacing`, `UnitIsInMyGuild`, `UnitIsPossessed`,
//! `UnitHealthMissing`, `UnitIsPet`, `UnitIsOtherPlayersPet`, `UnitOwnerGUID`, `UnitRaceBase`,
//! `CanBeRaidTarget`, `GetNextAvailableRaidTargetMarkerIndex`, `UnitStandState`, the `LE_UNIT_STAT_*` constants, `IsFalling`,
//! `IsAssistingRitual`, `IsUnitUntargetable` and `SetUnitCursorTexture` (the image the world
//! cursor would show over a unit, game object or corpse; the resting pointer only with
//! `includeLowPriority`, which defaults to `SoftTargetLowPriorityIcons`; `style` is read by
//! nothing, as 1.12 has one cursor art).
//!
//! A unit "in view" is one the client holds an object for (the DLL's `ResolveUnitToken`); a token
//! the resolver does not know raises its `Unknown unit` error as the engine's does.
//!
//! Follows ClassicAPI's `unit/ClosestPosition.cpp`, `unit/Combat.cpp`, `unit/CreatureFamily.cpp`,
//! `unit/CreatureID.cpp`, `unit/Facing.cpp`, `unit/Flags.cpp`, `unit/Health.cpp`, `unit/Pet.cpp`,
//! `unit/RaceBase.cpp`, `unit/RaidTarget.cpp`, `unit/RaidTargetEligible.cpp`, `unit/StandState.cpp`, `unit/Stat.cpp`,
//! `unit/State.cpp`, `unit/Targetable.cpp` and `unit/CursorTexture.cpp`.

use mlua::{Lua, MultiValue, Value};

use super::unit_position::{ClosestCreatureQuery, ClosestGameObjectQuery, UnitFacingQuery};
use crate::script::live::ask;
use crate::script::Model;
use crate::script::UnitState;

/// The image file the world cursor would show over the object `guid` were it hovered, the
/// resting pointer only with `low_priority`; `None` for no image or no such object in view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnitCursorImageQuery {
    pub guid: u64,
    pub low_priority: bool,
}

impl crate::script::live::LiveQuery for UnitCursorImageQuery {
    type Answer = Option<String>;
}

/// `UNIT_FLAG_POSSESSED` and `UNIT_FLAG_NOT_SELECTABLE`.
const UNIT_FLAG_POSSESSED: u32 = 0x0100_0000;
const UNIT_FLAG_NOT_SELECTABLE: u32 = 0x0200_0000;
/// `MOVEFLAG_FALLING` and `MOVEFLAG_FALLING_FAR`.
const MOVEFLAG_FALLING: u32 = 0x2000;
const MOVEFLAG_FALLING_FAR: u32 = 0x4000;
/// `GAMEOBJECT_TYPE_SUMMONING_RITUAL`.
const GAMEOBJECT_TYPE_RITUAL: u32 = 18;
/// `CreatureType.dbc`'s Beast: a player-owned Beast is a pet, anything else a minion.
const CREATURE_TYPE_BEAST: u32 = 1;

/// A string argument as `lua_isstring` reads it (a number counts), else `usage` raised.
fn token_arg(value: &Value, usage: &'static str) -> mlua::Result<String> {
    match value {
        Value::String(text) => Ok(text.to_string_lossy()),
        Value::Integer(n) => Ok(n.to_string()),
        Value::Number(n) => Ok(n.to_string()),
        _ => Err(mlua::Error::runtime(usage)),
    }
}

/// The unit `token` names when the client holds its object: its guid and state. An unknown token
/// raises the resolver's error.
fn in_view(lua: &Lua, token: &str) -> mlua::Result<Option<(u64, UnitState)>> {
    let Some(guid) = super::units::guid(lua, token)? else {
        return Ok(None);
    };
    Ok(super::units::unit_state(lua, guid)
        .filter(|state| state.has_object)
        .map(|state| (guid, state)))
}

fn player_guid(lua: &Lua) -> u64 {
    lua.app_data_ref::<Model>()
        .map_or(0, |model| model.unit_guids.player)
}

fn is_player_guid(guid: u64) -> bool {
    guid != 0 && guid >> 48 == 0
}

fn none() -> MultiValue {
    MultiValue::new()
}

fn one(value: Value) -> MultiValue {
    MultiValue::from_vec(vec![value])
}

/// `UnitIsInMyGuild`'s by-name search (`FUN_UNIT_FIND_BY_NAME`): a held player whose whole name
/// matches without case, party members first.
fn held_player_named(lua: &Lua, name: &str) -> Option<UnitState> {
    let named = |n: &str| crate::crt::str_cmp_i(n, name) == 0;
    let party = lua.app_data_ref::<Model>()?.unit_guids.party;
    party
        .into_iter()
        .filter(|guid| *guid != 0)
        .chain(super::units::named_units(lua, named))
        .filter_map(|guid| super::units::unit_state(lua, guid))
        .find(|state| {
            state.has_object && state.is_player && state.name.as_deref().is_some_and(named)
        })
}

/// The raid marks.
const MARKS: i32 = 8;

/// Whether raid mark `mark` can go to a new holder: nobody wears it, or, with `dead_foe`, its
/// holder is dead and not friendly. A holder out of view counts as alive.
fn mark_available(lua: &Lua, mark: i32, dead_foe: bool) -> bool {
    let holder = ask(lua, &super::units::RaidMarkQuery(mark as u8)).unwrap_or(0);
    if holder == 0 {
        return true;
    }
    // The engine's reaction 3 or below, which the state holds plus one.
    dead_foe
        && super::units::raw_unit(lua, holder)
            .is_some_and(|raw| raw.health.unwrap_or(0) as i32 <= 0)
        && super::units::unit_state(lua, holder).is_some_and(|s| (1..=4).contains(&s.reaction))
}

/// `GetNextAvailableRaidTargetMarkerIndex`: from the mark `start` (0-based) up, or down with
/// `reverse`, once round with `wrap`, the first available one; 0 when none is.
fn next_available_mark(lua: &Lua, start: i32, reverse: bool, wrap: bool, dead_foe: bool) -> i32 {
    let step = if reverse { -1 } else { 1 };
    let mut slot = start;
    for _ in 0..MARKS {
        if wrap {
            slot = slot.rem_euclid(MARKS);
        } else if !(0..MARKS).contains(&slot) {
            return 0;
        }
        if mark_available(lua, slot + 1, dead_foe) {
            return slot + 1;
        }
        slot = slot.wrapping_add(step);
    }
    0
}

/// `CanBeRaidTarget`: a group member or a member's pet, else a held unit that is no player, or a
/// player who is the player or cooperates with them.
fn can_be_raid_target(lua: &Lua, token: &str) -> mlua::Result<bool> {
    let Some(guid) = super::units::guid(lua, token)? else {
        return Ok(false);
    };
    let in_group = |prefix: &str, count: usize| {
        (1..=count).any(|i| {
            [format!("{prefix}{i}"), format!("{prefix}pet{i}")]
                .iter()
                .any(|t| super::auras::unit_guid(lua, t) == Some(guid))
        })
    };
    if in_group("raid", 40) || in_group("party", 4) {
        return Ok(true);
    }
    let player = player_guid(lua);
    let held = |g: u64| super::units::unit_state(lua, g).filter(|s| s.has_object);
    let (Some(_), Some(unit)) = (held(player), held(guid)) else {
        return Ok(false);
    };
    if !unit.is_player {
        return Ok(true);
    }
    if guid == player {
        return Ok(true);
    }
    // `CanCooperate`: the stock `UnitCanCooperate`.
    let answer: Option<bool> =
        super::own_globals::call(lua, "UnitCanCooperate", ("player", token))?;
    Ok(answer.unwrap_or(false))
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    // ClosestUnitPosition(creatureID) → x, y, distance: the visible creature whose GUID packs the
    // template nearest the player, else nothing.
    g.set(
        "ClosestUnitPosition",
        lua.create_function(|lua, entry: Value| {
            let Some(entry) = lua.coerce_number(entry)? else {
                return Err(mlua::Error::runtime(
                    "Usage: ClosestUnitPosition(creatureID)",
                ));
            };
            let Some(([x, y, _], distance)) =
                ask(lua, &ClosestCreatureQuery(entry as u32)).flatten()
            else {
                return Ok(none());
            };
            Ok(MultiValue::from_vec(vec![
                Value::Number(f64::from(x)),
                Value::Number(f64::from(y)),
                Value::Number(f64::from(distance)),
            ]))
        })?,
    )?;
    // ClosestGameObjectPosition(gameObjectID) → x, y, distance: the visible game object of the
    // template nearest the player, else nothing (`gameobject/ClosestPosition.cpp`).
    g.set(
        "ClosestGameObjectPosition",
        lua.create_function(|lua, entry: Value| {
            let Some(entry) = lua.coerce_number(entry)? else {
                return Err(mlua::Error::runtime(
                    "Usage: ClosestGameObjectPosition(gameObjectID)",
                ));
            };
            let Some(([x, y, _], distance)) =
                ask(lua, &ClosestGameObjectQuery(entry as u32)).flatten()
            else {
                return Ok(none());
            };
            Ok(MultiValue::from_vec(vec![
                Value::Number(f64::from(x)),
                Value::Number(f64::from(y)),
                Value::Number(f64::from(distance)),
            ]))
        })?,
    )?;
    // InCombatLockdown(): 1.12 has no secure frames to lock, so always false.
    g.set("InCombatLockdown", lua.create_function(|_, ()| Ok(false))?)?;
    // UnitCreatureFamilyID(unit): the creature cache row's family of a held unit, nil for none.
    g.set(
        "UnitCreatureFamilyID",
        lua.create_function(|lua, token: Value| {
            let token = token_arg(&token, "Usage: UnitCreatureFamilyID(\"unit\")")?;
            let Some((guid, _)) = in_view(lua, &token)? else {
                return Ok(none());
            };
            let entry = super::units::creature_id_of_guid(lua, guid);
            let family = (entry != 0)
                .then(|| super::data_loads::creature_record(lua, entry))
                .flatten()
                .map_or(0, |record| record.family);
            Ok(if family > 0 {
                one(Value::Integer(i64::from(family)))
            } else {
                none()
            })
        })?,
    )?;
    // UnitCreatureID(unit): the template behind a creature or pet, nil for anything else.
    g.set(
        "UnitCreatureID",
        lua.create_function(|lua, token: Value| {
            let token = token_arg(&token, "Usage: UnitCreatureID(\"unit\")")?;
            let guid = super::units::guid(lua, &token)?.unwrap_or(0);
            let entry = super::units::creature_id_of_guid(lua, guid);
            Ok((entry != 0).then_some(entry))
        })?,
    )?;
    // UnitFacing(unit): the held unit's facing in radians, else nothing.
    g.set(
        "UnitFacing",
        lua.create_function(|lua, token: Value| {
            let token = token_arg(&token, "Usage: UnitFacing(\"unit\")")?;
            let Some((guid, _)) = in_view(lua, &token)? else {
                return Ok(none());
            };
            Ok(match ask(lua, &UnitFacingQuery(guid)).flatten() {
                Some(facing) => one(Value::Number(f64::from(facing))),
                None => none(),
            })
        })?,
    )?;
    // UnitIsPossessed(unit): `UNIT_FLAG_POSSESSED` on a held unit.
    g.set(
        "UnitIsPossessed",
        lua.create_function(|lua, token: Value| {
            let token = token_arg(&token, "Usage: UnitIsPossessed(\"unit\")")?;
            Ok(in_view(lua, &token)?
                .is_some_and(|(_, state)| state.flags & UNIT_FLAG_POSSESSED != 0))
        })?,
    )?;
    // UnitIsInMyGuild(nameOrUnit): 1 when the unit or character shares the player's guild, else
    // nil; nil at once when the player has none. A held player named so is decided on its guild
    // key; else the token's name (or the input) is looked up in the whole roster.
    g.set(
        "UnitIsInMyGuild",
        lua.create_function(|lua, input: Value| {
            let input = token_arg(&input, "Usage: UnitIsInMyGuild(\"name\")")?;
            if input.is_empty() {
                return Ok(None);
            }
            let own = super::units::unit_state(lua, player_guid(lua)).map_or(0, |s| s.guild_id);
            if own == 0 {
                return Ok(None);
            }
            if let Some(held) = held_player_named(lua, &input) {
                return Ok((held.guild_id == own).then_some(1));
            }
            let name = super::auras::unit_guid(lua, &input)
                .and_then(|guid| super::units::unit_state(lua, guid))
                .and_then(|state| state.name)
                .unwrap_or(input);
            let member = crate::script::guild::roster_names(lua)
                .iter()
                .any(|n| crate::crt::str_cmp_i(n, &name) == 0);
            Ok(member.then_some(1))
        })?,
    )?;
    // UnitHealthMissing(unit): a held unit's maximum less its health, else a group member's
    // roster record's, 0 for anyone else.
    g.set(
        "UnitHealthMissing",
        lua.create_function(|lua, token: Value| {
            let token = token_arg(&token, "Usage: UnitHealthMissing(\"unit\")")?;
            let held = super::auras::unit_guid(lua, &token)
                .and_then(|guid| super::units::unit_state(lua, guid))
                .filter(|state| state.has_object);
            let (health, max) = match held {
                Some(state) => (state.health, state.max_health),
                None => {
                    let read = |name: &str| -> mlua::Result<u32> {
                        let answer: Option<u32> =
                            super::own_globals::call(lua, name, token.as_str())?;
                        Ok(answer.unwrap_or(0))
                    };
                    (read("UnitHealth")?, read("UnitHealthMax")?)
                }
            };
            Ok(max.saturating_sub(health))
        })?,
    )?;
    // UnitIsPet / UnitIsOtherPlayersPet / UnitOwnerGUID: the owner (`OwnerGuid`, the charmer else
    // the creator) of a held unit; anything but a string is no unit.
    g.set(
        "UnitIsPet",
        lua.create_function(|lua, token: Value| {
            let Value::String(token) = token else {
                return Ok(false);
            };
            let Some(guid) = super::auras::unit_guid(lua, &token.to_string_lossy()) else {
                return Ok(false);
            };
            let Some(state) = super::units::unit_state(lua, guid).filter(|s| s.has_object) else {
                return Ok(false);
            };
            Ok(is_player_guid(super::units::owner_guid(lua, guid))
                && state.creature_type == CREATURE_TYPE_BEAST)
        })?,
    )?;
    g.set(
        "UnitIsOtherPlayersPet",
        lua.create_function(|lua, token: Value| {
            let Value::String(token) = token else {
                return Ok(false);
            };
            let Some(guid) = super::auras::unit_guid(lua, &token.to_string_lossy()) else {
                return Ok(false);
            };
            if super::units::unit_state(lua, guid).is_none_or(|s| !s.has_object) {
                return Ok(false);
            }
            let owner = super::units::owner_guid(lua, guid);
            Ok(is_player_guid(owner) && owner != player_guid(lua))
        })?,
    )?;
    g.set(
        "UnitOwnerGUID",
        lua.create_function(|lua, token: Value| {
            let Value::String(token) = token else {
                return Ok(None);
            };
            let Some(guid) = super::auras::unit_guid(lua, &token.to_string_lossy()) else {
                return Ok(None);
            };
            if super::units::unit_state(lua, guid).is_none_or(|s| !s.has_object) {
                return Ok(None);
            }
            let owner = super::units::owner_guid(lua, guid);
            Ok((owner != 0).then(|| super::guid_events::guid_string(owner)))
        })?,
    )?;
    // UnitRaceBase(unit) → raceFile, raceID: the race byte's `ChrRaces.dbc` file token, from the
    // held object, else the name cache, as `UnitRace` reads it; nil, nil for race 0.
    g.set(
        "UnitRaceBase",
        lua.create_function(|lua, token: Value| {
            let token = token_arg(&token, "Usage: UnitRaceBase(\"unit\")")?;
            let state = super::units::guid(lua, &token)?
                .and_then(|guid| super::units::unit_state(lua, guid));
            Ok(
                match state.and_then(|s| {
                    s.race_file
                        .filter(|_| s.race_id != 0)
                        .map(|f| (f, s.race_id))
                }) {
                    Some((file, id)) => (Some(file), Some(i64::from(id))),
                    None => (None, None),
                },
            )
        })?,
    )?;
    g.set(
        "CanBeRaidTarget",
        lua.create_function(|lua, token: Value| {
            let token = token_arg(&token, "Usage: CanBeRaidTarget(\"unit\")")?;
            can_be_raid_target(lua, &token)
        })?,
    )?;
    g.set(
        "GetNextAvailableRaidTargetMarkerIndex",
        lua.create_function(
            |lua, (start, reverse, wrap, dead): (Value, Value, Value, Value)| {
                let usage = "local nextAvailableRaidTargetMarkerIndex = \
                             GetNextAvailableRaidTargetMarkerIndex(startIndex [, reverseSearch, \
                             wrapSearch, treatDeadNonFriendlyAsAvailable])";
                let start = super::client_errors::index_arg(lua, start, 1, usage)? as i32;
                let on = |v: Value| !matches!(v, Value::Nil | Value::Boolean(false));
                Ok(next_available_mark(
                    lua,
                    start,
                    on(reverse),
                    on(wrap),
                    on(dead),
                ))
            },
        )?,
    )?;
    // UnitStandState(unit): `UNIT_FIELD_BYTES_1` byte 0 of a held unit, else 0.
    g.set(
        "UnitStandState",
        lua.create_function(|lua, token: Value| {
            let token = token_arg(&token, "Usage: UnitStandState(\"unit\")")?;
            let Some((guid, _)) = in_view(lua, &token)? else {
                return Ok(0);
            };
            Ok(super::units::raw_unit(lua, guid).map_or(0, |raw| i64::from(raw.stand_state)))
        })?,
    )?;
    for (name, value) in [
        ("LE_UNIT_STAT_STRENGTH", 1),
        ("LE_UNIT_STAT_AGILITY", 2),
        ("LE_UNIT_STAT_STAMINA", 3),
        ("LE_UNIT_STAT_INTELLECT", 4),
        ("LE_UNIT_STAT_SPIRIT", 5),
    ] {
        g.set(name, value)?;
    }
    // IsFalling([unit]): the unit's `MOVEFLAG_FALLING` or `MOVEFLAG_FALLING_FAR`.
    g.set(
        "IsFalling",
        lua.create_function(|lua, unit: Value| {
            let usage = "local result = IsFalling([unit])";
            let flags = super::units::move_flags_arg(lua, &unit, usage)?;
            Ok(flags & (MOVEFLAG_FALLING | MOVEFLAG_FALLING_FAR) != 0)
        })?,
    )?;
    // IsAssistingRitual(): the player channels at a summoning ritual's game object.
    // Deviation: the DLL tests the player's cast game object pointer, which benilla does not keep;
    // the channel object being a ritual game object (`GAMEOBJECT_TYPE_SUMMONING_RITUAL`) is the
    // same state, as fishing's bobber and mining's vein are no rituals.
    g.set(
        "IsAssistingRitual",
        lua.create_function(|lua, ()| {
            let Some(raw) = super::units::player_raw(lua) else {
                return Ok(false);
            };
            let object = raw.channel_object;
            if raw.channel_spell == 0 || object >> 48 != 0xf110 {
                return Ok(false);
            }
            let entry = ((object >> 24) & 0xff_ffff) as u32;
            Ok(ask(lua, &super::data_loads::GameObjectRecordQuery(entry))
                .flatten()
                .is_some_and(|record| record.type_id == GAMEOBJECT_TYPE_RITUAL))
        })?,
    )?;
    // IsUnitUntargetable(unit): a held player with `UNIT_FLAG_NOT_SELECTABLE`, the bit vmangos's
    // `.cheat untargetable` sets.
    g.set(
        "IsUnitUntargetable",
        lua.create_function(|lua, token: Value| {
            let token = token_arg(&token, "Usage: IsUnitUntargetable(\"unit\")")?;
            Ok(in_view(lua, &token)?.is_some_and(|(_, state)| {
                state.is_player && state.flags & UNIT_FLAG_NOT_SELECTABLE != 0
            }))
        })?,
    )?;
    // SetUnitCursorTexture(texture, unit[, style[, includeLowPriority[, preferGamepadIcon]]]) →
    // hasCursor.
    g.set(
        "SetUnitCursorTexture",
        lua.create_function(|lua, args: MultiValue| {
            let mut args = args.into_iter();
            let texture = args.next().unwrap_or(Value::Nil);
            let unit = args.next().unwrap_or(Value::Nil);
            let _style = args.next();
            let low = args.next().unwrap_or(Value::Nil);
            let gamepad = args.next().unwrap_or(Value::Nil);
            // Anything but a texture region: nothing returned, as the DLL's typed-object check.
            let Value::Table(texture) = texture else {
                return Ok(MultiValue::new());
            };
            let is_texture = texture
                .get::<Option<mlua::Function>>("IsObjectType")?
                .map(|f| f.call::<bool>((texture.clone(), "Texture")))
                .transpose()?
                .unwrap_or(false);
            if !is_texture {
                return Ok(MultiValue::new());
            }
            let token =
                match unit {
                    Value::String(s) => s.to_string_lossy(),
                    Value::Integer(n) => n.to_string(),
                    Value::Number(n) => crate::script::binding_abi::lua_number_text(n),
                    _ => return Err(mlua::Error::runtime(
                        "Usage: SetUnitCursorTexture(texture, unit[, style[, includeLowPriority[, \
                         preferGamepadIcon]]])",
                    )),
                };
            let guid = super::auras::unit_guid(lua, &token).filter(|&guid| guid != 0);
            let glyph = guid
                .filter(|_| !matches!(gamepad, Value::Nil | Value::Boolean(false)))
                .and_then(|guid| super::gamepad::glyph(lua, guid));
            let low_priority = match low {
                Value::Nil => crate::script::cvars::cvar_text(lua, "SoftTargetLowPriorityIcons")
                    .is_some_and(|v| v.trim().parse::<f64>().unwrap_or(0.0) as i64 != 0),
                Value::Boolean(b) => b,
                _ => true,
            };
            let path = match glyph {
                Some(glyph) => Some(glyph.to_string()),
                None => guid.and_then(|guid| {
                    ask(lua, &UnitCursorImageQuery { guid, low_priority }).flatten()
                }),
            };
            let has = path.is_some();
            texture
                .get::<mlua::Function>("SetTexture")?
                .call::<()>((texture.clone(), path))?;
            Ok(MultiValue::from_vec(vec![Value::Boolean(has)]))
        })?,
    )?;
    Ok(())
}
