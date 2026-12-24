//! `C_CombatLogReplay`'s getters over the loaded replay: each unit at a time (where it is, what it
//! looks like and holds, its health, power, state, colour, auras, cast, mark, guild and PvP name),
//! the events of a stretch, each unit's deaths and bodies, the game objects and the ground areas.
//! Units and objects are 1-based; times are seconds from the stretch's start.
//!
//! Follows ClassicAPI's `replay/Api.cpp`.

use super::recording::{self, Recording, Unit};
use super::{loaded, number, seconds, spell_facts};
use benilla_ui::script::pfui_host;
use mlua::{Lua, MultiValue, Table, Value};
use std::sync::Arc;

const UNIT_BYTES_1_STEALTH_FLAG: u32 = 0x0200_0000;
const UNIT_DYNFLAG_TAPPED: u32 = 0x04;
const UNIT_DYNFLAG_TAPPED_BY_PLAYER: u32 = 0x08;
const INVSLOT_HEAD: usize = 1;
const INVSLOT_BACK: usize = 15;
const INVSLOT_MAINHAND: usize = 16;
const INVSLOT_OFFHAND: usize = 17;
const INVSLOT_RANGED: usize = 18;

/// `Unit::SelectionColor`'s rungs as ARGB: hostile, unfriendly, neutral, friendly, a player, a
/// player in extended colours, a party member, one flagged for PvP, a friend, the dead.
const SELECTION_COLORS: [u32; 10] = [
    0xFFFF_0000,
    0xFFFF_8000,
    0xFFFF_FF00,
    0xFF00_FF00,
    0xFF00_00FF,
    0xFF60_60FF,
    0xFFAA_AAFF,
    0xFFAA_FFAA,
    0xFF53_C8FF,
    0xFF7F_7F7F,
];
/// The rung an unknown type takes.
const NEUTRAL: usize = 2;

fn num(v: impl Into<f64>) -> Value {
    Value::Number(v.into())
}

fn text(lua: &Lua, s: &str) -> mlua::Result<Value> {
    Ok(Value::String(lua.create_string(s)?))
}

fn unit_index(index: i32) -> Value {
    if index >= 0 {
        num(index + 1)
    } else {
        Value::Nil
    }
}

fn nil() -> mlua::Result<MultiValue> {
    Ok(MultiValue::from_iter([Value::Nil]))
}

fn arg(args: &MultiValue, i: usize) -> Value {
    args.get(i).cloned().unwrap_or(Value::Nil)
}

/// A time argument in seconds, as milliseconds.
fn time_ms(lua: &Lua, v: &Value) -> i32 {
    super::milliseconds(number(lua, v).unwrap_or(0.0)) as i32
}

/// The loaded replay's unit at argument 1 (1-based) and, for a `timed` getter, the time at
/// argument 2; `None` with no replay or no such unit. A missing number raises `usage`.
fn unit_arg(
    lua: &Lua,
    args: &MultiValue,
    usage: &str,
    timed: bool,
) -> mlua::Result<Option<(Arc<Recording>, usize, i32)>> {
    let index = number(lua, &arg(args, 0));
    let t = number(lua, &arg(args, 1));
    let Some(index) = index else {
        return Err(mlua::Error::runtime(usage));
    };
    if timed && t.is_none() {
        return Err(mlua::Error::runtime(usage));
    }
    let Some(r) = loaded(lua) else {
        return Ok(None);
    };
    let index = index as i64;
    if index < 1 || index > r.units.len() as i64 {
        return Ok(None);
    }
    let t = t.map_or(0, |t| super::milliseconds(t) as i32);
    Ok(Some((r, index as usize - 1, t)))
}

fn unit_of(r: &Recording, index: usize) -> &Unit {
    &r.units[index]
}

fn get_unit_position(lua: &Lua, args: MultiValue) -> mlua::Result<MultiValue> {
    let usage = "Usage: C_CombatLogReplay.GetUnitPosition(unitIndex, time)";
    let Some((r, i, t)) = unit_arg(lua, &args, usage, true)? else {
        return nil();
    };
    let Some(place) = recording::place_at(&r, unit_of(&r, i), t) else {
        return nil();
    };
    Ok(MultiValue::from_iter([
        num(place.x),
        num(place.y),
        num(place.z),
        num(place.facing),
        num(place.speed),
        Value::Boolean(place.falling),
        Value::Boolean(place.jumped),
    ]))
}

