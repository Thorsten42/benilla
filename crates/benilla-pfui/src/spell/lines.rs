//! The spell getters that read the skill-line, mechanic and talent tables beside `Spell.dbc`:
//! a spell's skill line and the player's rank in one, the spells a level brings, a spell's
//! mechanic by name, and the talent IDs and spells by tree position, for the player's class or
//! any other, with `GameTooltip:SetTalentByID`.
//!
//! Follows ClassicAPI's `spell/SkillLine.cpp`, `spell/Level.cpp`, `spell/Mechanic.cpp`,
//! `talent/Info.cpp`, `talent/SpellSet.cpp`, `talent/Tooltip.cpp`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use benilla_ui::script::pfui_host::{self, own_globals, spell_state, units};
use mlua::{Lua, Table, Value};

use crate::creature::{localized, number, rows, rows_as_stored, string};

/// One `SkillLineAbility.dbc` row.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Ability {
    line: u32,
    spell: u32,
    race_mask: u32,
    class_mask: u32,
    exclude_race: u32,
    exclude_class: u32,
    superseded_by: u32,
}

/// One `TalentTab.dbc` row: its id and class mask.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct TalentTab {
    id: u32,
    class_mask: u32,
}

/// One `Talent.dbc` row: its id, tab and rank spells.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Talent {
    id: u32,
    tab: u32,
    ranks: [u32; 9],
}

/// The class bits of 1.12's classes (1-5, 7-9, 11): a `SkillLineAbility` class mask with any
/// other bit is junk data ClassicAPI's level walk drops.
const VALID_CLASS_MASK: u32 = 0b101_1101_1111;
/// `SPELL_ATTR_DO_NOT_DISPLAY`.
const ATTR_DO_NOT_DISPLAY: u32 = 0x80;

#[derive(Clone, Debug, Default)]
pub struct Catalog {
    /// The abilities in row order.
    abilities: Vec<Ability>,
    /// Each line's localized name.
    lines: HashMap<u32, String>,
    /// Each mechanic's enUS name.
    mechanics: HashMap<u32, String>,
    /// The talent tabs and talents in the files' own order, which the engine's tree builder walks
    /// (`0x4f2c00`): a class's tabs do not lie by id there.
    tabs: Vec<TalentTab>,
    talents: Vec<Talent>,
    /// Race and class file tokens, upper-cased, to their ids.
    races: HashMap<String, u32>,
    classes: HashMap<String, u32>,
}

impl Catalog {
    /// Reads the tables; a table the install lacks leaves its getters with no rows.
    pub fn read(
        read: &dyn Fn(&str) -> Option<Vec<u8>>,
        locale: &str,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let slots = [
            "enUS", "koKR", "frFR", "deDE", "zhCN", "zhTW", "esES", "esMX",
        ];
        let locale = slots.iter().position(|name| *name == locale).unwrap_or(0);
        let mut catalog = Self::default();
        let mut abilities = Vec::new();
        for row in rows(read, "SkillLineAbility", 15)?.records() {
            abilities.push((
                number(row, 0)?,
                Ability {
                    line: number(row, 1)?,
                    spell: number(row, 2)?,
                    race_mask: number(row, 3)?,
                    class_mask: number(row, 4)?,
                    exclude_race: number(row, 5)?,
                    exclude_class: number(row, 6)?,
                    superseded_by: number(row, 8)?,
                },
            ));
        }
        abilities.sort_by_key(|(id, _)| *id);
        catalog.abilities = abilities.into_iter().map(|(_, a)| a).collect();
        let lines = rows_as_stored(read, "SkillLine")?;
        for row in lines.records() {
            // A name the client's language lacks reads as none (`DBC::LocalizedString`).
            let name = localized(&lines, row, 3, locale)?;
            if !name.is_empty() {
                catalog.lines.insert(number(row, 0)?, name);
            }
        }
        if let Ok(mechanics) = rows_as_stored(read, "SpellMechanic") {
            for row in mechanics.records() {
                catalog
                    .mechanics
                    .insert(number(row, 0)?, string(&mechanics, row, 1)?);
            }
        }
        for row in rows_as_stored(read, "TalentTab")?.records() {
            catalog.tabs.push(TalentTab {
                id: number(row, 0)?,
                class_mask: number(row, 12)?,
            });
        }
        for row in rows_as_stored(read, "Talent")?.records() {
            let mut ranks = [0; 9];
            for (i, rank) in ranks.iter_mut().enumerate() {
                *rank = number(row, 4 + i)?;
            }
            catalog.talents.push(Talent {
                id: number(row, 0)?,
                tab: number(row, 1)?,
                ranks,
            });
        }
        let races = rows(read, "ChrRaces", 29)?;
        for row in races.records() {
            catalog
                .races
                .insert(string(&races, row, 15)?.to_uppercase(), number(row, 0)?);
        }
        let classes = rows(read, "ChrClasses", 17)?;
        for row in classes.records() {
            catalog
                .classes
                .insert(string(&classes, row, 14)?.to_uppercase(), number(row, 0)?);
        }
        Ok(catalog)
    }

