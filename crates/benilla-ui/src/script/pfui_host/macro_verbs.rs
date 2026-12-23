//! The engine half of ClassicAPI's macro slash commands (`Util\SlashCommandsRegistry.lua`) and
//! macro conditions (`Util\MacroOptions.lua`): unit tokens told from names, a unit found by its
//! name, a spell or item at a unit or at the cursor, the cast that never toggles off, and the
//! attack's start and stop legs.

use super::attributes::ClickAction;
use crate::script::protected::{self, Tag};
use crate::script::{parse_unit_token, ScriptCall, UnitTokenParse};
use mlua::{Lua, Table, Value};

/// The world point under the cursor in wire coordinates, as the client's pick last left it: where
/// `C_Spell.CastAtCursor` and `C_Item.UseAtCursor` place a ground-target effect.
struct CursorPoint(Option<[f32; 3]>, Option<[f32; 3]>);

/// Publish the world point under the cursor and the cursor ray's near point (wire coordinates),
/// `None` over no ground.
pub fn set_cursor_point(lua: &Lua, point: Option<[f32; 3]>, near: Option<[f32; 3]>) {
    lua.set_app_data(CursorPoint(point, near));
}

pub(super) fn cursor_point(lua: &Lua) -> Option<[f32; 3]> {
    lua.app_data_ref::<CursorPoint>().and_then(|point| point.0)
}

/// The cursor ray's near point as last published, for the spell clamp (`ClampToRange`'s
/// `rayNear`).
pub fn cursor_ray_near(lua: &Lua) -> Option<[f32; 3]> {
    lua.app_data_ref::<CursorPoint>().and_then(|point| point.1)
}

/// The extension's own token families ([`super::units::custom_guid`]), each with a run of
/// `target` hops: a guid literal, `focus`, `nameplateN`, `markN` (1 to 8), `bossN` (1 to 5),
/// `totemN` (1 to 4) and the soft targets with their `any…` forms.
fn custom_token(token: &str) -> bool {
    const SOFT: [&str; 7] = [
        "softenemy",
        "softfriend",
        "softinteract",
        "anyenemy",
        "anyfriend",
        "anyinteract",
        "anyleftinteract",
    ];
    /// What follows an index within `indices`.
    fn indexed(rest: &str, indices: std::ops::RangeInclusive<usize>) -> Option<&str> {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let index = rest[..digits].parse::<usize>().ok()?;
        indices.contains(&index).then(|| &rest[digits..])
    }
    let token = token.to_ascii_lowercase();
    if let Some(hex) = token.strip_prefix("0x") {
        return matches!(hex.len(), 8 | 16) && hex.bytes().all(|b| b.is_ascii_hexdigit());
    }
    let soft = SOFT
        .into_iter()
        .filter(|name| token.starts_with(name))
        .max_by_key(|name| name.len());
    let hops = if let Some(name) = soft {
        Some(&token[name.len()..])
    } else if let Some(rest) = token.strip_prefix("focus") {
        Some(rest)
    } else if let Some(rest) = token.strip_prefix("nameplate") {
        indexed(rest, 0..=usize::MAX)
    } else if let Some(rest) = token.strip_prefix("mark") {
        indexed(rest, 1..=8)
    } else if let Some(rest) = token.strip_prefix("boss") {
        indexed(rest, 1..=5)
    } else if let Some(rest) = token.strip_prefix("totem") {
        indexed(rest, 1..=4)
    } else {
        None
    };
    hops.is_some_and(|hops| {
        hops.len().is_multiple_of(6) && hops.as_bytes().chunks(6).all(|hop| hop == b"target")
    })
}

/// `IsUnitToken(value)`: whether a resolver takes `value` as a token, never an error. ClassicAPI
/// asks its hooked resolver and reads whether the engine's raised (`TokenExtensions::IsKnown`):
/// a token of either grammar, or the name of the player, a group member or one of their pets.
pub fn is_unit_token(lua: &Lua, value: &Value) -> bool {
    let Value::String(text) = value else {
        return false;
    };
    let text = text.to_string_lossy();
    !text.is_empty()
        && (custom_token(&text)
            || !matches!(parse_unit_token(&text), UnitTokenParse::Unknown)
            || super::unit_names::known(lua, &text))
}