fn get_unit_look(lua: &Lua, args: MultiValue) -> mlua::Result<MultiValue> {
    let usage = "Usage: C_CombatLogReplay.GetUnitLook(unitIndex, time)";
    let Some((r, i, t)) = unit_arg(lua, &args, usage, true)? else {
        return nil();
    };
    let unit = unit_of(&r, i);
    let Some(look) = recording::look_at(unit, t) else {
        return nil();
    };
    let mut out = vec![
        num(look.display),
        num(look.native_display),
        num(look.mount_display),
        num(look.scale),
        num(look.bytes1 & 0xFF),         // stand state
        num((look.bytes1 >> 16) & 0xFF), // shapeshift form
        Value::Boolean(look.bytes1 & UNIT_BYTES_1_STEALTH_FLAG != 0),
        num(look.bytes2 & 0xFF), // sheath state
        Value::Boolean(recording::dead_at(unit, t)),
    ];
    out.extend(look.held_display.iter().map(|&display| num(display)));
    Ok(MultiValue::from_iter(out))
}

/// What a creature holds in one slot, as its unit's held lane gives it.
fn get_unit_held_item(lua: &Lua, args: MultiValue) -> mlua::Result<MultiValue> {
    let usage = "Usage: C_CombatLogReplay.GetUnitHeldItem(unitIndex, time, inventorySlot)";
    let found = unit_arg(lua, &args, usage, true)?;
    let slot = number(lua, &arg(&args, 2)).map_or(0, |slot| slot as i64);
    let hand = match slot as usize {
        INVSLOT_MAINHAND => 0,
        INVSLOT_OFFHAND => 1,
        INVSLOT_RANGED => 2,
        _ => return nil(),
    };
    let Some((r, i, t)) = found else {
        return nil();
    };
    let Some(look) = recording::look_at(unit_of(&r, i), t) else {
        return nil();
    };
    if look.held_display[hand] == 0 {
        return nil();
    }
    let info = look.held_info[hand * 2];
    Ok(MultiValue::from_iter([
        num(look.held_display[hand]),
        num(info & 0xFF),                         // class
        num((info >> 8) & 0xFF),                  // subclass
        num((info >> 24) & 0xFF),                 // inventory type
        num(look.held_info[hand * 2 + 1] & 0xFF), // sheathe type
    ]))
}

/// The events at or after `startTime` and before `endTime`, in time order.
fn get_events(lua: &Lua, args: MultiValue) -> mlua::Result<Table> {
    let (Some(from), Some(to)) = (number(lua, &arg(&args, 0)), number(lua, &arg(&args, 1))) else {
        return Err(mlua::Error::runtime(
            "Usage: C_CombatLogReplay.GetEvents(startTime, endTime)",
        ));
    };
    let out = lua.create_table()?;
    let Some(r) = loaded(lua) else {
        return Ok(out);
    };
    let from = super::milliseconds(from) as i32;
    let to = super::milliseconds(to) as i32;
    let first = r.events.partition_point(|e| e.t < from);
    for (n, e) in r.events[first..]
        .iter()
        .take_while(|e| e.t < to)
        .enumerate()
    {
        let row = lua.create_table()?;
        row.raw_set("time", seconds(i64::from(e.t)))?;
        row.raw_set("event", e.kind.as_str())?;
        if e.source >= 0 {
            row.raw_set("sourceIndex", e.source + 1)?;
        }
        if e.dest >= 0 {
            row.raw_set("destIndex", e.dest + 1)?;
        }
        if e.spell_id != 0 {
            row.raw_set("spellID", e.spell_id)?;
            row.raw_set("spellName", e.spell_name.as_str())?;
        }
        if e.kind.starts_with("SPELL_AURA_") {
            row.raw_set("auraType", if e.debuff { "DEBUFF" } else { "BUFF" })?;
        }
        if e.cast_end >= 0 {
            row.raw_set("castTime", seconds(i64::from(e.cast_end - e.t)))?;
            row.raw_set("castFailed", e.cast_failed)?;
        }
        if e.ends_cast {
            row.raw_set("endsCast", true)?;
        }
        if e.extra_spell_id != 0 {
            row.raw_set("extraSpellID", e.extra_spell_id)?;
            row.raw_set("extraSpellName", e.extra_spell_name.as_str())?;
        }
        if e.cast_target >= 0 {
            row.raw_set("castTargetIndex", e.cast_target + 1)?;
        }
        if e.has_amount {
            row.raw_set("amount", e.amount)?;
            row.raw_set("critical", e.critical)?;
        }
        if !e.miss_type.is_empty() {
            row.raw_set("missType", e.miss_type.as_str())?;
        }
        if e.off_hand {
            row.raw_set("offHand", true)?;
        }
        if !e.text.is_empty() {
            row.raw_set("text", e.text.as_str())?;
        }
        out.raw_set(n + 1, row)?;
    }
    Ok(out)
}