    /// The player's class and race ids, `(0, 0)` before the player is known.
    fn player_class_race(&self, lua: &Lua) -> mlua::Result<(u32, u32)> {
        let file = |name: &str| -> mlua::Result<Option<String>> {
            let f: mlua::Function = own_globals::get(lua, name)?;
            let (_, file): (Value, Option<String>) = f.call("player")?;
            Ok(file.map(|f| f.to_uppercase()))
        };
        let class = file("UnitClass")?
            .and_then(|f| self.classes.get(&f).copied())
            .unwrap_or(0);
        let race = file("UnitRace")?
            .and_then(|f| self.races.get(&f).copied())
            .unwrap_or(0);
        Ok((class, race))
    }

    /// `FindSkillIDForSpell`: the first row for the spell whose masks take the player, else the
    /// first row with a line; with no player known, the first.
    fn skill_for_spell(&self, spell: u32, class: u32, race: u32) -> u32 {
        let bit = |id: u32| if id == 0 { 0 } else { 1u32 << ((id - 1) & 31) };
        let (class_bit, race_bit) = (bit(class), bit(race));
        let mut fallback = 0;
        for a in self
            .abilities
            .iter()
            .filter(|a| a.spell == spell && a.line != 0)
        {
            if fallback == 0 {
                fallback = a.line;
            }
            if class_bit == 0 {
                return a.line;
            }
            if a.exclude_class & class_bit != 0 || a.exclude_race & race_bit != 0 {
                continue;
            }
            if (a.class_mask == 0 || a.class_mask & class_bit != 0)
                && (a.race_mask == 0 || a.race_mask & race_bit != 0)
            {
                return a.line;
            }
        }
        fallback
    }

    /// `Talent::SpellSet::RankSet`: every spell a talent's rank column names.
    fn rank_set(&self) -> HashSet<u32> {
        self.talents
            .iter()
            .flat_map(|t| t.ranks)
            .filter(|s| *s != 0)
            .collect()
    }

    /// `NthClassTalentTabID` then `NthTabTalentRecord`: the talent at the 1-based tab and index
    /// of a class's tree, in row order.
    fn talent_for_class(&self, class: i64, tab: i64, index: i64) -> Option<&Talent> {
        if !(1..=31).contains(&class) || tab < 1 || index < 1 {
            return None;
        }
        let bit = 1u32 << ((class - 1) & 31);
        let tab_id = self
            .tabs
            .iter()
            .filter(|t| t.class_mask == 0 || t.class_mask & bit != 0)
            .nth(usize::try_from(tab - 1).ok()?)?
            .id;
        self.talents
            .iter()
            .filter(|t| t.tab == tab_id)
            .nth(usize::try_from(index - 1).ok()?)
    }

