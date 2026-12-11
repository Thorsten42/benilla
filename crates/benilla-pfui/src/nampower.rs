//! Nampower's aura, death and cast-info events and `DisenchantAll`. No Windows code or DLL is
//! loaded.
//!
//! Follows Nampower's `auras.cpp`, `player_scripts.cpp`.

use benilla_ui::script::{pfui_host, ScriptValue};
use mlua::{Lua, Value};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Aura {
    pub slot: u8,
    pub spell: u32,
    pub stacks: u8,
    pub level: u8,
    pub visible: bool,
}

#[derive(Default)]
struct State {
    auras: HashMap<u64, Vec<Aura>>,
    targets: HashMap<u64, u64>,
    gcd_end: f64,
    durations: HashMap<u8, (u32, f64)>,
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(State::default());
    let bridge = lua.create_table()?;
    let actions = lua.named_registry_value::<mlua::Table>("benilla.pfui.attribute_actions")?;
    bridge.set("namedCast", actions.get::<mlua::Function>("namedCast")?)?;
    bridge.set("bookCast", actions.get::<mlua::Function>("bookCast")?)?;
    bridge.set("queueScript", actions.get::<mlua::Function>("queueScript")?)?;
    bridge.set("cancelQueue", actions.get::<mlua::Function>("cancelQueue")?)?;
    bridge.set(
        "registerCVar",
        lua.create_function(|lua, (name, default): (String, String)| {
            benilla_ui::script::register_extension_cvar(lua, &name, &default)
        })?,
    )?;
    // Whether the spell is in one of the player's first 32 aura slots, the ones
    // `CancelPlayerAuraSpellId` searches.
    bridge.set(
        "playerAuraIn32",
        lua.create_function(|lua, spell: u32| {
            let me = player(lua);
            Ok(lua.app_data_ref::<State>().is_some_and(|state| {
                state
                    .auras
                    .get(&me)
                    .is_some_and(|auras| auras.iter().any(|a| a.slot < 32 && a.spell == spell))
            }))
        })?,
    )?;
    bridge.set(
        "auraDuration",
        lua.create_function(|lua, slot: i64| {
            if !(0..48).contains(&slot) || player(lua) == 0 {
                return Ok(None);
            }
            let slot = slot as u8;
            let state = lua.app_data_ref::<State>().expect("Nampower state");
            let spell = state
                .auras
                .get(&player(lua))
                .and_then(|auras| auras.iter().find(|a| a.slot == slot))
                .map_or(0, |a| a.spell);
            let end = state
                .durations
                .get(&slot)
                .filter(|(id, _)| spell != 0 && (*id == 0 || *id == spell))
                .map_or(0.0, |(_, end)| *end);
            let result = lua.create_table()?;
            result.raw_set(1, spell)?;
            result.raw_set(2, ((end - now(lua)).max(0.0) * 1000.0).floor())?;
            result.raw_set(3, (end * 1000.0).floor())?;
            Ok(Some(result))
        })?,
    )?;
    bridge.set(
        "castInfo",
        lua.create_function(|lua, ()| {
            let Some(cast) = pfui_host::casts::player_cast(lua) else {
                return Ok(None);
            };
            let now = now(lua);
            let info = lua.create_table()?;
            let target = lua
                .app_data_ref::<State>()
                .and_then(|s| s.targets.get(&player(lua)).copied())
                .unwrap_or(0);
            info.set(
                "castId",
                cast.cast_guid
                    .rsplit('-')
                    .next()
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0),
            )?;
            info.set("spellId", cast.spell_id)?;
            info.set("guid", format!("0x{target:016X}"))?;
            info.set("castType", if cast.channel { 3 } else { 0 })?;
            info.set("castStartS", cast.start_ms / 1000.0)?;
            info.set("castEndS", cast.end_ms / 1000.0)?;
            info.set("castRemainingMs", (cast.end_ms - now * 1000.0).max(0.0))?;
            info.set("castDurationMs", (cast.end_ms - cast.start_ms).max(0.0))?;
            let end = lua.app_data_ref::<State>().map_or(0.0, |s| s.gcd_end);
            info.set("gcdEndS", end)?;
            info.set("gcdRemainingMs", ((end - now) * 1000.0).max(0.0))?;
            Ok(Some(info))
        })?,
    )?;
    lua.load(include_str!("nampower.lua"))
        .set_name("@benilla-pfui/nampower.lua")
        .call::<()>(bridge)?;
    install_disenchant_all(lua)
}