/// The item class and subclass a held item's record gives; an uncached one is asked for.
fn item_class(lua: &Lua, item_id: u32) -> Option<(u32, u32)> {
    if item_id == 0 {
        return None;
    }
    pfui_host::items::record_or_request(lua, item_id).map(|record| (record.class, record.subclass))
}

/// What the unit holds in each hand, as the swing animation reads it: a player's main and off
/// hand items (from the item cache, nil until cached), a creature's held item info.
fn get_unit_weapons(lua: &Lua, args: MultiValue) -> mlua::Result<MultiValue> {
    let usage = "Usage: C_CombatLogReplay.GetUnitWeapons(unitIndex, time)";
    let Some((r, i, t)) = unit_arg(lua, &args, usage, true)? else {
        return Ok(MultiValue::new());
    };
    let unit = unit_of(&r, i);
    let mut held: [Option<(u32, u32)>; 2] = [None, None];
    if let Some(a) = recording::appearance_at(unit, t) {
        held[0] = item_class(lua, a.items[INVSLOT_MAINHAND - 1]);
        held[1] = item_class(lua, a.items[INVSLOT_OFFHAND - 1]);
    } else if let Some(look) = recording::look_at(unit, t) {
        for (hand, slot) in held.iter_mut().enumerate() {
            let info = look.held_info[hand * 2];
            *slot = (info != 0).then_some((info & 0xFF, (info >> 8) & 0xFF));
        }
    }
    let mut out = Vec::new();
    for slot in held {
        match slot {
            Some((class, subclass)) => out.extend([num(class), num(subclass)]),
            None => out.extend([Value::Nil, Value::Nil]),
        }
    }
    Ok(MultiValue::from_iter(out))
}

/// The unit's health at the time: the movement file's (`UNIT_POWER`, exact and whenever it
/// changed), else the advanced blocks' (only on the lines that describe the unit).
fn get_unit_health(lua: &Lua, args: MultiValue) -> mlua::Result<MultiValue> {
    let usage = "Usage: C_CombatLogReplay.GetUnitHealth(unitIndex, time)";
    let Some((r, i, t)) = unit_arg(lua, &args, usage, true)? else {
        return nil();
    };
    let unit = unit_of(&r, i);
    if let Some(vitals) = recording::vitals_at(unit, t).filter(|v| v.max_health > 0) {
        return Ok(MultiValue::from_iter([
            num(vitals.health),
            num(vitals.max_health),
        ]));
    }
    if let Some(health) = recording::health_at(unit, t).filter(|h| h.max > 0) {
        return Ok(MultiValue::from_iter([
            num(health.current),
            num(health.max),
        ]));
    }
    nil()
}

/// The unit's power at the time, from the movement file.
fn get_unit_power(lua: &Lua, args: MultiValue) -> mlua::Result<MultiValue> {
    let usage = "Usage: C_CombatLogReplay.GetUnitPower(unitIndex, time)";
    let Some((r, i, t)) = unit_arg(lua, &args, usage, true)? else {
        return nil();
    };
    let Some(vitals) = recording::vitals_at(unit_of(&r, i), t) else {
        return nil();
    };
    Ok(MultiValue::from_iter([
        num(vitals.power_type),
        num(vitals.power),
        num(vitals.max_power),
    ]))
}

