//! The spell getters that read a `Spell.dbc` record or a book slot, with the live facts some of
//! them add: auto attacks, base cooldowns, effect mechanics, range and radius, the harmful,
//! helpful, passive and self-buff tests, the current and reactive spells, levels, schools, the
//! swing reset, the slot tests, `IsUsableSpell`, cast counts and the book's skill-line tabs.
//!
//! Follows ClassicAPI's `spell/AutoAttack.cpp`, `spell/BaseCooldown.cpp`,
//! `spell/EffectMechanic.cpp`, `spell/HasRange.cpp`, `spell/Info.cpp`, `spell/IsCurrent.cpp`,
//! `spell/IsSelfBuff.cpp`, `spell/Level.cpp`, `spell/Radius.cpp`, `spell/Reactive.cpp`,
//! `spell/RecordFields.cpp`, `spell/School.cpp`, `spell/SlotTests.cpp`, `spell/Usable.cpp`,
//! `spell/CastCount.cpp`, `spell/Tabs.cpp`, `spell/scrape/CraftID.cpp`.

use super::Spell;
use benilla_ui::script::pfui_host::{self, spell_state, units};
use mlua::{Function, Lua, MultiValue, Table, Value};
use std::{collections::BTreeMap, rc::Rc};

type Records = Rc<BTreeMap<u32, Spell>>;

/// The melee auto attack, the one spell that drives the swings (`SPELL_AUTO_ATTACK`).
const AUTO_ATTACK: u32 = 6603;
/// `SPELL_ATTR_EX2_AUTOREPEAT_FLAG`: Auto Shot and a wand's Shoot.
const EX2_AUTOREPEAT: u32 = 0x20;
/// `SPELL_INTERRUPT_FLAG_AUTOATTACK` and `SPELL_ATTR_EX2_NOT_RESET_AUTO_ACTIONS`.
const INTERRUPT_AUTOATTACK: u32 = 0x8;
const EX2_NOT_RESET_AUTO_ACTIONS: u32 = 0x2_0000;
/// `SPELL_ATTR_PASSIVE` and `SPELL_ATTR_DO_NOT_DISPLAY`.
const ATTR_PASSIVE: u32 = 0x40;
/// `SPELL_EFFECT_APPLY_AURA`, `SPELL_EFFECT_APPLY_AREA_AURA_PARTY`, `SPELL_EFFECT_ATTACK` and
/// `SPELL_EFFECT_DISENCHANT`.
const EFFECT_APPLY_AURA: f64 = 6.0;
const EFFECT_AREA_AURA_PARTY: f64 = 35.0;
const EFFECT_ATTACK: f64 = 78.0;
const EFFECT_DISENCHANT: f64 = 99.0;
/// The `GetSpellSchool` names, by 0-based school.
const SCHOOLS: [&str; 7] = [
    "Physical", "Holy", "Fire", "Nature", "Frost", "Shadow", "Arcane",
];
/// The usage `ResolveLuaArgsToSpellID` raises, shared by every legacy two-form getter.
const LEGACY_USAGE: &str =
    "Usage: GetSpellInfo(spellID | \"name\" | link) or GetSpellInfo(slot, bookType)";

/// `lua_isnumber` then `static_cast<int>`: a number or a numeric string, truncated.
fn int_arg(lua: &Lua, value: &Value) -> mlua::Result<Option<i64>> {
    Ok(lua
        .coerce_number(value.clone())?
        .filter(|n| n.is_finite())
        .map(|n| n as i64))
}

/// `lua_isstring`: a string or a number.
fn is_string(value: &Value) -> bool {
    matches!(
        value,
        Value::String(_) | Value::Integer(_) | Value::Number(_)
    )
}

/// `Spell::Lookup::BookTypeArg`: a string that is "pet" in any case is the pet's book.
fn book_type_arg(value: &Value) -> bool {
    matches!(value, Value::String(s) if s.to_string_lossy().eq_ignore_ascii_case("pet"))
}

/// `Spell::Lookup::SpellBankArgToBookType`: the number 1 is the pet's bank.
fn bank_arg(lua: &Lua, value: &Value) -> mlua::Result<bool> {
    Ok(matches!(value, Value::Integer(_) | Value::Number(_)) && int_arg(lua, value)? == Some(1))
}