/// The runs `DisenchantAll` asked for since the host last took them: the filter as typed and
/// whether soulbound items count.
#[derive(Default)]
struct DisenchantAsks(Vec<(String, bool)>);

/// Whether a `DisenchantAll` ask waits for the host.
pub fn has_disenchant_asks(lua: &Lua) -> bool {
    lua.app_data_ref::<DisenchantAsks>()
        .is_some_and(|asks| !asks.0.is_empty())
}

/// The asks for the host's sequencer (`benilla-app`'s `pfui::disenchant`), which parses the filter.
pub fn take_disenchant_asks(lua: &Lua) -> Vec<(String, bool)> {
    lua.app_data_mut::<DisenchantAsks>()
        .map(|mut asks| std::mem::take(&mut asks.0))
        .unwrap_or_default()
}

/// Nampower's `DisenchantAll(itemIdOrName | quality, [includeSoulbound])` -> 1: queue a run of
/// Disenchant over the matching bag items; the host runs it. A filter that is neither a number nor
/// a string raises the DLL's usage text, and a player without Disenchant (13262) its "You do not
/// have the Disenchant spell"; `includeSoulbound` counts when it is a nonzero number.
fn install_disenchant_all(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(DisenchantAsks::default());
    lua.globals().set(
        "DisenchantAll",
        lua.create_function(|lua, (filter, soulbound): (Value, Value)| {
            let filter = match &filter {
                Value::Integer(n) => n.to_string(),
                Value::Number(n) => (*n as i64).to_string(),
                Value::String(s) => s.to_str()?.to_string(),
                _ => {
                    return Err(mlua::Error::runtime(
                        "Usage: DisenchantAll(itemIdOrName, [includeSoulbound]) or \
                         DisenchantAll(quality, [includeSoulbound])\n\
                         quality: \"greens\", \"blues\", \"purples\", or combinations like \
                         \"greens|blues\" or \"greens|blues|purples\"\n\
                         itemIdOrName: item ID (number) or item name (string)\n\
                         includeSoulbound: optional number - pass 1 to include soulbound items \
                         (defaults to 0)",
                    ))
                }
            };
            let knows = lua
                .globals()
                .get::<mlua::Function>("IsPlayerSpell")
                .and_then(|f| f.call::<bool>(13_262))
                .unwrap_or(false);
            if !knows {
                return Err(mlua::Error::runtime("You do not have the Disenchant spell"));
            }
            // `lua_isnumber` takes a numeric string too.
            let include_soulbound = match soulbound {
                Value::Integer(n) => n != 0,
                Value::Number(n) => n != 0.0,
                Value::String(s) => s
                    .to_str()
                    .ok()
                    .and_then(|s| s.trim().parse::<f64>().ok())
                    .is_some_and(|n| n != 0.0),
                _ => false,
            };
            if let Some(mut asks) = lua.app_data_mut::<DisenchantAsks>() {
                asks.0.push((filter, include_soulbound));
            }
            Ok(1)
        })?,
    )
}

pub fn installed(lua: &Lua) -> bool {
    lua.app_data_ref::<State>().is_some()
}

pub fn set_gcd_end(lua: &Lua, end: f64) {
    if let Some(mut state) = lua.app_data_mut::<State>() {
        state.gcd_end = end;
    }
}

pub fn update_duration(lua: &Lua, slot: u8, spell: u32, remaining_ms: u32) {
    let end = if remaining_ms == 0 {
        0.0
    } else {
        now(lua) + f64::from(remaining_ms) / 1000.0
    };
    if let Some(mut state) = lua.app_data_mut::<State>() {
        state.durations.insert(slot, (spell, end));
    }
}

/// `UNIT_DIED`, after the engine's combat-log death call (`UnitCombatLogUnitDead`, `0x62c160`)
/// for the unit it names: every alive-to-dead edge the health watcher takes, a death line printed
/// or not.
pub fn unit_died(lua: &Lua, guid: u64) {
    fire(
        lua,
        None,
        "UNIT_DIED",
        vec![ScriptValue::Str(format!("0x{guid:016X}"))],
    );
}

pub fn player(lua: &Lua) -> u64 {
    lua.globals()
        .get::<mlua::Function>("GetPlayerGuid")
        .and_then(|f| f.call::<Option<String>>(()))
        .ok()
        .flatten()
        .and_then(|s| u64::from_str_radix(s.trim_start_matches("0x"), 16).ok())
        .unwrap_or(0)
}

pub fn now(lua: &Lua) -> f64 {
    lua.globals()
        .get::<mlua::Function>("GetTime")
        .and_then(|f| f.call::<f64>(()))
        .unwrap_or(0.0)
}