/// Whom the unit targets, who owns it, its unit flags, level and faction template at the time,
/// from the movement file; then the unit it swings at, its reaction toward the recording player
/// as `UnitReaction` gives one (1 .. 8), whether another player tapped it, and its owner line.
fn get_unit_state(lua: &Lua, args: MultiValue) -> mlua::Result<MultiValue> {
    let usage = "Usage: C_CombatLogReplay.GetUnitState(unitIndex, time)";
    let Some((r, i, t)) = unit_arg(lua, &args, usage, true)? else {
        return nil();
    };
    let Some(state) = recording::state_at(unit_of(&r, i), t) else {
        return nil();
    };
    let tapped = state.dynamic_flags & UNIT_DYNFLAG_TAPPED != 0
        && state.dynamic_flags & UNIT_DYNFLAG_TAPPED_BY_PLAYER == 0;
    Ok(MultiValue::from_iter([
        unit_index(state.target),
        unit_index(state.owner),
        num(state.flags),
        num(state.level),
        num(state.faction),
        unit_index(state.attack_target),
        num(state.reaction + 1),
        Value::Boolean(tapped),
        if state.owner_title.is_empty() {
            Value::Nil
        } else {
            text(lua, &state.owner_title)?
        },
    ]))
}

/// The unit's selection colour at the time from the recording player's view, as
/// `UnitSelectionColor(unit)` gave it then.
fn get_unit_selection_color(lua: &Lua, args: MultiValue) -> mlua::Result<MultiValue> {
    let usage = "Usage: C_CombatLogReplay.GetUnitSelectionColor(unitIndex, time)";
    let Some((r, i, t)) = unit_arg(lua, &args, usage, true)? else {
        return nil();
    };
    let Some(state) = recording::state_at(unit_of(&r, i), t) else {
        return nil();
    };
    let argb = SELECTION_COLORS
        .get(state.selection as usize)
        .copied()
        .unwrap_or(SELECTION_COLORS[NEUTRAL]);
    let channel = |shift: u32| f64::from((argb >> shift) & 0xFF) / 255.0;
    Ok(MultiValue::from_iter([
        num(channel(16)),
        num(channel(8)),
        num(channel(0)),
        num(channel(24)),
    ]))
}

/// The auras on the unit at the time: the movement file's `UNIT_AURAS` lines with the combat log's
/// changes between them, or only the log's without a movement file. The log's line names who
/// applied one, when it saw it.
fn get_unit_auras(lua: &Lua, args: MultiValue) -> mlua::Result<Table> {
    let usage = "Usage: C_CombatLogReplay.GetUnitAuras(unitIndex, time)";
    let found = unit_arg(lua, &args, usage, true)?;
    let out = lua.create_table()?;
    let Some((r, i, t)) = found else {
        return Ok(out);
    };
    let facts = spell_facts();
    let mut n = 0;
    for a in unit_of(&r, i)
        .auras
        .iter()
        .filter(|a| a.from <= t && t < a.to)
    {
        let row = lua.create_table()?;
        row.raw_set("spellID", a.spell_id)?;
        row.raw_set("auraType", if a.debuff { "DEBUFF" } else { "BUFF" })?;
        // UnitBuff / UnitDebuff's spell gate (0x519860). A spell this client does not have (a log
        // from another) is not hidden.
        if facts.hidden.contains(&a.spell_id) {
            row.raw_set("isHidden", true)?;
        }
        if let Some(stacks) = recording::stacks_at(a, t) {
            row.raw_set("applications", stacks)?;
        }
        if a.caster >= 0 {
            row.raw_set("sourceIndex", a.caster + 1)?;
        }
        row.raw_set("applied", seconds(i64::from(a.from)))?;
        if a.ended {
            row.raw_set("expirationTime", seconds(i64::from(a.to)))?;
            if a.renewed != i32::MIN {
                row.raw_set(
                    "duration",
                    (f64::from(a.to) - f64::from(a.renewed)) / 1000.0,
                )?;
            }
        }
        n += 1;
        out.raw_set(n, row)?;
    }
    Ok(out)
}

