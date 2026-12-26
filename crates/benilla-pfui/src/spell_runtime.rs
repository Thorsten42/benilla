//! `C_Spell`'s four gameplay getters. What a spell is comes off its `Spell.dbc` record; what the
//! player's state makes of it is asked at the call: the cost, the cooldown list, the usable walk
//! and the range measure. With no host lent a getter has the record alone.
//!
//! Follows ClassicAPI's `spell/InRange.cpp`, `spell/Usable.cpp`, `spell/Cooldown.cpp`,
//! `spell/PowerCost.cpp`.

use super::Spell;
use benilla_ui::script::live::ask;
use benilla_ui::script::pfui_host::spell_effective::{spell_effective, SpellInRangeQuery};
use benilla_ui::script::pfui_host::{self, units};
use benilla_ui::script::{CooldownQuery, CooldownSource, CooldownSourceQuery};
use mlua::{Lua, Table, Value};
use std::{collections::BTreeMap, rc::Rc};

/// `Spell::Usable::Compute`: `(usable, noMana)` for spell `id`. A pet-book slot (`pet`) takes the
/// pet's path (`ComputePet`); a spell the player's book lacks and the pet's holds does too; any
/// other the player's verdict.
pub(crate) fn usable(lua: &Lua, id: u32, pet: bool) -> (bool, bool) {
    let answer = if pet || pfui_host::pet_book_spell(lua, id) {
        ask(lua, &pfui_host::PetSpellUsableQuery(id))
    } else {
        ask(lua, &pfui_host::SpellUsableQuery(id))
    };
    answer.unwrap_or((false, false))
}

/// `SourceOf`: where the cooldown of `duration` seconds that spell `id` reports comes from, on the
/// pet's list for `pet`; the empty source without one.
pub(crate) fn cooldown_source(lua: &Lua, id: u32, pet: bool, duration: f64) -> CooldownSource {
    (duration > 0.0)
        .then(|| ask(lua, &CooldownSourceQuery(id, pet)))
        .flatten()
        .unwrap_or_default()
}

/// `PushInfo`: a `SpellCooldownInfo` of a cooldown in seconds; `source` for a spell's, `None` for an
/// item's.
pub(crate) fn cooldown_info(
    lua: &Lua,
    start: f64,
    duration: f64,
    enabled: bool,
    source: Option<CooldownSource>,
) -> mlua::Result<Table> {
    let info = lua.create_table()?;
    info.set("startTime", start)?;
    info.set("duration", duration)?;
    info.set("isEnabled", enabled)?;
    info.set("isActive", enabled && start != 0.0 && duration != 0.0)?;
    info.set("modRate", 1.0)?;
    let Some(source) = source else {
        return Ok(info);
    };
    info.set("isOnGCD", source.global)?;
    if source.category != 0 {
        info.set("activeCategory", source.category)?;
    }
    // The time left on the cooldown reported, whatever it comes from.
    if source.remaining_ms != 0 {
        let left = f64::from(source.remaining_ms) / 1000.0;
        info.set("timeUntilEndOfStartRecovery", left)?;
    }
    Ok(info)
}

pub(super) fn install(lua: &Lua, records: Rc<BTreeMap<u32, Spell>>) -> mlua::Result<()> {
    let api: Table = lua.globals().get("C_Spell")?;
    let r = records.clone();
    api.set(
        "GetSpellPowerCost",
        lua.create_function(move |lua, input: Value| {
            let Some(id) = units::spell_identifier(lua, input)? else {
                return Ok(None);
            };
            let Some(spell) = r.get(&id) else {
                return Ok(None);
            };
            // The player's cost as of the call, stored (rage in tenths); -1 with no player.
            let stored =
                spell_effective(lua, id).map_or(i64::from(spell.cost), |now| now.cost.into());
            if stored == -1 {
                return Ok(None);
            }
            // Deviation: a cost the cost SpellMod drives below 0 reads 0 (no cost), because the
            // DLL casts it to unsigned and shows billions.
            let stored = u32::try_from(stored).unwrap_or(0);
            // The getter shows it on the display scale, `0x6e7130`'s table.
            let divisor = match spell.power_type {
                1 => 10,
                4 => 1000,
                _ => 1,
            };
            let amount = stored / divisor;
            if amount == 0 && spell.record.cost_percent == 0 {
                return Ok(None);
            }
            let entry = lua.create_table()?;
            let kind = units::power_type_of_slot(spell.power_type);
            entry.set("type", kind)?;
            entry.set("name", units::power_type_token(kind))?;
            entry.set("cost", amount)?;
            entry.set("minCost", amount)?;
            entry.set("costPercent", spell.record.cost_percent)?;
            entry.set("costPerSec", 0)?;
            entry.set("requiredAuraID", 0)?;
            entry.set("hasRequiredAura", false)?;
            let result = lua.create_table()?;
            result.set(1, entry)?;
            Ok(Some(result))
        })?,
    )?;
    api.set(
        "GetSpellCooldown",
        lua.create_function(move |lua, input: Value| {
            let Some(id) = units::spell_identifier(lua, input)? else {
                return Ok(None);
            };
            // `FindSpellbookSlot`: a spell in the pet's book alone reads the pet's list.
            let pet = pfui_host::pet_book_spell(lua, id);
            // `0x6e2ea0` on the pet's list or the player's; a cold spell's empty answer is no
            // cooldown.
            let live = if pet {
                match ask(lua, &CooldownQuery::PetSpell(id)) {
                    Some(live) => live,
                    None => return Ok(None),
                }
            } else {
                if !records.contains_key(&id) {
                    return Ok(None);
                }
                ask(lua, &CooldownQuery::Spell(id)).flatten()
            };
            let (start, duration, enabled) = live.unwrap_or((0, 0, true));
            let now = pfui_host::now(lua);
            let duration = f64::from(duration) / 1000.0;
            let start = start as f64 / 1000.0;
            let (start, duration) = match enabled {
                // A cooldown on hold runs from now until an event starts it.
                false => (now, duration),
                true if now >= start + duration => (0.0, 0.0),
                true => (start, duration),
            };
            let source = cooldown_source(lua, id, pet, duration);
            cooldown_info(lua, start, duration, enabled, Some(source)).map(Some)
        })?,
    )?;
    api.set(
        "IsSpellUsable",
        lua.create_function(|lua, input: Value| {
            let Some(id) = units::spell_identifier(lua, input)? else {
                return Ok((false, false));
            };
            Ok(usable(lua, id, false))
        })?,
    )?;
    api.set(
        "IsSpellInRange",
        lua.create_function(|lua, (input, token): (Value, Value)| {
            // `IsString`: a number names a unit as its text; anything else is no unit, no answer.
            let token = match token {
                Value::String(s) => s.to_str()?.to_string(),
                Value::Integer(n) => n.to_string(),
                Value::Number(n) => n.to_string(),
                _ => return Ok(None),
            };
            let Some(guid) = units::guid(lua, &token)? else {
                return Ok(None);
            };
            // `Spell::Arg::Resolve`: an ID takes its book from the host; a name the book the
            // resolver found it in.
            let (id, pet) = units::spell_arg(lua, &input)?;
            let Some(spell) = u32::try_from(id).ok().filter(|id| *id > 0) else {
                return Ok(None);
            };
            Ok(ask(lua, &SpellInRangeQuery { spell, guid, pet }).flatten())
        })?,
    )
}
