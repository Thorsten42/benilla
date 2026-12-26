//! pfUI's immutable spell lookups; gameplay-dependent queries live in the host bridge.
//!
//! Follows ClassicAPI's `spell/Info.cpp`, `spell/Lookup.cpp`.

use crate::creature::{localized, number, rows, string};
use mlua::{IntoLua, Lua, MultiValue, Table, Value};
use std::{collections::BTreeMap, rc::Rc};

pub(crate) mod getters;
mod legacy;
pub mod lines;
#[path = "spell_runtime.rs"]
pub(crate) mod runtime;
#[cfg(feature = "nampower")]
pub(crate) use runtime::usable;
mod states;

/// Effect columns the catalog keeps for the layer's own reads (IsDressableItem) that ClassicAPI's
/// `C_Spell.GetSpellEffectInfo` does not list (`spell/EffectInfo.cpp`): Spell.dbc's
/// `EffectItemType` and `EffectTriggerSpell`, and for loss of control `EffectMechanic`.
const INTERNAL_EFFECT_FIELDS: [&str; 3] = ["itemType", "triggerSpell", "mechanic"];
/// Registry key of the function `engine_tail.lua`'s loss of control reads a spell through.
pub const SPELL_CONTROL: &str = "benilla.pfui.spell_control";
/// Registry key of the spell lockout getters `engine_tail.lua` defines for `C_Spell` and
/// `C_SpellBook`, attached when the catalog makes those tables.
pub const LOCKOUTS: &str = "benilla.pfui.spell_lockouts";
/// The registry key of `engine_tail.lua`'s function that lets the getters made here fill a table
/// the caller gives.
pub const BUFS: &str = "benilla.pfui.spell_bufs";
/// `SPELL_EFFECT_LEARN_SPELL` and `SPELL_EFFECT_CREATE_ITEM`.
const EFFECT_LEARN_SPELL: f64 = 36.0;
const EFFECT_CREATE_ITEM: f64 = 24.0;

#[derive(Clone, Debug, Default)]
pub struct Spell {
    pub name: String,
    pub rank: String,
    pub icon: Option<String>,
    /// The item a placeholder icon stands for (`CreatedItemID`), else 0.
    pub created_item: u32,
    pub dispel: u32,
    pub attributes: u32,
    pub reagents: Vec<(u32, u32)>,
    pub effects: Vec<BTreeMap<&'static str, f64>>,
    pub cast_time: i32,
    pub min_range: f32,
    pub max_range: f32,
    pub cost: u32,
    pub power_type: i32,
    /// `manaPerSecond` (column 34) above 0: the record's funnel, without the per-level term.
    pub funnel: bool,
    /// How the spell moves the swing clock when it goes off.
    pub swing: Option<crate::swing::Kind>,
    /// `School` (column 1), the school index 0..6.
    pub school: u32,
    /// `Mechanic` (column 5), a `SpellMechanic.dbc` id.
    pub mechanic: u32,
    /// `PreventionType` (column 165): 1 silence, 2 pacify.
    pub prevention_type: u32,
    /// For a spell with an `ENCHANT_ITEM` (53) or `ENCHANT_ITEM_TEMPORARY` (54) effect, the item
    /// its target must be: `EquippedItemClass` (column 58), `EquippedItemSubClassMask` (59) and
    /// `EquippedItemInventoryTypeMask` (60).
    pub enchant_target: Option<benilla_ui::script::pfui_host::target_item::EnchantTarget>,
    /// The columns the record getters read ([`getters`]).
    pub record: Record,
}

