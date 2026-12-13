//! Caster displays read streamed school modifiers and each unit's casting-speed descriptor.
//!
//! Follows ClassicAPI's `unit/SpellHaste.cpp`, `unit/Speed.cpp`, `spell/BonusDamage.cpp`.

use mlua::{Lua, Value};
use std::collections::HashMap;

#[derive(Default)]
struct Stats {
    damage: [i64; 7],
    cast_speeds: HashMap<u64, f32>,
    speeds: HashMap<u64, [f32; 3]>,
}

pub fn set_damage(lua: &Lua, damage: [i64; 7]) {
    if let Some(mut stats) = lua.app_data_mut::<Stats>() {
        stats.damage = damage;
    }
}

/// Each unit's UNIT_MOD_CAST_SPEED. A unit whose value changed raises `UNIT_SPELL_HASTE` once
/// per token naming it, and to the frames that registered its GUID: ClassicAPI names field 139's
/// slot in the engine's unit-field event table (`unit/SpellHaste.cpp`), so the engine's own
/// watcher signals it on a change.
pub fn set_cast_speeds(lua: &Lua, speeds: impl IntoIterator<Item = (u64, f32)>) {
    let changed: Vec<u64> = {
        let Some(mut stats) = lua.app_data_mut::<Stats>() else {
            return;
        };
        let speeds: HashMap<u64, f32> = speeds.into_iter().collect();
        let mut changed: Vec<u64> = speeds
            .iter()
            .filter(|(guid, speed)| {
                stats
                    .cast_speeds
                    .get(guid)
                    .is_some_and(|before| before.to_bits() != speed.to_bits())
            })
            .map(|(guid, _)| *guid)
            .collect();
        changed.sort_unstable();
        stats.cast_speeds = speeds;
        changed
    };
    for guid in changed {
        super::fire_unit_event(lua, "UNIT_SPELL_HASTE", guid, Vec::new());
    }
}

/// Each visible unit's `[current, run, swim]` speed in yards per second.
pub fn set_speeds(lua: &Lua, speeds: impl IntoIterator<Item = (u64, [f32; 3])>) {
    if let Some(mut stats) = lua.app_data_mut::<Stats>() {
        stats.speeds.clear();
        stats.speeds.extend(speeds);
    }
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(Stats::default());
    // current, run, flight, swim; 1.12 has no flight, and a unit out of view answers zeros.
    lua.globals().set(
        "GetUnitSpeed",
        lua.create_function(|lua, unit: Value| {
            // `IsString`: a string or a number, else the usage.
            if !matches!(
                unit,
                Value::String(_) | Value::Integer(_) | Value::Number(_)
            ) {
                return Err(mlua::Error::runtime("Usage: GetUnitSpeed(\"unit\")"));
            }
            let guid = lua.coerce_string(unit)?.and_then(|unit| {
                super::units::guid(lua, &unit.to_string_lossy())
                    .ok()
                    .flatten()
            });
            let stats = lua.app_data_ref::<Stats>().expect("player stats");
            let [current, run, swim] = guid
                .and_then(|guid| stats.speeds.get(&guid))
                .copied()
                .unwrap_or_default();
            Ok((f64::from(current), f64::from(run), 0.0, f64::from(swim)))
        })?,
    )?;
    lua.globals().set(
        "GetSpellBonusDamage",
        lua.create_function(|lua, school: Value| {
            // A number truncated (`static_cast<int>`), anything else 0; schools 1-7 only.
            let school = lua
                .coerce_number(school)?
                .map_or(0, crate::script::binding_abi::ftol);
            let Some(index) = usize::try_from(school - 1).ok().filter(|i| *i < 7) else {
                return Err(mlua::Error::runtime("Usage: GetSpellBonusDamage(school)"));
            };
            Ok(lua.app_data_ref::<Stats>().expect("player stats").damage[index])
        })?,
    )?;
    // ClassicAPI's `GetSpellBonusHealing()` (`spell/BonusDamage.cpp`): the derived healing bonus,
    // summed at the call ([`super::spell_state::bonus_healing`]).
    lua.globals().set(
        "GetSpellBonusHealing",
        lua.create_function(|lua, ()| Ok(super::spell_state::bonus_healing(lua) as f64))?,
    )?;
    lua.globals().set(
        "UnitSpellHaste",
        lua.create_function(|lua, unit: Value| {
            // `IsString`: a string or a number, else the usage.
            if !matches!(
                unit,
                Value::String(_) | Value::Integer(_) | Value::Number(_)
            ) {
                return Err(mlua::Error::runtime("Usage: UnitSpellHaste(\"unit\")"));
            }
            let guid = lua.coerce_string(unit)?.and_then(|unit| {
                super::units::guid(lua, &unit.to_string_lossy())
                    .ok()
                    .flatten()
            });
            let stats = lua.app_data_ref::<Stats>().expect("player stats");
            let speed = guid
                .and_then(|guid| stats.cast_speeds.get(&guid))
                .copied()
                .filter(|speed| speed.is_finite() && *speed > 0.0);
            Ok(speed.map_or(0.0, |speed| (1.0 / f64::from(speed) - 1.0) * 100.0))
        })?,
    )?;
    Ok(())
}