/// `SpellbookSlotToID`: the spell in the 1-based `slot` of the player's or the pet's book, 0 for
/// an empty slot or one out of range.
fn slot_spell(lua: &Lua, slot: i64, pet: bool) -> u32 {
    usize::try_from(slot - 1)
        .ok()
        .and_then(|index| pfui_host::book_slot(lua, pet, index))
        .map_or(0, |view| view.spell_id)
}

/// `SpellbookItemArgsToID`: a number slot and a bank number.
pub(crate) fn book_item_spell(lua: &Lua, slot: &Value, bank: &Value) -> mlua::Result<u32> {
    let Some(slot) = int_arg(lua, slot)? else {
        return Ok(0);
    };
    Ok(slot_spell(lua, slot, bank_arg(lua, bank)?))
}

/// `ResolveLuaArgsToSpellID`: a string is a link's spell or a name in either book; a number
/// with a string second argument a book slot ("pet" or the player's); a number alone an ID;
/// anything else the usage. `.1` is the pet's book for a slot.
/// `GetSpellLossOfControlCooldown`'s arguments (`LegacySpellArg`): a number alone a spell ID, a
/// number and a book a player-book slot (the pet book names none, 0), a string a name with an
/// optional rank (a pet spell 0); `None` when they name no spell.
pub(crate) fn lockout_spell(lua: &Lua, args: &MultiValue) -> mlua::Result<Option<i64>> {
    let first = args.front().cloned().unwrap_or(Value::Nil);
    let second = args.get(1).cloned().unwrap_or(Value::Nil);
    if let Some(number) = int_arg(lua, &first)? {
        if args.len() == 1 {
            return Ok(Some(number));
        }
        if book_type_arg(&second) {
            return Ok(Some(0));
        }
        return Ok(Some(i64::from(slot_spell(lua, number, false))));
    }
    if !is_string(&first) {
        return Ok(None);
    }
    let text = |value: Value| -> mlua::Result<String> {
        Ok(lua
            .coerce_string(value)?
            .map(|s| s.to_string_lossy())
            .unwrap_or_default())
    };
    let mut name = text(first)?;
    if is_string(&second) {
        name = format!("{name}({})", text(second)?);
    }
    Ok(pfui_host::spell_named(lua, &name)
        .filter(|s| s.spell_id > 0)
        .map(|s| if s.pet { 0 } else { i64::from(s.spell_id) }))
}

fn legacy_spell(lua: &Lua, first: &Value, second: &Value) -> mlua::Result<(i64, bool)> {
    if let Value::String(_) = first {
        let id = units::legacy_spell_identifier(lua, first.clone(), None)?;
        return Ok((id.map_or(0, i64::from), false));
    }
    let Some(number) = int_arg(lua, first)? else {
        return Err(mlua::Error::runtime(LEGACY_USAGE));
    };
    if let Value::String(_) = second {
        let pet = book_type_arg(second);
        return Ok((i64::from(slot_spell(lua, number, pet)), pet));
    }
    Ok((number, false))
}

/// The record of a resolved id, `None` below 1 or for no row.
fn record(records: &Records, id: i64) -> Option<&Spell> {
    u32::try_from(id).ok().and_then(|id| records.get(&id))
}

/// `AnyEffectTarget`: any effect's implicit target A or B passes `test`.
fn any_target(spell: &Spell, test: fn(u32) -> bool) -> bool {
    spell
        .record
        .targets_a
        .iter()
        .chain(&spell.record.targets_b)
        .any(|t| test(*t))
}

/// `IsHostileTarget`: CMaNGOS' enemy-aimed implicit targets.
fn hostile_target(t: u32) -> bool {
    matches!(t, 6 | 15 | 16 | 25 | 28 | 36 | 47 | 53 | 54)
}

/// `IsFriendlyTarget`: CMaNGOS' friend-aimed implicit targets.
fn friendly_target(t: u32) -> bool {
    matches!(
        t,
        1 | 5 | 20 | 21 | 30 | 31 | 33 | 34 | 35 | 37 | 40 | 45 | 56 | 57 | 61 | 68 | 77 | 80
    )
}

/// `IsPositiveRankTarget`: the friendly targets `SelectAuraRankForLevel` counts.
fn positive_rank_target(t: u32) -> bool {
    matches!(t, 21 | 35 | 45 | 57 | 61 | 20 | 30 | 31 | 33 | 34 | 37 | 56)
}

