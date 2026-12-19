//! ClassicAPI's `InteractUnit(unit[, exactMatch])` and
//! `C_PlayerInteractionManager.InteractUnit(unit[, exactMatch[, looseTargeting]])`
//! (`unit/Interact.cpp`): the world right-click on a unit, `InteractWithObjectByClick`
//! (`0x492820`), which selects the unit and runs its interaction: a vendor opens, a corpse loots.
//!
//! The unit is a unit token, or any other text naming the nearest unit whose name starts with it
//! (the whole name with `exactMatch`). "anyinteract" is what the Interact Key uses: the target
//! you can interact with now, else the soft interact object ([`super::soft_targets`]);
//! "anyleftinteract" does nothing and answers false. A loose call (the manager's default) with a
//! "soft…" or "any…" token fires `PLAYER_SOFT_TARGET_INTERACTION`. The click is the nameplate
//! click's script call, the same engine leg. `InteractUnit` answers 1 or nil, the manager's
//! form true or false: whether a unit was found to click.
//!
//! Follows ClassicAPI's `unit/Interact.cpp`.
// A soft interact pick that is a GameObject (a herb, a mailbox) is clicked too: the engine leg
// uses it without selecting it. "mouseover" is whatever won the world pick (`0xb4e2c8`), a unit,
// a game object or a corpse; the name search runs over all three (`TYPEMASK_OBJECT`), a game
// object by its record's name and a corpse by its owner's.
//
// A loose call selects for a loose reason (`Target::Reason::SelectFor`): `InteractKey` for a soft or
// `any…` token, else `Auto`. A target the player chose stays while the interaction runs (the click
// interacts without selecting), and over a loose target `Auto` gives way only as `Admit` lets it.

use mlua::{Lua, Value};

use crate::script::live::LiveQuery;
use crate::script::nameplate::{PlateAction, PlateClick};
use crate::script::{CorpsePlateQuery, Model, ObjectPlateQuery, ScriptCall};

/// The guid the world pick published (`0xb4e2c8`): the nearer game object, else the unit or the
/// corpse under the cursor.
pub struct MouseoverObjectQuery;

impl LiveQuery for MouseoverObjectQuery {
    type Answer = Option<u64>;
}

/// The game objects and corpses in view, each with its squared distance from the player, for
/// the name search's non-unit half.
pub struct ObjectsInViewQuery;

impl LiveQuery for ObjectsInViewQuery {
    type Answer = Vec<(u64, f64)>;
}

/// The unit `token` names for an interaction, by ClassicAPI's rules.
fn resolve(lua: &Lua, token: &str, exact: bool) -> Option<u64> {
    let lower = token.to_ascii_lowercase();
    if lower == "anyleftinteract" {
        return None;
    }
    if lower == "mouseover" {
        return crate::script::live::ask(lua, &MouseoverObjectQuery).flatten();
    }
    if let Some(guid) = super::auras::unit_guid(lua, &lower) {
        return Some(guid);
    }
    let as_value = lua.create_string(&lower).map(Value::String).ok();
    if as_value.is_some_and(|v| super::macro_verbs::is_unit_token(&v)) {
        return None;
    }
    nearest_named(lua, &lower, exact)
}