/// A Nampower setting as Nampower reads it: the CVar's integer value, `atoi` of its text (leading
/// blanks, a sign, then digits; 0 when there are none).
pub fn cvar(lua: &Lua, name: &str) -> f64 {
    let text = benilla_ui::script::cvar_text(lua, name).unwrap_or_default();
    let text = text.trim_start();
    let (sign, digits) = match text.as_bytes().first() {
        Some(b'-') => (-1.0, &text[1..]),
        Some(b'+') => (1.0, &text[1..]),
        _ => (1.0, text),
    };
    let end = digits
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(digits.len());
    sign * digits[..end].parse::<f64>().unwrap_or(0.0)
}

pub fn fire(lua: &Lua, gate: Option<&str>, event: &str, args: Vec<ScriptValue>) {
    if gate.is_none_or(|name| cvar(lua, name) != 0.0) {
        pfui_host::fire_pfui_event(lua, event, args);
    }
}

pub fn target(lua: &Lua, caster: u64, target: u64) {
    if let Some(mut state) = lua.app_data_mut::<State>() {
        state.targets.insert(caster, target);
    }
}

/// Descriptor edges use raw slots; Lua indices skip hidden auras and holes in each half.
pub fn auras(lua: &Lua, guid: u64, incoming: Vec<Aura>) {
    auras_at(lua, guid, incoming, player(lua));
}

/// [`auras`] with [`player`] given: a call into the VM, which the host makes once for a frame's
/// units.
pub fn auras_at(lua: &Lua, guid: u64, mut incoming: Vec<Aura>, me: u64) {
    incoming.sort_by_key(|a| a.slot);
    let previous = {
        let Some(mut state) = lua.app_data_mut::<State>() else {
            return;
        };
        let previous = state
            .auras
            .insert(guid, incoming.clone())
            .unwrap_or_default();
        if guid == me {
            for old in &previous {
                if !incoming.iter().any(|a| a.slot == old.slot) {
                    state.durations.remove(&old.slot);
                }
            }
            for aura in &incoming {
                if let Some((id, _)) = state.durations.get_mut(&aura.slot) {
                    // Duration packets can precede the descriptor that names a new aura.
                    if *id == 0 {
                        *id = aura.spell;
                    }
                }
            }
        }
        previous
    };
    let index = |list: &[Aura], aura: &Aura| -> i64 {
        if !aura.visible {
            return 0;
        }
        list.iter()
            .filter(|a| a.visible && (a.slot < 32) == (aura.slot < 32))
            .position(|a| a.slot == aura.slot)
            .map_or(0, |i| i as i64 + 1)
    };
    let mut events = Vec::new();
    for old in &previous {
        if !incoming
            .iter()
            .any(|a| a.slot == old.slot && a.spell == old.spell)
        {
            events.push((
                Aura {
                    stacks: 0,
                    level: 0,
                    ..*old
                },
                index(&previous, old),
                false,
                1,
            ));
        }
    }
    for new in &incoming {
        match previous
            .iter()
            .find(|a| a.slot == new.slot && a.spell == new.spell)
        {
            None => events.push((*new, index(&incoming, new), true, 0)),
            Some(old) if old.stacks != new.stacks => {
                events.push((*new, index(&incoming, new), new.stacks > old.stacks, 2))
            }
            _ => (),
        }
    }
    for (aura, index, added, state) in events {
        let event = format!(
            "{}_{}_{}",
            if aura.slot < 32 { "BUFF" } else { "DEBUFF" },
            if added { "ADDED" } else { "REMOVED" },
            if guid == me { "SELF" } else { "OTHER" }
        );
        fire(
            lua,
            None,
            &event,
            vec![
                ScriptValue::Str(format!("0x{guid:016X}")),
                ScriptValue::Int(index),
                ScriptValue::Int(i64::from(aura.spell)),
                ScriptValue::Int(i64::from(aura.stacks)),
                ScriptValue::Int(i64::from(aura.level)),
                ScriptValue::Int(i64::from(aura.slot)),
                ScriptValue::Int(state),
            ],
        );
    }
}

pub fn retain_units(lua: &Lua, present: &HashSet<u64>) {
    if let Some(mut state) = lua.app_data_mut::<State>() {
        state.auras.retain(|guid, _| present.contains(guid));
        state.targets.retain(|guid, _| present.contains(guid));
    }
}

pub fn reset(lua: &Lua) {
    lua.set_app_data(State::default());
}

#[cfg(test)]
#[path = "nampower_tests.rs"]
mod tests;