/// `Spell.dbc` columns ClassicAPI's record getters read (`spell/AutoAttack.cpp`,
/// `BaseCooldown.cpp`, `Level.cpp`, `PowerCost.cpp`, `Radius.cpp`, `Reactive.cpp`,
/// `RecordFields.cpp`, `Info.cpp`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Record {
    /// `ActiveIconID` (column 118) is set: a toggle, a stance or an aspect.
    pub active_icon: bool,
    /// `AttributesEx` (column 7) and `AttributesEx2` (8).
    pub attributes_ex: u32,
    pub attributes_ex2: u32,
    /// `InterruptFlags` (21).
    pub interrupt_flags: u32,
    /// `RecoveryTime` (19), `CategoryRecoveryTime` (20) and `StartRecoveryTime` (158), signed ms.
    pub recovery: i32,
    pub category_recovery: i32,
    pub start_recovery: i32,
    /// `CasterAuraState` (16) and `TargetAuraState` (17).
    pub caster_aura_state: u32,
    pub target_aura_state: u32,
    /// `MaxLevel` (27), `BaseLevel` (28) and `SpellLevel` (29).
    pub max_level: u32,
    pub base_level: u32,
    pub spell_level: u32,
    /// `ManaCostPercentage` (156), of the base power pool.
    pub cost_percent: u32,
    /// `EffectImplicitTargetA` (82-84) and `EffectImplicitTargetB` (85-87).
    pub targets_a: [u32; 3],
    pub targets_b: [u32; 3],
    /// The largest `SpellRadius.dbc` base radius of the effects' `EffectRadiusIndex` (88-90);
    /// `None` when no effect names a row.
    pub radius: Option<f32>,
}

/// The icon spell `id` shows (`DisplayIconPath`): the weapon's for Attack and an auto-repeat shot,
/// a placeholder's item's, else its own.
pub(crate) fn display_icon(lua: &Lua, id: u32, spell: &Spell) -> Option<String> {
    benilla_ui::script::pfui_host::spell_icons::display(
        lua,
        id,
        spell.icon.as_deref(),
        spell.created_item,
    )
}

/// `ReadSpellInfo`'s cost, funnel, cast time and range for spell `id`.
pub(crate) struct InfoValues {
    pub cost: i32,
    pub funnel: bool,
    pub cast_ms: i32,
    pub range: (f32, f32),
}

/// [`InfoValues`] for the active player where a host is lent: the cost and the per-second cost on
/// the display scale (`0x6e7130`'s table), a positive per-second cost replacing the cost as a
/// funnel's, a cost below 0 (no caster) read as 0. With no host, the record's values.
pub(crate) fn info_values(lua: &Lua, id: u32, spell: &Spell) -> InfoValues {
    let divisor = match spell.power_type {
        1 => 10,
        4 => 1000,
        _ => 1,
    };
    let Some(e) = benilla_ui::script::pfui_host::spell_effective::spell_effective(lua, id) else {
        return InfoValues {
            cost: (spell.cost / divisor as u32) as i32,
            funnel: spell.funnel,
            cast_ms: if spell.attributes & 0x40 != 0 {
                0
            } else {
                spell.cast_time
            },
            range: (spell.min_range, spell.max_range),
        };
    };
    let per_second = e.per_second / divisor;
    let funnel = per_second > 0;
    InfoValues {
        cost: if funnel {
            per_second
        } else {
            (e.cost / divisor).max(0)
        },
        funnel,
        cast_ms: e.cast_ms,
        range: e.range,
    }
}

/// `Spell::Arg::ResolveSpellID` (`spell/Arg.cpp`), which every `C_Spell` getter here but
/// `DoesSpellExist` reads its argument with: an ID, a link or a name in either book; `None` for
/// an answer below 1.
pub(crate) fn resolved(lua: &Lua, input: &Value) -> mlua::Result<Option<u32>> {
    let (id, _) = benilla_ui::script::pfui_host::units::spell_arg(lua, input)?;
    Ok(u32::try_from(id).ok().filter(|id| *id > 0))
}

#[derive(Clone, Debug)]
pub struct Catalog(pub BTreeMap<u32, Spell>);