/// The cast the unit began last by the time, with when it began, when it was due to end and when
/// it stopped. A channel's end is its start and the spell's duration (as `UnitChannelInfo` times
/// another unit's channel), or its stop when it ran longer.
fn get_unit_cast(lua: &Lua, args: MultiValue) -> mlua::Result<MultiValue> {
    let usage = "Usage: C_CombatLogReplay.GetUnitCast(unitIndex, time)";
    let Some((r, i, t)) = unit_arg(lua, &args, usage, true)? else {
        return nil();
    };
    let Some(cast) = recording::cast_at(unit_of(&r, i), t) else {
        return nil();
    };
    let mut end = i64::from(cast.end);
    if cast.channel {
        let duration = spell_facts()
            .durations
            .get(&cast.spell_id)
            .copied()
            .unwrap_or(0)
            .max(0);
        end = i64::from(cast.start) + i64::from(duration);
        if cast.stop != i32::MAX && end < i64::from(cast.stop) {
            end = i64::from(cast.stop);
        }
    }
    Ok(MultiValue::from_iter([
        num(cast.spell_id),
        num(seconds(i64::from(cast.start))),
        num(seconds(end)),
        if cast.stop != i32::MAX {
            num(seconds(i64::from(cast.stop)))
        } else {
            Value::Nil
        },
        Value::Boolean(cast.channel),
        Value::Boolean(cast.interrupted),
        unit_index(cast.interrupter),
    ]))
}

/// The unit's raid target mark at the time, as `GetRaidTargetIndex` gives one.
fn get_unit_raid_target_index(lua: &Lua, args: MultiValue) -> mlua::Result<Value> {
    let usage = "Usage: C_CombatLogReplay.GetUnitRaidTargetIndex(unitIndex, time)";
    let mark = unit_arg(lua, &args, usage, true)?
        .map_or(0, |(r, i, t)| recording::mark_at(unit_of(&r, i), t));
    Ok(if mark == 0 { Value::Nil } else { num(mark) })
}

/// A player's guild at a time, as `GetGuildInfo(unit)` gave it on the recorder's client; nil with
/// none, or before that client had the guild.
fn get_unit_guild(lua: &Lua, args: MultiValue) -> mlua::Result<MultiValue> {
    let usage = "Usage: C_CombatLogReplay.GetUnitGuild(unitIndex, time)";
    let Some((r, i, t)) = unit_arg(lua, &args, usage, true)? else {
        return nil();
    };
    let Some(guild) = recording::guild_at(unit_of(&r, i), t).filter(|g| !g.name.is_empty()) else {
        return nil();
    };
    Ok(MultiValue::from_iter([
        text(lua, &guild.name)?,
        text(lua, &guild.rank_name)?,
        num(guild.rank),
    ]))
}

/// A player's name with its PvP rank title at a time, as the recorder's client worded it; nil
/// before the movement file gives one.
fn get_unit_pvp_name(lua: &Lua, args: MultiValue) -> mlua::Result<Value> {
    let usage = "Usage: C_CombatLogReplay.GetUnitPVPName(unitIndex, time)";
    let Some((r, i, t)) = unit_arg(lua, &args, usage, true)? else {
        return Ok(Value::Nil);
    };
    match recording::pvp_name_at(unit_of(&r, i), t) {
        Some(name) => text(lua, name),
        None => Ok(Value::Nil),
    }
}

/// The time of day the recorder's world was lit by at a time (the movement file's `GAME_TIME`
/// lines), nil without them.
fn get_time_of_day(lua: &Lua, args: MultiValue) -> mlua::Result<Value> {
    let t = time_ms(lua, &arg(&args, 0));
    Ok(loaded(lua)
        .and_then(|r| recording::time_of_day_at(&r, t))
        .map_or(Value::Nil, num))
}

/// The times the unit died in the stretch (its `UNIT_DIED` lines), for a viewer that marks them
/// once rather than reading every event.
fn get_unit_deaths(lua: &Lua, args: MultiValue) -> mlua::Result<Table> {
    let usage = "Usage: C_CombatLogReplay.GetUnitDeaths(unitIndex)";
    let found = unit_arg(lua, &args, usage, false)?;
    let out = lua.create_table()?;
    let Some((r, i, _)) = found else {
        return Ok(out);
    };
    let deaths = unit_of(&r, i).deaths.iter().filter(|death| death.from >= 0);
    for (n, death) in deaths.enumerate() {
        out.raw_set(n + 1, seconds(i64::from(death.from)))?;
    }
    Ok(out)
}