fn truthy(value: Option<&Value>) -> bool {
    !matches!(value, None | Some(Value::Nil) | Some(Value::Boolean(false)))
}

/// A ground-target spell's aim argument: omitted or nil places it, only `false` holds the reticle.
fn places_ground(value: &Value) -> bool {
    !matches!(value, Value::Boolean(false))
}

/// Whether the player's own self-aura toggle of a spell is on (the engine's
/// `IsToggleAuraActive`: the spell's cancelable aura or its form), asked at the call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpellToggleQuery(pub u32);

impl crate::script::live::LiveQuery for SpellToggleQuery {
    type Answer = bool;
}

fn submit(lua: &Lua, action: ClickAction) -> mlua::Result<()> {
    crate::script::calls::submit(lua, ScriptCall::PfuiClick(action))
}

/// The unit a cast or use names: its guid, `Ok(None)` for a token naming nobody; an unknown token
/// raises `Unknown unit name`, as the engine's resolver does.
fn unit_guid(lua: &Lua, unit: &str) -> mlua::Result<Option<u64>> {
    super::units::guid(lua, unit)
}

/// `C_Spell.CastAtUnit` and `CastSpellByID`'s shared body: whether the cast went to the host.
fn cast_at(
    lua: &Lua,
    spell: Value,
    unit: Option<String>,
    place_ground: bool,
) -> mlua::Result<bool> {
    let Some(spell_id) = super::units::spell_identifier(lua, spell)? else {
        return Ok(false);
    };
    let target = match unit {
        Some(unit) => match unit_guid(lua, &unit)? {
            Some(guid) => Some(guid),
            None => return Ok(false),
        },
        None => None,
    };
    submit(
        lua,
        ClickAction::CastAt {
            spell_id,
            target,
            place_ground,
            no_toggle: false,
        },
    )?;
    Ok(true)
}