fn effect(spell: &Spell, index: usize, field: &str) -> f64 {
    spell
        .effects
        .get(index)
        .and_then(|e| e.get(field))
        .copied()
        .unwrap_or(0.0)
}

/// `IsSelfBuff`: every effect in use aims at none or the caster, both targets, and one is in use.
fn self_buff(spell: &Spell) -> bool {
    let mut saw = false;
    for i in 0..3 {
        if effect(spell, i, "effect") == 0.0 {
            continue;
        }
        saw = true;
        let only_self = |t: u32| t <= 1;
        if !only_self(spell.record.targets_a[i]) || !only_self(spell.record.targets_b[i]) {
            return false;
        }
    }
    saw
}

/// `RequiredTargetLevel`: a ranked positive aura above level 10 needs a target ten below it.
fn required_target_level(spell: &Spell) -> u32 {
    let level = spell.record.spell_level;
    if level <= 10 || spell.attributes & ATTR_PASSIVE != 0 || spell.rank.is_empty() {
        return 0;
    }
    let positive = (0..3).any(|i| {
        let e = effect(spell, i, "effect");
        (e == EFFECT_APPLY_AURA && positive_rank_target(spell.record.targets_a[i]))
            || e == EFFECT_AREA_AURA_PARTY
    });
    if positive {
        level - 10
    } else {
        0
    }
}

/// `SlotTests`' `ReadSlot`: a number slot with a book reads that slot; a string is a name (a
/// second string that names no unit is its rank) found in either book; anything else raises
/// "<fn>(): Invalid spell slot". `None` returns nothing: a name in neither book.
fn read_slot(
    lua: &Lua,
    function: &str,
    first: &Value,
    second: &Value,
) -> mlua::Result<Option<(u32, bool)>> {
    if let Some(slot) = int_arg(lua, first)? {
        // `FUN_READ_BOOK_SLOT_ARGS`: the book is "spell" or "pet"; a book of neither falls to
        // the name branch, which a number's text never matches.
        let book = match second {
            Value::String(s) => Some(s.to_string_lossy()),
            _ => None,
        };
        match book.as_deref() {
            Some(b) if b.eq_ignore_ascii_case("pet") => {
                return Ok(Some((slot_spell(lua, slot, true), true)))
            }
            Some(b) if b.eq_ignore_ascii_case("spell") => {
                return Ok(Some((slot_spell(lua, slot, false), false)))
            }
            _ => {}
        }
    }
    if is_string(first) {
        let mut name = lua
            .coerce_string(first.clone())?
            .map(|s| s.to_string_lossy())
            .unwrap_or_default();
        if is_string(second) {
            let rank = lua
                .coerce_string(second.clone())?
                .map(|s| s.to_string_lossy())
                .unwrap_or_default();
            if !pfui_host::macro_verbs::is_unit_token(
                lua,
                &Value::String(lua.create_string(&rank)?),
            ) {
                name = format!("{name}({rank})");
            }
        }
        return Ok(pfui_host::spell_named(lua, &name).map(|s| (s.spell_id, s.pet)));
    }
    Err(mlua::Error::runtime(format!(
        "{function}(): Invalid spell slot"
    )))
}

fn set(table: &Table, name: &str, function: Function) -> mlua::Result<()> {
    table.set(name, function)
}