/// An `ItemTransmogInfoMixin` table, as `Model::TryOn::PushTransmogInfo` makes one.
fn transmog_info(lua: &Lua, item: u32, illusion: u32) -> mlua::Result<Table> {
    let info = lua.create_table()?;
    if let Value::Table(mixin) = lua.globals().get::<Value>("ItemTransmogInfoMixin")? {
        for pair in mixin.pairs::<Value, Value>() {
            let (k, v) = pair?;
            info.raw_set(k, v)?;
        }
    }
    info.raw_set("appearanceID", item)?;
    info.raw_set("secondaryAppearanceID", 0)?;
    info.raw_set("illusionID", illusion)?;
    Ok(info)
}

/// Each body the player had, from the time it took it: a list the viewer reads once. The items
/// are what its model shows, as `CGPlayer_C::ApplyEquipmentDisplay` (`0x005ED700`) leaves a hidden
/// helm or cloak off.
fn get_unit_appearances(lua: &Lua, args: MultiValue) -> mlua::Result<Table> {
    let usage = "Usage: C_CombatLogReplay.GetUnitAppearances(unitIndex)";
    let found = unit_arg(lua, &args, usage, false)?;
    let out = lua.create_table()?;
    let Some((r, i, _)) = found else {
        return Ok(out);
    };
    for (n, (t, a)) in unit_of(&r, i).appearances.iter().enumerate() {
        let row = lua.create_table()?;
        row.raw_set("time", seconds(i64::from(*t)))?;
        row.raw_set("raceID", a.race)?;
        row.raw_set("classID", a.class_id)?;
        row.raw_set("sex", a.sex)?;
        row.raw_set("skin", a.skin)?;
        row.raw_set("face", a.face)?;
        row.raw_set("hairStyle", a.hair_style)?;
        row.raw_set("hairColor", a.hair_color)?;
        row.raw_set("facialHair", a.facial_hair)?;
        if !a.emblem.contains(&-1) {
            row.raw_set("emblemStyle", a.emblem[0])?;
            row.raw_set("emblemColor", a.emblem[1])?;
            row.raw_set("emblemBorderStyle", a.emblem[2])?;
            row.raw_set("emblemBorderColor", a.emblem[3])?;
            row.raw_set("emblemBackgroundColor", a.emblem[4])?;
        }
        let items = lua.create_table()?;
        for slot in 0..a.items.len() {
            let hidden = (a.hide_helm && slot == INVSLOT_HEAD - 1)
                || (a.hide_cloak && slot == INVSLOT_BACK - 1);
            let (item, enchant) = if hidden {
                (0, 0)
            } else {
                (a.items[slot], a.enchants[slot])
            };
            items.raw_set(slot + 1, transmog_info(lua, item, enchant)?)?;
        }
        row.raw_set("items", items)?;
        out.raw_set(n + 1, row)?;
    }
    Ok(out)
}

/// A game object's name: the recorder's, else the client's record for it.
fn object_name(lua: &Lua, object: &recording::GameObject) -> String {
    if !object.name.is_empty() {
        return object.name.clone();
    }
    if object.object_id == 0 {
        return String::new();
    }
    pfui_host::data_loads::object_record(lua, object.object_id)
        .map(|record| record.name)
        .unwrap_or_default()
}

fn get_game_objects(lua: &Lua) -> mlua::Result<Table> {
    let out = lua.create_table()?;
    let Some(r) = loaded(lua) else {
        return Ok(out);
    };
    for (n, object) in r.objects.iter().enumerate() {
        let row = lua.create_table()?;
        row.raw_set("guid", object.guid.as_str())?;
        let name = object_name(lua, object);
        if !name.is_empty() {
            row.raw_set("name", name)?;
        }
        row.raw_set("gameObjectID", object.object_id)?;
        out.raw_set(n + 1, row)?;
    }
    Ok(out)
}