/// `NameMatches`: `name` up to a `(` (spaces before it dropped), any case, against the
/// auto-repeat spell's own name.
fn spell_name_matches(lua: &Lua, name: &str, spell_id: u32) -> mlua::Result<bool> {
    let info: Option<mlua::Function> = lua.globals().get("GetSpellInfo")?;
    let Some(own) = (match info {
        Some(info) => info.call::<Option<String>>(spell_id)?,
        None => None,
    }) else {
        return Ok(false);
    };
    let wanted = name.split('(').next().unwrap_or("").trim_end_matches(' ');
    Ok(wanted.eq_ignore_ascii_case(&own))
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let globals = lua.globals();
    globals.set(
        "IsUnitToken",
        lua.create_function(|lua, value: Value| Ok(is_unit_token(lua, &value)))?,
    )?;
    // `UnitTokenFromName(name [, exactMatch])`: the unit `TargetByName` would find, as a token,
    // else as its guid literal, which the resolvers take as well.
    globals.set(
        "UnitTokenFromName",
        lua.create_function(|lua, (name, exact): (Value, Option<Value>)| {
            let name = match &name {
                Value::String(_) | Value::Integer(_) | Value::Number(_) => {
                    lua.coerce_string(name)?.map(|name| name.to_string_lossy())
                }
                _ => None,
            }
            .ok_or_else(|| {
                mlua::Error::runtime("Usage: UnitTokenFromName(\"name\" [, exactMatch])")
            })?;
            if name.is_empty() {
                return Ok(None);
            }
            let Some(guid) = super::units::guid_by_name(lua, &name, truthy(exact.as_ref())) else {
                return Ok(None);
            };
            Ok(Some(
                super::units::token_from_guid(lua, guid)
                    .unwrap_or_else(|| format!("0x{guid:016X}")),
            ))
        })?,
    )?;
    // `CastSpellNoToggle(spell [, unit [, placeGroundSpell]])` (`spell/CastNoToggle.cpp`): no
    // cast while an auto-repeat runs (true when it is this spell's, false for another's) or the
    // spell's self-aura is on (true); else the cast, a number by its name (the highest rank),
    // at the unit when one is named. It returns whether a toggle is on after the call.
    // Deviation: the cast applies after the call returns, so an auto-repeat it starts reads off
    // and the call returns false; the DLL dispatches inside the call and reads it on.
    globals.set(
        "CastSpellNoToggle",
        lua.create_function(|lua, (spell, unit, place): (Value, Value, Value)| {
            let ground = places_ground(&place);
            let (name, requested) = match spell {
                Value::Integer(_) | Value::Number(_) => {
                    let id = lua.coerce_number(spell)?.unwrap_or(0.0) as i64;
                    if id <= 0 {
                        return Ok(false);
                    }
                    let info: Option<mlua::Function> = lua.globals().get("GetSpellInfo")?;
                    let name = match info {
                        Some(info) => info.call::<Option<String>>(id)?,
                        None => None,
                    };
                    match name.filter(|name| !name.is_empty()) {
                        Some(name) => (name, Some(id as u32)),
                        None => return Ok(false),
                    }
                }
                Value::String(text) => {
                    let text = text.to_string_lossy();
                    if text.is_empty() {
                        return Ok(false);
                    }
                    // The macro `!Name` prefix: the name behind it is the spell.
                    let trimmed = text.trim_start_matches([' ', '\t']);
                    let name = match trimmed.strip_prefix('!') {
                        Some(rest) if !rest.trim_start_matches([' ', '\t']).is_empty() => {
                            rest.trim_start_matches([' ', '\t']).to_owned()
                        }
                        _ => text,
                    };
                    (name, None)
                }
                _ => {
                    return Err(mlua::Error::runtime(
                        "Usage: CastSpellNoToggle(\"name\" | spellID [, \"unit\" [, placeGroundSpell]])",
                    ))
                }
            };
            let named = super::spell_named(lua, &name).filter(|spell| !spell.pet);
            let auto_repeat = crate::script::action::cast_view(lua).auto_repeat;
            if let Some(active) = auto_repeat {
                return Ok(match requested {
                    Some(id) => active == id,
                    None => spell_name_matches(lua, &name, active)?,
                });
            }
            let Some(spell_id) = named.map(|spell| spell.spell_id) else {
                return Ok(false);
            };
            if crate::script::live::ask(lua, &SpellToggleQuery(spell_id)).unwrap_or(false) {
                return Ok(true);
            }
            let target = match unit {
                Value::String(unit) if !unit.as_bytes().is_empty() => {
                    match unit_guid(lua, &unit.to_string_lossy())? {
                        Some(guid) => Some(guid),
                        None => return Ok(false),
                    }
                }
                _ => None,
            };
            submit(
                lua,
                ClickAction::CastAt {
                    spell_id,
                    target,
                    place_ground: ground,
                    no_toggle: true,
                },
            )?;
            Ok(false)
        })?,
    )?;
    // `StartAttack([unit])`: a name or a token naming nobody falls back to the selection.
    globals.set(
        "StartAttack",
        lua.create_function(|lua, unit: Option<Value>| {
            let target = match unit {
                Some(Value::String(token)) => {
                    unit_guid(lua, &token.to_string_lossy()).ok().flatten()
                }
                _ => None,
            };
            // The validator's pick of the nearest enemy asks the gate's tag 4, as `AttackTarget`.
            let may_pick = protected::gate(lua, Tag::TARGET);
            submit(lua, ClickAction::StartAttack { target, may_pick })
        })?,
    )?;
    globals.set(
        "StopAttack",
        lua.create_function(|lua, ()| submit(lua, ClickAction::StopAttack))?,
    )?;

    let items: Table = globals.get("C_Item")?;
    // `C_Item.UseAtUnit(item, unit [, placeGroundSpell])`: the item used at the unit, a
    // ground-target item placed at its feet unless the third argument is an explicit false, which
    // leaves its reticle up. False for a non-string unit, a unit naming nobody, or no item.
    // Deviation: true once the use is handed to the host; the engine's verdict (a refused use, a
    // unit out of view or one the item's spell will not take) comes after the call.
    items.set(
        "UseAtUnit",
        lua.create_function(|lua, (item, unit, place): (Value, Value, Option<Value>)| {
            let unit = match &unit {
                Value::String(_) | Value::Integer(_) | Value::Number(_) => lua
                    .coerce_string(unit)?
                    .map(|token| token.to_string_lossy().to_string()),
                _ => None,
            };
            let Some(unit) = unit else {
                return Ok(false);
            };
            let Some(target) = unit_guid(lua, &unit)? else {
                return Ok(false);
            };
            let Some(guid) = super::items::instance(lua, item)? else {
                return Ok(false);
            };
            submit(
                lua,
                ClickAction::ItemAtUnit {
                    guid,
                    unit: target,
                    place_ground: places_ground(&place.unwrap_or(Value::Nil)),
                },
            )?;
            Ok(true)
        })?,
    )?;
    // `C_Item.UseAtCursor(item)`: the item used, a ground-target use placed at the cursor's ground.
    items.set(
        "UseAtCursor",
        lua.create_function(|lua, item: Value| {
            let Some(guid) = super::items::instance(lua, item)? else {
                return Ok(false);
            };
            super::items::use_at_cursor(lua, guid, cursor_point(lua))
        })?,
    )?;
    Ok(())
}