impl Catalog {
    pub fn read(
        read: &dyn Fn(&str) -> Option<Vec<u8>>,
        locale: &str,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let slots = [
            "enUS", "koKR", "frFR", "deDE", "zhCN", "zhTW", "esES", "esMX",
        ];
        let locale = slots.iter().position(|name| *name == locale).unwrap_or(0);
        let spells = rows(read, "Spell", 173)?;
        let icons = rows(read, "SpellIcon", 2)?;
        let cast_times = rows(read, "SpellCastTimes", 4)?;
        let ranges = rows(read, "SpellRange", 22)?;
        // Without it no spell has a radius; the rest of the catalog still reads.
        let mut radii = BTreeMap::new();
        if let Ok(rows) = crate::creature::rows_as_stored(read, "SpellRadius") {
            for row in rows.records() {
                radii.insert(number(row, 0)?, f32::from_bits(number(row, 1)?));
            }
        }
        let mut times = BTreeMap::new();
        for row in cast_times.records() {
            times.insert(number(row, 0)?, (number(row, 1)? as i32).max(0));
        }
        let mut limits = BTreeMap::new();
        for row in ranges.records() {
            limits.insert(
                number(row, 0)?,
                (
                    f32::from_bits(number(row, 1)?),
                    f32::from_bits(number(row, 2)?),
                ),
            );
        }
        let mut paths = BTreeMap::new();
        for icon in icons.records() {
            paths.insert(number(icon, 0)?, string(&icons, icon, 1)?);
        }
        let mut result = BTreeMap::new();
        for row in spells.records() {
            let mut reagents = Vec::new();
            for i in 0..8 {
                let id = number(row, 42 + i)? as i32;
                if id > 0 {
                    reagents.push((id as u32, number(row, 50 + i)?));
                }
            }
            let mut effects = Vec::new();
            for i in 0..3 {
                let mut effect = BTreeMap::new();
                for (name, col, signed, float) in [
                    ("effect", 61, false, false),
                    ("auraName", 91, false, false),
                    ("basePoints", 76, true, false),
                    ("baseDice", 67, true, false),
                    ("dieSides", 64, true, false),
                    ("pointsPerLevel", 73, false, true),
                    ("dicePerLevel", 70, false, true),
                    ("miscValue", 106, true, false),
                    // Read by the layer itself, not in GetSpellEffectInfo ([`INTERNAL_EFFECT_FIELDS`]).
                    ("itemType", 103, false, false),
                    ("triggerSpell", 109, false, false),
                    ("mechanic", 79, false, false),
                ] {
                    let value = number(row, col + i)?;
                    let value = if float {
                        f64::from(f32::from_bits(value))
                    } else if signed {
                        f64::from(value as i32)
                    } else {
                        f64::from(value)
                    };
                    effect.insert(name, value);
                }
                effects.push(effect);
            }
            // `ValidateSpellItemTarget`'s enchant leg runs for either enchant effect in any slot;
            // the item level is a permanent enchant's alone.
            let effect_ids = [number(row, 61)?, number(row, 62)?, number(row, 63)?];
            let mut enchant_target = None;
            if effect_ids.iter().any(|id| matches!(id, 53 | 54)) {
                enchant_target = Some(benilla_ui::script::pfui_host::target_item::EnchantTarget {
                    class: number(row, 58)? as i32,
                    subclass_mask: number(row, 59)?,
                    inventory_type_mask: number(row, 60)?,
                    item_level: if effect_ids.contains(&53) {
                        number(row, 28)?
                    } else {
                        0
                    },
                });
            }
            result.insert(
                number(row, 0)?,
                Spell {
                    name: localized(&spells, row, 120, locale)?,
                    rank: localized(&spells, row, 129, locale)?,
                    icon: paths
                        .get(&number(row, 117)?)
                        .filter(|s| !s.is_empty())
                        .cloned(),
                    created_item: benilla_ui::script::pfui_host::spell_icons::created_item(
                        number(row, 117)?,
                        number(row, 61)?,
                        number(row, 103)?,
                    ),
                    dispel: number(row, 4)?,
                    attributes: number(row, 6)?,
                    reagents,
                    effects,
                    cast_time: times.get(&number(row, 18)?).copied().unwrap_or(0),
                    min_range: limits.get(&number(row, 36)?).map_or(0.0, |range| range.0),
                    max_range: limits.get(&number(row, 36)?).map_or(0.0, |range| range.1),
                    cost: number(row, 32)?,
                    power_type: number(row, 31)? as i32,
                    funnel: number(row, 34)? > 0,
                    swing: crate::swing::Kind::of(
                        number(row, 6)?,
                        number(row, 8)?,
                        number(row, 21)?,
                    ),
                    school: number(row, 1)?,
                    mechanic: number(row, 5)?,
                    prevention_type: number(row, 165)?,
                    enchant_target,
                    record: Record {
                        active_icon: number(row, 118)? != 0,
                        attributes_ex: number(row, 7)?,
                        attributes_ex2: number(row, 8)?,
                        interrupt_flags: number(row, 21)?,
                        recovery: number(row, 19)? as i32,
                        category_recovery: number(row, 20)? as i32,
                        start_recovery: number(row, 158)? as i32,
                        caster_aura_state: number(row, 16)?,
                        target_aura_state: number(row, 17)?,
                        max_level: number(row, 27)?,
                        base_level: number(row, 28)?,
                        spell_level: number(row, 29)?,
                        cost_percent: number(row, 156)?,
                        targets_a: [number(row, 82)?, number(row, 83)?, number(row, 84)?],
                        targets_b: [number(row, 85)?, number(row, 86)?, number(row, 87)?],
                        // `MaxBaseRadius`: a row-less index is skipped; the largest base wins.
                        radius: (88..91)
                            .filter_map(|col| number(row, col).ok())
                            .filter_map(|index| radii.get(&index).copied())
                            .fold(None, |best: Option<f32>, r| {
                                Some(best.map_or(r, |b| if r > b { r } else { b }))
                            }),
                    },
                },
            );
        }
        Ok(Self(result))
    }