/// Where a game object is, how it is turned, and what it shows at the time. The rotation is the
/// quaternion the client turns the model by, as the angles of a ModelSceneActor: yaw about Z, then
/// pitch about Y, then roll about X.
fn get_game_object_info(lua: &Lua, args: MultiValue) -> mlua::Result<MultiValue> {
    let (Some(index), Some(_)) = (number(lua, &arg(&args, 0)), number(lua, &arg(&args, 1))) else {
        return Err(mlua::Error::runtime(
            "Usage: C_CombatLogReplay.GetGameObjectInfo(objectIndex, time)",
        ));
    };
    let t = time_ms(lua, &arg(&args, 1));
    let Some(r) = loaded(lua) else {
        return nil();
    };
    let index = index as i64;
    if index < 1 || index > r.objects.len() as i64 {
        return nil();
    }
    let Some(look) = recording::object_look_at(&r.objects[index as usize - 1], t) else {
        return nil();
    };
    let [x, y, z, w] = look.rotation.map(f64::from);
    let mut yaw = (2.0 * (w * z + x * y)).atan2(1.0 - 2.0 * (y * y + z * z));
    if yaw < 0.0 {
        yaw += std::f64::consts::TAU;
    }
    let pitch = (2.0 * (w * y - z * x)).clamp(-1.0, 1.0).asin();
    let roll = (2.0 * (w * x + y * z)).atan2(1.0 - 2.0 * (x * x + y * y));
    Ok(MultiValue::from_iter([
        num(look.x),
        num(look.y),
        num(look.z),
        num(yaw),
        num(pitch),
        num(roll),
        num(look.scale),
        num(look.display),
        num(look.kind),
        num(look.state),
        num(look.flags),
        unit_index(look.owner),
    ]))
}

fn get_ground_areas(lua: &Lua) -> mlua::Result<Table> {
    let out = lua.create_table()?;
    let Some(r) = loaded(lua) else {
        return Ok(out);
    };
    for (n, area) in r.areas.iter().enumerate() {
        let row = lua.create_table()?;
        row.raw_set("spellID", area.spell_id)?;
        if area.caster >= 0 {
            row.raw_set("sourceIndex", area.caster + 1)?;
        }
        row.raw_set("x", area.x)?;
        row.raw_set("y", area.y)?;
        row.raw_set("z", area.z)?;
        row.raw_set("facing", area.facing)?;
        row.raw_set("radius", area.radius)?;
        // The low byte of DYNAMICOBJECT_BYTES, the type the world's loaded hook gates its sizing
        // on (0x005D5368).
        row.raw_set("areaType", area.bytes & 0xFF)?;
        row.raw_set("startTime", seconds(i64::from(area.span.from)))?;
        if area.span.to != i32::MAX {
            row.raw_set("endTime", seconds(i64::from(area.span.to)))?;
        }
        out.raw_set(n + 1, row)?;
    }
    Ok(out)
}

/// Installs the getters on `api` (`C_CombatLogReplay`).
pub(super) fn install(lua: &Lua, api: &Table) -> mlua::Result<()> {
    api.set("GetUnitPosition", lua.create_function(get_unit_position)?)?;
    api.set("GetUnitLook", lua.create_function(get_unit_look)?)?;
    api.set("GetUnitHeldItem", lua.create_function(get_unit_held_item)?)?;
    api.set("GetEvents", lua.create_function(get_events)?)?;
    api.set("GetUnitWeapons", lua.create_function(get_unit_weapons)?)?;
    api.set("GetUnitHealth", lua.create_function(get_unit_health)?)?;
    api.set("GetUnitPower", lua.create_function(get_unit_power)?)?;
    api.set("GetUnitState", lua.create_function(get_unit_state)?)?;
    api.set(
        "GetUnitSelectionColor",
        lua.create_function(get_unit_selection_color)?,
    )?;
    api.set("GetUnitAuras", lua.create_function(get_unit_auras)?)?;
    api.set("GetUnitCast", lua.create_function(get_unit_cast)?)?;
    api.set(
        "GetUnitRaidTargetIndex",
        lua.create_function(get_unit_raid_target_index)?,
    )?;
    api.set("GetUnitGuild", lua.create_function(get_unit_guild)?)?;
    api.set("GetUnitPVPName", lua.create_function(get_unit_pvp_name)?)?;
    api.set("GetTimeOfDay", lua.create_function(get_time_of_day)?)?;
    api.set("GetUnitDeaths", lua.create_function(get_unit_deaths)?)?;
    api.set(
        "GetUnitAppearances",
        lua.create_function(get_unit_appearances)?,
    )?;
    api.set(
        "GetGameObjects",
        lua.create_function(|lua, ()| get_game_objects(lua))?,
    )?;
    api.set(
        "GetGameObjectInfo",
        lua.create_function(get_game_object_info)?,
    )?;
    api.set(
        "GetGroundAreas",
        lua.create_function(|lua, ()| get_ground_areas(lua))?,
    )?;
    Ok(())
}