    pub fn install(&self, lua: &Lua, spells: &crate::spell::Catalog) -> mlua::Result<()> {
        let me = Rc::new(self.clone());
        let ranks = Rc::new(me.rank_set());
        // `LineSet`: the rank spells closed over the abilities' superseding links.
        let lines_set = {
            let next: HashMap<u32, u32> = me
                .abilities
                .iter()
                .filter(|a| a.spell > 0 && a.superseded_by > 0)
                .map(|a| (a.spell, a.superseded_by))
                .collect();
            let mut set = HashSet::new();
            for &spell in ranks.iter() {
                let mut cur = spell;
                for _ in 0..32 {
                    if cur == 0 || !set.insert(cur) {
                        break;
                    }
                    cur = next.get(&cur).copied().unwrap_or(0);
                }
            }
            set
        };
        let name_of = |id: u32| {
            spells
                .0
                .get(&id)
                .map(|s| s.name.clone())
                .filter(|n| !n.is_empty())
        };
        // `NameSet`: the rank spells' names, the fallback for chains no link covers.
        let names: HashSet<String> = ranks.iter().filter_map(|id| name_of(*id)).collect();
        let spell_names: HashMap<u32, String> = spells
            .0
            .iter()
            .filter(|(_, s)| !s.name.is_empty())
            .map(|(id, s)| (*id, s.name.clone()))
            .collect();
        let is_talent_line = Rc::new(move |id: u32| {
            lines_set.contains(&id) || spell_names.get(&id).is_some_and(|n| names.contains(n))
        });
        let attributes: Rc<BTreeMap<u32, (u32, u32)>> = Rc::new(
            spells
                .0
                .iter()
                .map(|(id, s)| (*id, (s.attributes, s.record.base_level)))
                .collect(),
        );

        let g = lua.globals();
        let book: Table = g.get("C_SpellBook")?;
        let api: Table = g.get("C_Spell")?;
        // `(int)`: a number an int does not hold reads as 0, which no getter here answers.
        let int = |lua: &Lua, v: &Value| -> mlua::Result<Option<i64>> {
            Ok(lua.coerce_number(v.clone())?.map(|n| {
                if n.is_finite() && n.abs() < 2_147_483_648.0 {
                    n as i64
                } else {
                    0
                }
            }))
        };
        // The number, or no value at all.
        let number_or_nothing = |id: Option<u32>| match id.filter(|id| *id != 0) {
            Some(id) => mlua::MultiValue::from_vec(vec![Value::Integer(id.into())]),
            None => mlua::MultiValue::new(),
        };

        // SkillLine.cpp.
        let c = me.clone();
        book.set(
            "GetSpellSkillLine",
            lua.create_function(move |lua, id: Value| {
                let Some(id) = int(lua, &id)?.and_then(|id| u32::try_from(id).ok()) else {
                    return Ok((None, None));
                };
                if id == 0 {
                    return Ok((None, None));
                }
                let (class, race) = c.player_class_race(lua)?;
                let line = c.skill_for_spell(id, class, race);
                Ok(match c.lines.get(&line) {
                    Some(name) if line != 0 => (Some(name.clone()), Some(line)),
                    _ => (None, None),
                })
            })?,
        )?;
        let c = me.clone();
        book.set(
            "GetSkillLineName",
            lua.create_function(move |lua, id: Value| {
                Ok(int(lua, &id)?
                    .filter(|id| *id > 0)
                    .and_then(|id| c.lines.get(&(id as u32)).cloned()))
            })?,
        )?;
        book.set(
            "GetSkillLineRank",
            lua.create_function(move |lua, id: Value| {
                let Some(id) = int(lua, &id)?.filter(|id| *id > 0) else {
                    return Ok(mlua::MultiValue::from_vec(vec![Value::Nil]));
                };
                let Some((rank, max, bonus)) = spell_state::skill_rank(lua, id as u32) else {
                    return Ok(mlua::MultiValue::from_vec(vec![Value::Nil]));
                };
                Ok(mlua::MultiValue::from_vec(vec![
                    Value::Integer(rank.into()),
                    Value::Integer(max.into()),
                    Value::Integer(bonus.into()),
                ]))
            })?,
        )?;

        // Level.cpp's `GetCurrentLevelSpells([level])`: the class spells and racials the
        // player's class and race take at the level, talents and hidden spells left out, each
        // once, in row order; an empty table before the player is known.
        let c = me.clone();
        let r = ranks.clone();
        let a = attributes.clone();
        book.set(
            "GetCurrentLevelSpells",
            lua.create_function(move |lua, level: Value| {
                let list = lua.create_table()?;
                let wanted = int(lua, &level)?;
                let (class, race) = c.player_class_race(lua)?;
                let unit_level: mlua::Function = own_globals::get(lua, "UnitLevel")?;
                let player_level = unit_level.call::<Option<i64>>("player")?.unwrap_or(0);
                if class == 0 || race == 0 || player_level <= 0 {
                    return Ok(list);
                }
                let level = wanted.filter(|l| *l > 0).unwrap_or(player_level);
                let (class_bit, race_bit) = (1u32 << ((class - 1) & 31), 1u32 << ((race - 1) & 31));
                let mut seen = HashSet::new();
                for ab in &c.abilities {
                    if ab.exclude_class & class_bit != 0 || ab.exclude_race & race_bit != 0 {
                        continue;
                    }
                    if ab.race_mask != 0 && ab.race_mask & race_bit == 0 {
                        continue;
                    }
                    let class_spell =
                        ab.class_mask & !VALID_CLASS_MASK == 0 && ab.class_mask & class_bit != 0;
                    let racial = ab.class_mask == 0 && ab.race_mask != 0;
                    if !class_spell && !racial || ab.spell == 0 {
                        continue;
                    }
                    let Some(&(attributes, base_level)) = a.get(&ab.spell) else {
                        continue;
                    };
                    if i64::from(base_level) != level
                        || r.contains(&ab.spell)
                        || attributes & ATTR_DO_NOT_DISPLAY != 0
                        || !seen.insert(ab.spell)
                    {
                        continue;
                    }
                    list.raw_push(ab.spell)?;
                }
                Ok(list)
            })?,
        )?;

        // Mechanic.cpp: nothing for no row; the mechanic and its enUS name, nil for none.
        let c = me.clone();
        let mechanics: Rc<HashMap<u32, u32>> =
            Rc::new(spells.0.iter().map(|(id, s)| (*id, s.mechanic)).collect());
        api.set(
            "GetSpellMechanicByID",
            lua.create_function(move |lua, id: Value| {
                let (id, _) = units::spell_arg(lua, &id)?;
                let Some(&mechanic) = u32::try_from(id).ok().and_then(|id| mechanics.get(&id))
                else {
                    return Ok(mlua::MultiValue::new());
                };
                let name = (mechanic != 0)
                    .then(|| c.mechanics.get(&mechanic).cloned())
                    .flatten()
                    .filter(|n| !n.is_empty());
                Ok(mlua::MultiValue::from_vec(vec![
                    Value::Integer(mechanic.into()),
                    match name {
                        Some(n) => Value::String(lua.create_string(n)?),
                        None => Value::Nil,
                    },
                ]))
            })?,
        )?;

        // talent/Info.cpp.
        let usage_spell = "Usage: GetTalentSpellID(tabIndex, talentIndex[, rank[, classID]])";
        let c = me.clone();
        g.set(
            "GetTalentSpellID",
            lua.create_function(
                move |lua, (tab, index, rank, class): (Value, Value, Value, Value)| {
                    let (Some(tab), Some(index)) = (int(lua, &tab)?, int(lua, &index)?) else {
                        return Err(mlua::Error::runtime(usage_spell));
                    };
                    if tab < 1 || index < 1 {
                        return Ok(mlua::MultiValue::new());
                    }
                    let rank = int(lua, &rank)?;
                    if rank.is_some_and(|r| !(1..=9).contains(&r)) {
                        return Ok(mlua::MultiValue::new());
                    }
                    if let Some(class) = int(lua, &class)? {
                        let spell = c
                            .talent_for_class(class, tab, index)
                            .map(|t| t.ranks[rank.unwrap_or(1) as usize - 1]);
                        return Ok(number_or_nothing(spell));
                    }
                    let spell =
                        spell_state::talent_at(lua, tab as usize, index as usize).and_then(|t| {
                            let rank = rank.unwrap_or_else(|| i64::from(t.rank.max(1)));
                            t.ranks.get(rank as usize - 1).copied()
                        });
                    Ok(number_or_nothing(spell))
                },
            )?,
        )?;
        let usage_id = "Usage: GetTalentIDByIndex(tabIndex, talentIndex[, classID])";
        let c = me.clone();
        g.set(
            "GetTalentIDByIndex",
            lua.create_function(move |lua, (tab, index, class): (Value, Value, Value)| {
                let (Some(tab), Some(index)) = (int(lua, &tab)?, int(lua, &index)?) else {
                    return Err(mlua::Error::runtime(usage_id));
                };
                if tab < 1 || index < 1 {
                    return Ok(mlua::MultiValue::new());
                }
                let id = match int(lua, &class)? {
                    Some(class) => c.talent_for_class(class, tab, index).map(|t| t.id),
                    None => spell_state::talent_at(lua, tab as usize, index as usize)
                        .map(|t| t.talent_id),
                };
                Ok(number_or_nothing(id))
            })?,
        )?;

        // talent/SpellSet.cpp: a player-book slot whose spell is a talent's line.
        let line = is_talent_line.clone();
        book.set(
            "IsClassTalentSpellBookItem",
            lua.create_function(move |lua, (slot, bank): (Value, Value)| {
                let pet = matches!(bank, Value::Integer(_) | Value::Number(_))
                    && int(lua, &bank)? == Some(1);
                let Some(slot) = int(lua, &slot)? else {
                    return Ok(false);
                };
                let id = usize::try_from(slot - 1)
                    .ok()
                    .and_then(|i| pfui_host::book_slot(lua, pet, i))
                    .map_or(0, |v| v.spell_id);
                Ok(!pet && id > 0 && line(id))
            })?,
        )?;

        // talent/Tooltip.cpp: the player's talent through `SetTalent`, any other through its
        // rank-1 spell's tooltip.
        let c = me.clone();
        spell_state::install_set_talent_by_id(lua, move |id| {
            c.talents
                .iter()
                .find(|t| t.id == id)
                .map(|t| t.ranks[0])
                .filter(|s| *s != 0)
        })
    }
}