pub(super) fn install(lua: &Lua, records: Records) -> mlua::Result<()> {
    let g = lua.globals();
    let api: Table = g.get("C_Spell")?;
    let book: Table = g.get("C_SpellBook")?;

    // AutoAttack.cpp: the melee spell by its constant, a ranged one by its auto-repeat flag; the
    // ID forms take a number only, the slot forms a slot and a bank (a number) or a book (a
    // string).
    let ranged = {
        let r = records.clone();
        move |id: u32| {
            r.get(&id)
                .is_some_and(|s| s.record.attributes_ex2 & EX2_AUTOREPEAT != 0)
        }
    };
    set(
        &api,
        "IsAutoAttackSpell",
        lua.create_function(|lua, id: Value| Ok(int_arg(lua, &id)? == Some(AUTO_ATTACK.into())))?,
    )?;
    let r = ranged.clone();
    set(
        &api,
        "IsRangedAutoAttackSpell",
        lua.create_function(move |lua, id: Value| {
            Ok(int_arg(lua, &id)?
                .and_then(|id| u32::try_from(id).ok())
                .is_some_and(&r))
        })?,
    )?;
    let slot_form = |lua: &Lua, slot: &Value, bank: &Value| -> mlua::Result<u32> {
        let Some(slot) = int_arg(lua, slot)? else {
            return Ok(0);
        };
        let pet = if matches!(bank, Value::Integer(_) | Value::Number(_)) {
            bank_arg(lua, bank)?
        } else {
            book_type_arg(bank)
        };
        Ok(slot_spell(lua, slot, pet))
    };
    set(
        &book,
        "IsAutoAttackSpellBookItem",
        lua.create_function(move |lua, (slot, bank): (Value, Value)| {
            Ok(slot_form(lua, &slot, &bank)? == AUTO_ATTACK)
        })?,
    )?;
    let r = ranged.clone();
    set(
        &book,
        "IsRangedAutoAttackSpellBookItem",
        lua.create_function(move |lua, (slot, bank): (Value, Value)| {
            Ok(r(slot_form(lua, &slot, &bank)?))
        })?,
    )?;

    // BaseCooldown.cpp: one number argument, else the usage; nil for no row or no cooldown
    // columns, else the larger of the recovery and the category recovery.
    let r = records.clone();
    g.set(
        "GetSpellBaseCooldown",
        lua.create_function(move |lua, args: MultiValue| {
            let id = match args.len() {
                1 => int_arg(lua, &args[0])?,
                _ => None,
            };
            let Some(id) = id else {
                return Err(mlua::Error::runtime("Usage: GetSpellBaseCooldown(spellID)"));
            };
            Ok(record(&r, id).and_then(|s| {
                let c = &s.record;
                (c.recovery != 0 || c.category_recovery != 0 || c.start_recovery != 0)
                    .then(|| c.recovery.max(c.category_recovery))
            }))
        })?,
    )?;

    // EffectMechanic.cpp: the three effects' mechanics, nil for no row.
    let r = records.clone();
    set(
        &api,
        "GetSpellEffectMechanics",
        lua.create_function(move |lua, id: Value| {
            let Some(spell) = super::resolved(lua, &id)?.and_then(|id| r.get(&id)) else {
                return Ok(None);
            };
            let list = lua.create_table()?;
            for i in 0..3 {
                list.set(i + 1, effect(spell, i, "mechanic"))?;
            }
            Ok(Some(list))
        })?,
    )?;

    // HasRange.cpp: the engine's bounds past 2^-22; the slot form false for a non-number.
    set(
        &api,
        "SpellHasRange",
        lua.create_function(|lua, id: Value| {
            Ok(super::resolved(lua, &id)?
                .and_then(|id| spell_state::spell_reach(lua, id))
                .is_some_and(|reach| reach.has_range))
        })?,
    )?;
    g.set(
        "SpellHasRange",
        lua.create_function(|lua, (slot, book): (Value, Value)| {
            let Some(slot) = int_arg(lua, &slot)? else {
                return Ok(false);
            };
            let id = slot_spell(lua, slot, book_type_arg(&book));
            Ok(id != 0 && spell_state::spell_reach(lua, id).is_some_and(|reach| reach.has_range))
        })?,
    )?;

    // Info.cpp: harmful and helpful by the effects' implicit targets, passive by the attribute
    // (nil for no row), the legacy forms through `ResolveLuaArgsToSpellID`.
    for (name, modern, test) in [
        (
            "IsHarmfulSpell",
            "IsSpellHarmful",
            hostile_target as fn(u32) -> bool,
        ),
        ("IsHelpfulSpell", "IsSpellHelpful", friendly_target),
    ] {
        let r = records.clone();
        g.set(
            name,
            lua.create_function(move |lua, (first, second): (Value, Value)| {
                let (id, _) = legacy_spell(lua, &first, &second)?;
                Ok(record(&r, id).is_some_and(|s| any_target(s, test)))
            })?,
        )?;
        let r = records.clone();
        set(
            &api,
            modern,
            lua.create_function(move |lua, id: Value| {
                Ok(super::resolved(lua, &id)?
                    .and_then(|id| r.get(&id))
                    .is_some_and(|s| any_target(s, test)))
            })?,
        )?;
    }
    let r = records.clone();
    g.set(
        "IsPassiveSpell",
        lua.create_function(move |lua, (first, second): (Value, Value)| {
            let (id, _) = legacy_spell(lua, &first, &second)?;
            Ok(record(&r, id).map(|s| s.attributes & ATTR_PASSIVE != 0))
        })?,
    )?;
    // `Spell::Known::CanDualWield`: the player knows Dual Wield (674), never the engine's global.
    g.set(
        "CanDualWield",
        lua.create_function(|lua, ()| Ok(units::knows_spell(lua, 674)))?,
    )?;
    let r = records.clone();
    set(
        &book,
        "ContainsAnyDisenchantSpell",
        lua.create_function(move |lua, ()| {
            Ok(units::known_spells(lua).into_iter().any(|id| {
                r.get(&id)
                    .is_some_and(|s| (0..3).any(|i| effect(s, i, "effect") == EFFECT_DISENCHANT))
            }))
        })?,
    )?;

    // IsCurrent.cpp: the in-flight slot, the pushed-aside strike or the channel.
    set(
        &api,
        "IsCurrentSpell",
        lua.create_function(|lua, id: Value| {
            let Some(id) = super::resolved(lua, &id)? else {
                return Ok(false);
            };
            Ok(spell_state::current_spells(lua).contains(&id))
        })?,
    )?;

    // IsSelfBuff.cpp: a number only.
    let r = records.clone();
    set(
        &api,
        "IsSelfBuff",
        lua.create_function(move |lua, id: Value| {
            Ok(int_arg(lua, &id)?
                .filter(|id| *id > 0)
                .and_then(|id| record(&r, id))
                .is_some_and(self_buff))
        })?,
    )?;

    // Level.cpp: the record's levels by a number argument, nil for none; the level learned
    // raises its usage for a non-number and answers 0 below 1.
    let r = records.clone();
    set(
        &api,
        "GetSpellLevelInfo",
        lua.create_function(move |lua, id: Value| {
            let Some(s) = int_arg(lua, &id)?.and_then(|id| record(&r, id)) else {
                return Ok(MultiValue::new());
            };
            let c = &s.record;
            Ok(MultiValue::from_vec(vec![
                Value::Integer(c.spell_level.into()),
                Value::Integer(c.base_level.into()),
                Value::Integer(c.max_level.into()),
            ]))
        })?,
    )?;
    let required = {
        let r = records.clone();
        move |lua: &Lua, id: Value| -> mlua::Result<Option<u32>> {
            Ok(int_arg(lua, &id)?
                .and_then(|id| record(&r, id))
                .map(required_target_level))
        }
    };
    let f = required.clone();
    g.set(
        "GetSpellRequiredTargetLevel",
        lua.create_function(move |lua, id: Value| f(lua, id))?,
    )?;
    set(
        &api,
        "GetSpellRequiredTargetLevel",
        lua.create_function(move |lua, id: Value| required(lua, id))?,
    )?;
    let r = records.clone();
    set(
        &book,
        "GetSpellLevelLearned",
        lua.create_function(move |lua, id: Value| {
            let Some(id) = int_arg(lua, &id)? else {
                return Err(mlua::Error::runtime(
                    "Usage: C_SpellBook.GetSpellLevelLearned(spellID)",
                ));
            };
            Ok(if id <= 0 {
                0
            } else {
                record(&r, id).map_or(0, |s| s.record.base_level)
            })
        })?,
    )?;

    // Radius.cpp: the largest base radius and the player's modified one; nil for no row or no
    // radius. The slot form takes a number slot.
    let radius = {
        let r = records.clone();
        move |lua: &Lua, id: u32| -> MultiValue {
            let Some(base) = r.get(&id).and_then(|s| s.record.radius) else {
                return MultiValue::new();
            };
            let modified = spell_state::spell_reach(lua, id)
                .and_then(|reach| reach.radius)
                .unwrap_or(base);
            MultiValue::from_vec(vec![
                Value::Number(f64::from(base)),
                Value::Number(f64::from(modified)),
            ])
        }
    };
    let f = radius.clone();
    set(
        &api,
        "GetSpellRadius",
        lua.create_function(move |lua, id: Value| {
            Ok(match super::resolved(lua, &id)? {
                Some(id) => f(lua, id),
                None => MultiValue::new(),
            })
        })?,
    )?;
    g.set(
        "GetSpellRadius",
        lua.create_function(move |lua, (slot, book): (Value, Value)| {
            let Some(slot) = int_arg(lua, &slot)? else {
                return Ok(MultiValue::new());
            };
            Ok(radius(lua, slot_spell(lua, slot, book_type_arg(&book))))
        })?,
    )?;

    // Reactive.cpp: the verdict, and the combo holder's GUID for a spell that needs points.
    set(
        &api,
        "IsSpellReactiveReady",
        lua.create_function(|lua, id: Value| {
            let Some(id) = super::resolved(lua, &id)? else {
                return Ok((false, None));
            };
            Ok(spell_state::reactive(lua, id))
        })?,
    )?;

    // RecordFields.cpp: `Combat::Swing::ResetsSwing`.
    let r = records.clone();
    set(
        &api,
        "ResetsMeleeSwing",
        lua.create_function(move |lua, id: Value| {
            Ok(super::resolved(lua, &id)?
                .and_then(|id| r.get(&id))
                .is_some_and(|s| {
                    s.record.interrupt_flags & INTERRUPT_AUTOATTACK != 0
                        && s.record.attributes_ex2 & EX2_NOT_RESET_AUTO_ACTIONS == 0
                }))
        })?,
    )?;

    // School.cpp: a number only; the 1-based school and its English name.
    let r = records.clone();
    g.set(
        "GetSpellSchool",
        lua.create_function(move |lua, id: Value| {
            let Some(s) = int_arg(lua, &id)?.and_then(|id| record(&r, id)) else {
                return Ok(MultiValue::new());
            };
            let Some(name) = SCHOOLS.get(s.school as usize) else {
                return Ok(MultiValue::new());
            };
            Ok(MultiValue::from_vec(vec![
                Value::Integer(i64::from(s.school) + 1),
                Value::String(lua.create_string(name)?),
            ]))
        })?,
    )?;

    // SlotTests.cpp.
    let r = records.clone();
    g.set(
        "IsAttackSpell",
        lua.create_function(move |lua, (first, second): (Value, Value)| {
            let Some((id, _)) = read_slot(lua, "IsAttackSpell", &first, &second)? else {
                return Ok(None);
            };
            Ok(Some(
                r.get(&id)
                    .is_some_and(|s| effect(s, 0, "effect") == EFFECT_ATTACK),
            ))
        })?,
    )?;
    g.set(
        "IsAutoRepeatSpell",
        lua.create_function(|lua, (first, second): (Value, Value)| {
            let Some((id, pet)) = read_slot(lua, "IsAutoRepeatSpell", &first, &second)? else {
                return Ok(None);
            };
            Ok(Some(
                id != 0 && !pet && spell_state::auto_repeat(lua) == Some(id),
            ))
        })?,
    )?;
    let r = records.clone();
    g.set(
        "IsConsumableSpell",
        lua.create_function(move |lua, args: MultiValue| {
            let first = args.front().cloned().unwrap_or(Value::Nil);
            let second = args.get(1).cloned().unwrap_or(Value::Nil);
            let id = match int_arg(lua, &first)? {
                Some(id) if args.len() == 1 => u32::try_from(id).unwrap_or(0),
                _ => match read_slot(lua, "IsConsumableSpell", &first, &second)? {
                    Some((id, _)) => id,
                    None => return Ok(None),
                },
            };
            Ok(Some(r.get(&id).is_some_and(|s| {
                s.reagents
                    .iter()
                    .any(|(item, count)| *item != 0 && *count > 0)
            })))
        })?,
    )?;

    // Usable.cpp: a number first, else the usage; `(1, nil)`, `(nil, 1)` or `(nil, nil)`.
    g.set(
        "IsUsableSpell",
        lua.create_function(|lua, (first, second): (Value, Value)| {
            let Some(number) = int_arg(lua, &first)? else {
                return Err(mlua::Error::runtime(
                    "Usage: IsUsableSpell(spellID) or IsUsableSpell(slot, bookType)",
                ));
            };
            let (id, pet) = if let Value::String(_) = second {
                let pet = book_type_arg(&second);
                (slot_spell(lua, number, pet), pet)
            } else {
                (u32::try_from(number).unwrap_or(0), false)
            };
            let (usable, no_mana) = if pet {
                super::runtime::usable(lua, id, true)
            } else if units::knows_spell(lua, id) || pfui_host::pet_book_spell(lua, id) {
                super::runtime::usable(lua, id, false)
            } else {
                (false, false)
            };
            Ok(if usable {
                (Some(1), None)
            } else if no_mana {
                (None, Some(1))
            } else {
                (None, None)
            })
        })?,
    )?;

    // CastCount.cpp: the fewest casts the carried reagents allow, 0 with no reagents.
    let casts = {
        let r = records.clone();
        move |lua: &Lua, id: u32| -> mlua::Result<i64> {
            let Some(spell) = r.get(&id) else {
                return Ok(0);
            };
            // `C_Item.GetItemCount`: the DLL registers no global of that name.
            let count: Function = lua.globals().get::<Table>("C_Item")?.get("GetItemCount")?;
            let mut least: Option<i64> = None;
            for &(item, need) in &spell.reagents {
                if item == 0 || need == 0 {
                    continue;
                }
                let held = count.call::<Option<i64>>(item)?.unwrap_or(0);
                let possible = held / i64::from(need);
                least = Some(least.map_or(possible, |l| l.min(possible)));
            }
            Ok(least.unwrap_or(0))
        }
    };
    let f = casts.clone();
    set(
        &api,
        "GetSpellCastCount",
        lua.create_function(move |lua, id: Value| {
            let id = super::resolved(lua, &id)?.unwrap_or(0);
            f(lua, id)
        })?,
    )?;
    set(
        &book,
        "GetSpellBookItemCastCount",
        lua.create_function(move |lua, (slot, bank): (Value, Value)| {
            let id = book_item_spell(lua, &slot, &bank)?;
            casts(lua, id)
        })?,
    )?;

    // Tabs.cpp: the book's tabs with their skill lines.
    set(
        &book,
        "GetNumSpellBookSkillLines",
        lua.create_function(|lua, ()| Ok(spell_state::book_tabs(lua).len()))?,
    )?;
    set(
        &book,
        "GetSpellBookSkillLineInfo",
        lua.create_function(|lua, index: Value| {
            let Some(index) = int_arg(lua, &index)? else {
                return Ok(None);
            };
            let tabs = spell_state::book_tabs(lua);
            let Some(tab) = usize::try_from(index - 1).ok().and_then(|i| tabs.get(i)) else {
                return Ok(None);
            };
            let (name, icon) = match &tab.name {
                benilla_ui::script::SpellTabName::General => (
                    lua.globals().get::<Option<String>>("GENERAL")?,
                    tab.texture.clone(),
                ),
                benilla_ui::script::SpellTabName::Line(name) => {
                    (Some(name.clone()), tab.texture.clone())
                }
                benilla_ui::script::SpellTabName::Missing => (None, None),
            };
            let info = lua.create_table()?;
            info.set("name", name)?;
            info.set("iconID", icon)?;
            info.set("itemIndexOffset", tab.offset)?;
            info.set("numSpellBookItems", tab.num_spells)?;
            info.set("isGuild", false)?;
            info.set("shouldHide", false)?;
            Ok(Some(info))
        })?,
    )?;
    set(
        &book,
        "GetSpellBookItemSkillLineIndex",
        lua.create_function(|lua, (slot, bank): (Value, Value)| {
            let Some(slot) = int_arg(lua, &slot)? else {
                return Ok(None);
            };
            if bank_arg(lua, &bank)? || slot < 1 {
                return Ok(None);
            }
            let mut offset = 0;
            for (i, tab) in spell_state::book_tabs(lua).iter().enumerate() {
                let n = i64::from(tab.num_spells);
                if slot - 1 < offset + n {
                    return Ok(Some(i + 1));
                }
                offset += n;
            }
            Ok(None)
        })?,
    )?;
    set(
        &book,
        "GetSkillLineIndexByID",
        lua.create_function(|lua, line: Value| {
            let Some(line) = int_arg(lua, &line)?.filter(|l| *l > 0) else {
                return Ok(None);
            };
            let count = spell_state::book_tabs(lua).len();
            Ok(spell_state::tab_lines(lua)
                .iter()
                .take(count)
                .position(|l| i64::from(*l) == line)
                .map(|i| i + 1))
        })?,
    )?;

    // scrape/CraftID.cpp: the craft row's spell, a number index or the usage.
    g.set(
        "GetCraftSpellID",
        lua.create_function(|lua, index: Value| {
            let Some(index) = lua.coerce_number(index)? else {
                return Err(mlua::Error::runtime("Usage: GetCraftSpellID(craftIndex)"));
            };
            if index.is_nan() || index < 1.0 {
                return Ok(None);
            }
            Ok(spell_state::craft_spell(lua, index as usize).filter(|id| *id > 0))
        })?,
    )?;
    Ok(())
}