    pub fn install(&self, lua: &Lua) -> mlua::Result<()> {
        if !lua.globals().get::<Value>("C_Spell")?.is_nil() {
            return Err(mlua::Error::runtime("C_Spell already installed"));
        }
        let api = lua.create_table()?;
        crate::swing::install_kinds(
            lua,
            self.0
                .iter()
                .filter_map(|(id, spell)| Some((*id, spell.swing?))),
        );
        let records = Rc::new(self.0.clone());
        // `SetHyperlink` shows a recipe's `enchant:` link as its spell (`tooltip/Hyperlink.cpp`):
        // the catalog answers `SPELL_ATTR_TRADESPELL`.
        let r = records.clone();
        benilla_ui::script::pfui_host::tooltip_hyperlink::set_trade_spells(lua, move |id| {
            r.get(&id).is_some_and(|s| s.attributes & 0x20 != 0)
        });
        legacy::install(lua, records.clone())?;
        let r = records.clone();
        api.set(
            "GetSpellInfo",
            lua.create_function(move |lua, input: Value| {
                let Some((id, spell)) =
                    resolved(lua, &input)?.and_then(|id| r.get(&id).map(|spell| (id, spell)))
                else {
                    return Ok(None);
                };
                let data = lua.create_table()?;
                data.set("name", spell.name.as_str())?;
                data.set("rank", spell.rank.as_str())?;
                data.set("spellID", id)?;
                // The display icon (`DisplayIconPath`); `originalIconID` the spell's own.
                data.set("iconID", display_icon(lua, id, spell))?;
                data.set("originalIconID", spell.icon.as_deref())?;
                let info = info_values(lua, id, spell);
                data.set("castTime", info.cast_ms)?;
                data.set("minRange", info.range.0)?;
                data.set("maxRange", info.range.1)?;
                data.set("cost", info.cost)?;
                data.set("powerType", spell.power_type)?;
                data.set("isFunnel", info.funnel)?;
                Ok(Some(data))
            })?,
        )?;
        let r = records.clone();
        let book = lua.create_table()?;
        book.set(
            "GetPlayerSpellsByAura",
            lua.create_function(move |lua, aura: i64| {
                let result = lua.create_table()?;
                if aura <= 0 {
                    return Ok(result);
                }
                for id in benilla_ui::script::pfui_host::units::known_spells(lua) {
                    if r.get(&id).is_some_and(|spell| {
                        spell.effects.iter().any(|effect| {
                            effect.get("auraName") == Some(&(aura as f64))
                                && effect.get("effect").is_some_and(|effect| *effect != 0.0)
                        })
                    }) {
                        result.push(id)?;
                    }
                }
                Ok(result)
            })?,
        )?;
        // ClassicAPI's `C_SpellBook.GetSpellBookItemInfo(slotIndex, spellBank)` (`spell/Info.cpp`):
        // the 1-based slot of the player's book (bank 0) or the pet's (1), nil for an empty or
        // out-of-range slot. Spell or PetAction, the spell id as the action, the rank as
        // `subName` ("" for none), the icon as its path (no file ids), never off-spec, and the
        // spellbook tab as `skillLineIndex`.
        book.set(
            "GetSpellBookItemInfo",
            lua.create_function(|lua, (slot, bank): (Value, Option<i64>)| {
                let Some(index) = lua
                    .coerce_integer(slot)?
                    .and_then(|slot| usize::try_from(slot).ok())
                    .and_then(|slot| slot.checked_sub(1))
                else {
                    return Ok(None);
                };
                let pet = bank == Some(1);
                let Some(view) = benilla_ui::script::pfui_host::book_slot(lua, pet, index) else {
                    return Ok(None);
                };
                let info = lua.create_table()?;
                info.set("itemType", if pet { 3 } else { 1 })?;
                info.set("actionID", view.spell_id)?;
                info.set("spellID", view.spell_id)?;
                info.set("name", view.name)?;
                info.set("subName", view.rank.unwrap_or_default())?;
                info.set("iconID", view.texture)?;
                info.set("isPassive", view.passive)?;
                info.set("isOffSpec", false)?;
                // The spellbook tab that holds the slot; the pet's book has none.
                if !pet {
                    let tab = getters::tab_of_slot(lua, index as i64 + 1);
                    info.set("skillLineIndex", tab)?;
                }
                Ok(Some(info))
            })?,
        )?;
        lua.globals().set("C_SpellBook", book)?;
        // `C_Spell.GetSpellTexture`: the shown icon, then the spell's own, nothing with neither.
        let r = records.clone();
        api.set(
            "GetSpellTexture",
            lua.create_function(move |lua, id: Value| {
                let Some((id, spell)) =
                    resolved(lua, &id)?.and_then(|id| r.get(&id).map(|spell| (id, spell)))
                else {
                    return Ok(MultiValue::new());
                };
                let shown = display_icon(lua, id, spell);
                if shown.is_none() && spell.icon.is_none() {
                    return Ok(MultiValue::new());
                }
                Ok(MultiValue::from_vec(vec![
                    shown.into_lua(lua)?,
                    spell.icon.clone().into_lua(lua)?,
                ]))
            })?,
        )?;
        for name in ["GetSpellName", "GetSpellSubtext"] {
            let records = records.clone();
            api.set(
                name,
                lua.create_function(move |lua, id: Value| {
                    let spell = resolved(lua, &id)?.and_then(|id| records.get(&id));
                    // An empty string of the record is none.
                    Ok(spell
                        .map(|s| match name {
                            "GetSpellName" => s.name.as_str(),
                            _ => s.rank.as_str(),
                        })
                        .filter(|text| !text.is_empty())
                        .map(str::to_owned))
                })?,
            )?;
        }
        let r = records.clone();
        api.set(
            "GetSpellDispelType",
            lua.create_function(move |lua, id: Value| {
                Ok(resolved(lua, &id)?
                    .and_then(|id| r.get(&id))
                    .map_or(0, |s| s.dispel))
            })?,
        )?;
        let r = records.clone();
        api.set(
            "IsSpellPassive",
            lua.create_function(move |lua, id: Value| {
                Ok(resolved(lua, &id)?
                    .and_then(|id| r.get(&id))
                    .is_some_and(|s| s.attributes & 0x40 != 0))
            })?,
        )?;
        let r = records.clone();
        api.set(
            "IsNextMeleeSpell",
            lua.create_function(move |lua, id: Value| {
                Ok(resolved(lua, &id)?
                    .and_then(|id| r.get(&id))
                    .is_some_and(|s| s.attributes & 0x404 != 0))
            })?,
        )?;
        let r = records.clone();
        api.set(
            "GetSpellReagents",
            lua.create_function(move |lua, id: Value| {
                let Some(spell) = resolved(lua, &id)?.and_then(|id| r.get(&id)) else {
                    return Ok(None);
                };
                let result = lua.create_table()?;
                for (index, (id, count)) in spell.reagents.iter().enumerate() {
                    let reagent = lua.create_table()?;
                    reagent.set("itemID", *id)?;
                    reagent.set("count", *count)?;
                    result.set(index + 1, reagent)?;
                }
                Ok(Some(result))
            })?,
        )?;
        states::install(lua, records.clone())?;
        let r = records.clone();
        api.set(
            "GetSpellEffectInfo",
            lua.create_function(move |lua, id: Value| {
                let Some(spell) = resolved(lua, &id)?.and_then(|id| r.get(&id)) else {
                    return Ok(None);
                };
                let result = lua.create_table()?;
                for (index, fields) in spell.effects.iter().enumerate() {
                    let effect = lua.create_table()?;
                    for (name, value) in fields {
                        if !INTERNAL_EFFECT_FIELDS.contains(name) {
                            effect.set(*name, *value)?;
                        }
                    }
                    result.set(index + 1, effect)?;
                }
                Ok(Some(result))
            })?,
        )?;
        // What `C_LossOfControl` reads of a spell (`lossofcontrol/Info.cpp`): its icon, school,
        // mechanic and PreventionType, and each effect's aura type and mechanic; nil for no row.
        let r = records.clone();
        lua.set_named_registry_value(
            SPELL_CONTROL,
            lua.create_function(move |lua, id: u32| {
                let Some(spell) = r.get(&id) else {
                    return Ok(None);
                };
                let result = lua.create_table()?;
                result.set("icon", spell.icon.clone())?;
                result.set("school", spell.school)?;
                result.set("mechanic", spell.mechanic)?;
                result.set("prevention", spell.prevention_type)?;
                let effects = lua.create_table()?;
                for (index, fields) in spell.effects.iter().enumerate() {
                    let effect = lua.create_table()?;
                    effect.set("aura", fields.get("auraName").copied().unwrap_or(0.0))?;
                    effect.set("mechanic", fields.get("mechanic").copied().unwrap_or(0.0))?;
                    effects.set(index + 1, effect)?;
                }
                result.set("effects", effects)?;
                Ok(Some(result))
            })?,
        )?;
        // ClassicAPI's spell loads (`spell/Data.cpp`): Spell.dbc is resident, so a spell is cached
        // exactly when its record exists and a load answers inside the call, `(spellID, true)` for
        // a record and `(spellID, nil)` for an id with none; an identifier that names no spell id
        // fires nothing.
        let r = records.clone();
        api.set(
            "IsSpellDataCached",
            lua.create_function(move |lua, spell: Value| {
                Ok(resolved(lua, &spell)?.is_some_and(|id| r.contains_key(&id)))
            })?,
        )?;
        // ClassicAPI's `C_Spell.GetSpellDescription(spellIdentifier)` (`spell/Description.cpp`): the
        // description at base values, nil for no such spell or none; `...ForItemLocation` gives
        // the same text and raises its usage error when the location is not a table or a string.
        let description = |lua: &mlua::Lua, spell: Value| -> mlua::Result<Option<String>> {
            Ok(resolved(lua, &spell)?.and_then(|id| {
                benilla_ui::script::pfui_host::spell_description::spell_description(lua, id)
            }))
        };
        api.set(
            "GetSpellDescription",
            lua.create_function(move |lua, spell: Value| description(lua, spell))?,
        )?;
        api.set(
            "GetSpellDescriptionForItemLocation",
            lua.create_function(move |lua, (spell, location): (Value, Value)| {
                if !matches!(location, Value::Table(_) | Value::String(_)) {
                    return Err(mlua::Error::runtime(
                        "Usage: local description = C_Spell.GetSpellDescriptionForItemLocation(spellIdentifier, itemLocation)",
                    ));
                }
                description(lua, spell)
            })?,
        )?;
        // ClassicAPI's `C_Spell.DoesSpellExist(spellID)` (`spell/Exists.cpp`): a number naming a
        // `Spell.dbc` record; any other value, or an id below 1, is false.
        let r = records.clone();
        api.set(
            "DoesSpellExist",
            lua.create_function(move |lua, spell: Value| {
                let id = match spell {
                    Value::Integer(_) | Value::Number(_) => lua.coerce_number(spell)?,
                    Value::String(_) => lua.coerce_number(spell)?,
                    _ => None,
                };
                Ok(id
                    .filter(|id| id.is_finite() && *id >= 1.0 && *id <= f64::from(u32::MAX))
                    .is_some_and(|id| r.contains_key(&(id as u32))))
            })?,
        )?;
        let r = records.clone();
        api.set(
            "RequestLoadSpellData",
            lua.create_function(move |lua, spell: Value| {
                let Some(id) = resolved(lua, &spell)? else {
                    return Ok(());
                };
                let found = r.contains_key(&id);
                benilla_ui::script::pfui_host::fire_pfui_event(
                    lua,
                    "SPELL_DATA_LOAD_RESULT",
                    vec![
                        benilla_ui::script::ScriptValue::Int(i64::from(id)),
                        if found {
                            benilla_ui::script::ScriptValue::Bool(true)
                        } else {
                            benilla_ui::script::ScriptValue::Nil
                        },
                    ],
                );
                Ok(())
            })?,
        )?;
        // ClassicAPI's `IsDressableItem(item)` (`item/Dressable.cpp`, 4.3.4's): 1 for an item with
        // an inventory type, or a recipe whose spell (effect 0 LEARN_SPELL) teaches one whose
        // effect 0 creates such an item, each of the item's five spells tested in turn; else nil.
        // Read from the cache, so an uncached item or product is not dressable.
        let r = records.clone();
        lua.globals().set(
            "IsDressableItem",
            lua.create_function(move |lua, item: Value| {
                let globals = lua.globals();
                let c_item: Table = globals.get("C_Item")?;
                let inventory_type = |id: i64| -> mlua::Result<bool> {
                    Ok(c_item
                        .get::<mlua::Function>("GetItemInventoryTypeByID")?
                        .call::<Option<i64>>(id)?
                        .is_some_and(|t| t != 0))
                };
                let Some(id) = c_item
                    .get::<mlua::Function>("GetItemInfoInstant")?
                    .call::<Option<i64>>(item)?
                else {
                    return Ok(None);
                };
                if inventory_type(id)? {
                    return Ok(Some(1));
                }
                let effect0 = |spell: u32| r.get(&spell).and_then(|s| s.effects.first().cloned());
                let item_id = u32::try_from(id).unwrap_or(0);
                for spell in benilla_ui::script::pfui_host::items::spell_ids(lua, item_id) {
                    let created = effect0(spell)
                        .filter(|e| e.get("effect") == Some(&EFFECT_LEARN_SPELL))
                        .and_then(|e| e.get("triggerSpell").map(|t| *t as u32))
                        .and_then(effect0)
                        .filter(|e| e.get("effect") == Some(&EFFECT_CREATE_ITEM))
                        .and_then(|e| e.get("itemType").map(|t| *t as i64))
                        .filter(|id| *id > 0);
                    if let Some(made) = created {
                        if inventory_type(made)? {
                            return Ok(Some(1));
                        }
                    }
                }
                Ok(None)
            })?,
        )?;
        lua.globals().set("C_Spell", api)?;
        // The record getters join both tables once they stand.
        getters::install(lua, records.clone())?;
        let r = records.clone();
        benilla_ui::script::pfui_host::auras::install_spell_cancel(lua, move |id| {
            r.contains_key(&id)
        })?;
        benilla_ui::script::pfui_host::macro_verbs::install_spell_verbs(lua)?;
        benilla_ui::script::pfui_host::casts::install(lua)?;
        benilla_ui::script::pfui_host::target_item::install(
            lua,
            self.0
                .iter()
                .filter_map(|(id, spell)| Some((*id, spell.enchant_target?)))
                .collect(),
        )?;
        crate::chunk(lua, SPELL_ENGINE)?
            .set_name("@benilla-pfui/spell_engine.lua")
            .exec()?;
        // The spell lockout getters `engine_tail.lua` left for the tables made here.
        if let Some(deferred) = lua.named_registry_value::<Option<Table>>(LOCKOUTS)? {
            for (namespace, functions) in deferred.pairs::<String, Table>().flatten() {
                let api: Table = lua.globals().get(namespace.as_str())?;
                for (name, function) in functions.pairs::<String, Value>().flatten() {
                    api.set(name, function)?;
                }
            }
        }
        runtime::install(lua, records.clone())?;
        if let Some(takes_bufs) = lua.named_registry_value::<Option<mlua::Function>>(BUFS)? {
            takes_bufs.call::<()>(())?;
        }
        crate::action_reads::install(lua, records)
    }
}