/// `C_Spell.CastAtUnit` and `C_Spell.CastAtCursor`, once the spell catalog has made `C_Spell`.
pub fn install_spell_verbs(lua: &Lua) -> mlua::Result<()> {
    // ClassicAPI's `CastSpellByID(spellID [, target])` (`spell/CastByID.cpp`): that exact rank from
    // the player's book or the pet's, at the current target, at the unit `target` names, or with
    // "cursor" at the cursor. A spell neither book holds, or a target that names no unit, returns
    // nothing; a dispatched cast returns true.
    lua.globals().set(
        "CastSpellByID",
        lua.create_function(|lua, (spell, target): (Value, Option<String>)| {
            let Some(id) = lua
                .coerce_integer(spell)?
                .and_then(|id| u32::try_from(id).ok())
                .filter(|id| *id > 0)
            else {
                return Err(mlua::Error::runtime(
                    "Usage: CastSpellByID(spellID[, target])",
                ));
            };
            let in_book = super::player_book(lua)
                .slots
                .iter()
                .any(|s| s.spell_id == id)
                || super::pet_book(lua).slots.iter().any(|s| s.spell_id == id);
            if !in_book {
                return Ok(Value::Nil);
            }
            if target
                .as_deref()
                .is_some_and(|t| t.eq_ignore_ascii_case("cursor"))
            {
                let point = cursor_point(lua);
                submit(
                    lua,
                    match point {
                        Some(point) => ClickAction::GroundSpell {
                            spell_id: id,
                            point,
                        },
                        None => ClickAction::CastAt {
                            spell_id: id,
                            target: None,
                            place_ground: false,
                            no_toggle: false,
                        },
                    },
                )?;
                return Ok(Value::Boolean(true));
            }
            let placed = target.is_some();
            Ok(
                if cast_at(lua, Value::Integer(i64::from(id)), target, placed)? {
                    Value::Boolean(true)
                } else {
                    Value::Nil
                },
            )
        })?,
    )?;
    let spells: Table = lua.globals().get("C_Spell")?;
    spells.set(
        "CastAtUnit",
        lua.create_function(|lua, (spell, unit, place): (Value, Value, Option<Value>)| {
            let Value::String(unit) = unit else {
                return Ok(false);
            };
            cast_at(
                lua,
                spell,
                Some(unit.to_string_lossy().to_string()),
                places_ground(&place.unwrap_or(Value::Nil)),
            )
        })?,
    )?;
    // `C_Spell.CastAtCursor(spell)`: a ground-target spell placed at the cursor's ground; any
    // other spell is cast as it would be. Whether the cursor had ground to place it on.
    spells.set(
        "CastAtCursor",
        lua.create_function(|lua, spell: Value| {
            let Some(spell_id) = super::units::spell_identifier(lua, spell)? else {
                return Ok(false);
            };
            let point = cursor_point(lua);
            submit(
                lua,
                match point {
                    Some(point) => ClickAction::GroundSpell { spell_id, point },
                    None => ClickAction::CastAt {
                        spell_id,
                        target: None,
                        place_ground: false,
                        no_toggle: false,
                    },
                },
            )?;
            Ok(point.is_some())
        })?,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_extension_tokens_are_told_from_names() {
        for token in [
            "focus",
            "focustargettarget",
            "nameplate12target",
            "mark8",
            "0x00000000000004D2",
        ] {
            assert!(custom_token(token), "{token}");
        }
        for name in [
            "Markus",
            "mark9",
            "Focusfire",
            "nameplate",
            "0x123",
            "Feral",
        ] {
            assert!(!custom_token(name), "{name}");
        }
    }
}