/// The nearest object whose name starts with `name` (equals it with `exact`), without regard to
/// case: a unit, a game object by its record's name, a corpse by its owner's; by distance, a unit
/// with none last.
fn nearest_named(lua: &Lua, name: &str, exact: bool) -> Option<u64> {
    // `FindGuidByName`: an empty name names nothing.
    if name.is_empty() {
        return None;
    }
    let matches = |candidate: &str| {
        let candidate = candidate.to_ascii_lowercase();
        if exact {
            candidate == name
        } else {
            candidate.starts_with(name)
        }
    };
    let units: Vec<u64> = super::units::named_units(lua, |unit| matches(unit));
    let mut best: Option<(u64, f64)> = {
        let model = lua.app_data_ref::<Model>()?;
        units
            .into_iter()
            .map(|g| {
                let d = model
                    .unit_reach
                    .get(&g)
                    .map_or(f64::INFINITY, |r| r.dist_sq);
                (g, d)
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
    };
    let objects = crate::script::live::ask(lua, &ObjectsInViewQuery).unwrap_or_default();
    for (guid, dist_sq) in objects {
        if best.is_some_and(|(_, d)| d <= dist_sq) {
            continue;
        }
        let object_name = crate::script::live::ask(lua, &ObjectPlateQuery(guid))
            .flatten()
            .map(|plate| plate.name)
            .or_else(|| {
                crate::script::live::ask(lua, &CorpsePlateQuery(guid))
                    .flatten()
                    .flatten()
            });
        if object_name.is_some_and(|n| !n.is_empty() && matches(&n)) {
            best = Some((guid, dist_sq));
        }
    }
    best.map(|(guid, _)| guid)
}

/// Click `guid` as the world's right button does; whether a unit was there to click.
// Deviation: the answer is true once the click is handed to the host; the DLL answers
// `OnSpriteRightClick`'s own verdict, which the host's click reaches only after the call.
pub(crate) fn click(lua: &Lua, guid: u64) -> bool {
    click_keeping(lua, guid, false)
}

/// [`click`], with the select left out when `keeps_target`.
fn click_keeping(lua: &Lua, guid: u64, keeps_target: bool) -> bool {
    let may_cast = crate::script::protected::select_may_cast(lua);
    let call = ScriptCall::PlateClick(PlateClick {
        guid,
        action: PlateAction::Interact,
        scripted: true,
        may_cast,
        keeps_target,
    });
    if let Err(e) = crate::script::calls::submit(lua, call) {
        lua.app_data_mut::<Model>()
            .expect("model")
            .record_lua_error(&e);
    }
    true
}

fn token_arg(value: &Value, usage: &str) -> mlua::Result<String> {
    match value {
        Value::String(s) => Ok(s.to_string_lossy()),
        Value::Integer(_) | Value::Number(_) => Ok(value.to_string()?),
        _ => Err(mlua::Error::runtime(usage.to_string())),
    }
}

/// `Game::Lua::ToFlag`: the engine's script-flag reader, a number truncated, a string by its
/// keyword, any other type false.
fn flag(value: &Value) -> bool {
    crate::script::binding_abi::bool_or_default(Some(value), false)
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.globals().set(
        "InteractUnit",
        lua.create_function(|lua, (unit, exact): (Value, Value)| {
            let token = token_arg(&unit, "Usage: InteractUnit(unitToken[, exactMatch])")?;
            let found = resolve(lua, &token, flag(&exact)).is_some_and(|guid| click(lua, guid));
            Ok(if found { Value::Integer(1) } else { Value::Nil })
        })?,
    )?;
    let manager = match lua.globals().get::<Value>("C_PlayerInteractionManager")? {
        Value::Table(t) => t,
        _ => lua.create_table()?,
    };
    manager.set(
        "InteractUnit",
        lua.create_function(|lua, (unit, exact, loose): (Value, Value, Value)| {
            let token = token_arg(
                &unit,
                "Usage: C_PlayerInteractionManager.InteractUnit(unit[, exactMatch[, looseTargeting]])",
            )?;
            let loose = loose.is_nil() || flag(&loose);
            let Some(guid) = resolve(lua, &token, flag(&exact)) else {
                return Ok(false);
            };
            if !loose {
                return Ok(click(lua, guid));
            }
            let lower = token.to_ascii_lowercase();
            let soft = lower.starts_with("soft") || lower.starts_with("any");
            if soft {
                super::fire_pfui_event(lua, "PLAYER_SOFT_TARGET_INTERACTION", vec![]);
            }
            let why = if soft {
                super::soft_targets::Why::InteractKey
            } else {
                super::soft_targets::Why::Auto
            };
            let selects = super::soft_targets::select_for(lua, guid, why);
            Ok(click_keeping(lua, guid, !selects))
        })?,
    )?;
    lua.globals().set("C_PlayerInteractionManager", manager)?;
    Ok(())
}