/// The ClassicAPI calls built on the catalog's own `C_Spell`.
const SPELL_ENGINE: &str = r#"
function C_Spell.CastingInfo() return C_Spell.UnitCastingInfo("player") end

-- A single school's name; a mask of more than one school has none here.
function C_Spell.GetSchoolString(mask)
  mask = math.floor(tonumber(mask) or 0)
  local masks = {1, 2, 4, 8, 16, 32, 64}
  for school = 0, 6 do
    if mask == masks[school + 1] then return getglobal("SPELL_SCHOOL" .. school .. "_CAP") or "Unknown" end
  end
  return "Unknown"
end

-- Modern's link alone; the global `GetSpellLink` adds the id.
function C_Spell.GetSpellLink(spell) return (GetSpellLink(spell)) end

-- A spell of a book onto the cursor through the engine's own pickup; a passive one is refused before
-- the cursor is touched (`spell/Pickup.cpp`).
local pickup = PickupSpell
local function fromBook(slot, bank)
  local info = C_SpellBook.GetSpellBookItemInfo(slot, bank)
  if info and not info.isPassive then pickup(slot, bank == 1 and "pet" or "spell") end
end
-- A spell the player's own book holds.
function C_Spell.PickupSpell(spell)
  local info = C_Spell.GetSpellInfo(spell)
  local slot, book = nil, nil
  if info then slot, book = FindSpellBookSlotByID(info.spellID) end
  if book == "spell" then fromBook(slot, 0) end
end
function C_SpellBook.PickupSpellBookItem(slot, bank)
  slot = tonumber(slot)
  if not slot or slot < 1 then return end
  bank = tonumber(bank)
  fromBook(math.floor(slot), bank and bank >= 1 and bank < 2 and 1 or 0)
end
"#;
