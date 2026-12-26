//! The TradeSkill window's 3.3.5 filters: `TradeSkillOnlyShowMakeable(show)`,
//! `TradeSkillOnlyShowSkillUps(show)`, `SetTradeSkillItemLevelFilter(minLevel, maxLevel)` and
//! `SetTradeSkillItemNameFilter(text)` with their two getters, and `TRADE_SKILL_FILTER_UPDATE`.
//!
//! They hide a recipe in 1.12's own pass over the list ([`tradeskill::view`]) where its slot filter
//! does, so a group whose recipes are all hidden loses its header. The pass asks a set of spells;
//! [`settle`] fills it ahead of each, a reading of texts being none for a pass that holds the
//! model.
//!
//! Another skill line clears the name, level and makeable filters and keeps the skill-up one, a
//! logout clears the name ([`logout`]), and a `/reload` nothing.
//!
//! Follows ClassicAPI's `tradeskill/Filter.cpp`.

use std::collections::HashSet;

use mlua::{Lua, Value};

use super::{item_search, items, own_globals, session, spell_description};
use crate::script::binding_abi::{is_number, optional_string};
use crate::script::item_stats::{ItemSpellLine, ItemTemplateView};
use crate::script::tooltip_item::names::stat_key;
use crate::script::tradeskill::{view, TradeSkillRecipe};
use crate::script::{tick, Model};
use crate::strings::{fill, global, Arg};

const LEVEL_USAGE: &str = "Usage: SetTradeSkillItemLevelFilter(minLevel, maxLevel)";

/// `TRADESKILL_DIFFICULTY_EASY`'s tier, the last that still raises the skill.
const EASY: u8 = 2;

/// The filters, for the process: the interface's VM comes and goes over them.
#[derive(Clone, Debug, Default)]
struct Filters {
    /// The skill line they belong to.
    line: u32,
    makeable: bool,
    skill_ups: bool,
    min_level: i32,
    max_level: i32,
    /// Folded; empty for none.
    name: String,
}

impl Filters {
    fn idle(&self) -> bool {
        !self.makeable && !self.skill_ups && !self.by_item()
    }

    /// Whether the recipe's spell and its item are read (`Profession_FilterSpell`).
    fn by_item(&self) -> bool {
        self.min_level != 0 || self.max_level != 0 || !self.name.is_empty()
    }
}

/// The filters as they stand for the open line, another one having cleared what belongs to it.
fn current(lua: &Lua) -> Filters {
    let open = {
        let model = lua.app_data_ref::<Model>().expect("model app_data");
        let open = model
            .trade_skill
            .as_ref()
            .filter(|_| model.trade_skill_open);
        open.map_or(0, |t| t.line)
    };
    session::with(lua, |filters: &mut Filters| {
        if open != 0 && open != filters.line {
            *filters = Filters {
                line: open,
                skill_ups: filters.skill_ups,
                ..Filters::default()
            };
        }
        filters.clone()
    })
}

/// A logout (`CGTradeSkillInfo::ShutdownGame`): the name filter goes and the line is forgotten, so
/// the next open clears the others.
pub fn logout(store: &session::SessionStore) {
    store.with(|filters: &mut Filters| {
        filters.name.clear();
        filters.line = 0;
    });
}

/// Name the recipes the filters hide, for the pass that follows over the same list.
pub(in crate::script) fn settle(lua: &Lua) {
    if !super::layer_installed(lua) {
        return;
    }
    let filters = current(lua);
    let mut hidden = HashSet::new();
    if !filters.idle() {
        let recipes = lua
            .app_data_ref::<Model>()
            .expect("model app_data")
            .trade_skill
            .as_ref()
            .map_or_else(Vec::new, |t| t.recipes.clone());
        hidden = recipes
            .iter()
            .filter(|recipe| !passes(lua, recipe, &filters))
            .map(|recipe| recipe.spell_id)
            .collect();
    }
    lua.app_data_mut::<Model>()
        .expect("model app_data")
        .trade_skill_filtered = hidden;
}

/// Whether a recipe stands under the filters. One with no reagent is always makeable: 3.3.5 keeps
/// its count at -1, where 1.12's build stores 0.
fn passes(lua: &Lua, recipe: &TradeSkillRecipe, filters: &Filters) -> bool {
    if filters.makeable && recipe.num_available == 0 && !recipe.reagents.is_empty() {
        return false;
    }
    if filters.skill_ups && recipe.difficulty.tier() > EASY {
        return false;
    }
    if !filters.by_item() {
        return true;
    }
    let item = items::cached_peek(lua, Value::Integer(i64::from(recipe.product_item)))
        .ok()
        .flatten();
    if let Some(item) = &item {
        let required = item.required_level as i32;
        if (filters.min_level != 0 && required < filters.min_level)
            || (filters.max_level != 0 && required > filters.max_level)
        {
            return false;
        }
    }
    if filters.name.is_empty() {
        return true;
    }
    let locale = locale(lua);
    let found = |text: &str| {
        !text.is_empty() && item_search::fold(text, &locale).contains(filters.name.as_str())
    };
    item.is_some_and(|item| item_texts(lua, &item).iter().any(|t| found(t)))
        || recipe_names(recipe).any(found)
        || spell_description::spell_description(lua, recipe.spell_id).is_some_and(|t| found(&t))
}

/// The created item's texts: the stats it adds, its resistances, its spells and its description.
fn item_texts(lua: &Lua, item: &ItemTemplateView) -> Vec<String> {
    let text = |key: &str| global(lua, key).unwrap_or_default();
    let mut out: Vec<String> = item
        .stats
        .iter()
        .filter(|(_, value)| *value > 0)
        .filter_map(|&(kind, value)| {
            let template = text(stat_key(kind)?);
            Some(fill(&template, &[Arg::S("+"), Arg::D(i64::from(value))]))
        })
        .collect();
    let sign = |value: i32| if value > 0 { "+" } else { "-" };
    let size = |value: i32| Arg::D(i64::from(value.unsigned_abs()));
    let holy = item.resistances[0];
    if item.resistances.iter().all(|&value| value == holy) {
        if holy != 0 {
            let template = text("ITEM_RESIST_ALL");
            out.push(fill(&template, &[Arg::S(sign(holy)), size(holy)]));
        }
    } else {
        // Fire to Arcane; the client gives Holy no line.
        for (school, &value) in item.resistances.iter().enumerate().skip(1) {
            if value != 0 {
                let name = text(&format!("SPELL_SCHOOL{}_CAP", school + 1));
                let template = text("ITEM_RESIST_SINGLE");
                out.push(fill(
                    &template,
                    &[Arg::S(sign(value)), size(value), Arg::S(&name)],
                ));
            }
        }
    }
    // Deviation: a spell of the item with no description gives no text because the record keeps
    // its described spells alone, where the DLL folds "Use:" by itself.
    out.extend(item.spell_lines.iter().map(|line| spell_text(line, &text)));
    out.push(item.description.clone());
    out
}

fn spell_text(line: &ItemSpellLine, text: &dyn Fn(&str) -> String) -> String {
    let prefix = match line.trigger {
        0 => "ITEM_SPELL_TRIGGER_ONUSE",
        1 => "ITEM_SPELL_TRIGGER_ONEQUIP",
        2 => "ITEM_SPELL_TRIGGER_ONPROC",
        _ => return line.text.clone(),
    };
    format!("{} {}", text(prefix), line.text)
}

/// The recipe's name, its reagents' and its tools', the spell focus among them.
fn recipe_names(recipe: &TradeSkillRecipe) -> impl Iterator<Item = &str> {
    std::iter::once(recipe.name.as_str())
        .chain(recipe.reagents.iter().filter_map(|r| r.name.as_deref()))
        .chain(recipe.tools.iter().map(|(name, _)| name.as_str()))
}

/// The client's locale, which chooses the accents the fold removes.
fn locale(lua: &Lua) -> String {
    own_globals::call(lua, "GetLocale", ()).unwrap_or_default()
}

/// Run the pass on what [`settle`] names now and signal `event`, window or not.
fn apply(lua: &Lua, event: &'static str) {
    settle(lua);
    tick::verb(lua, |model| {
        view::refilter(model);
        model.raise(event, Vec::new());
    });
}

fn set_flag(lua: &Lua, show: Option<Value>, flag: fn(&mut Filters) -> &mut bool) {
    let on = crate::script::binding_abi::bool_or_default(show.as_ref(), true);
    current(lua);
    let was = session::with(lua, |filters: &mut Filters| {
        std::mem::replace(flag(filters), on)
    });
    if was != on {
        apply(lua, "TRADE_SKILL_UPDATE");
    }
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    g.set(
        "TradeSkillOnlyShowMakeable",
        lua.create_function(|lua, show: Option<Value>| {
            set_flag(lua, show, |filters| &mut filters.makeable);
            Ok(())
        })?,
    )?;
    g.set(
        "TradeSkillOnlyShowSkillUps",
        lua.create_function(|lua, show: Option<Value>| {
            set_flag(lua, show, |filters| &mut filters.skill_ups);
            Ok(())
        })?,
    )?;
    g.set(
        "SetTradeSkillItemLevelFilter",
        lua.create_function(|lua, (min, max): (Value, Value)| {
            let level = |value: Value| -> mlua::Result<i32> {
                // Rounded to nearest, a half to the even one (`FISTP`).
                is_number(lua, value)
                    .map(|n| n.round_ties_even() as i32)
                    .ok_or_else(|| mlua::Error::RuntimeError(LEVEL_USAGE.into()))
            };
            let (min, max) = (level(min)?, level(max)?);
            current(lua);
            let changed = session::with(lua, |filters: &mut Filters| {
                let changed = (filters.min_level, filters.max_level) != (min, max);
                (filters.min_level, filters.max_level) = (min, max);
                changed
            });
            if changed {
                apply(lua, "TRADE_SKILL_UPDATE");
            }
            Ok(())
        })?,
    )?;
    g.set(
        "GetTradeSkillItemLevelFilter",
        lua.create_function(|lua, ()| {
            let filters = current(lua);
            Ok((filters.min_level, filters.max_level))
        })?,
    )?;
    g.set(
        "SetTradeSkillItemNameFilter",
        lua.create_function(|lua, text: Option<Value>| {
            let text = text.and_then(|text| optional_string(lua, &text));
            let folded = item_search::fold(&text.unwrap_or_default(), &locale(lua));
            current(lua);
            let changed = session::with(lua, |filters: &mut Filters| {
                let changed = filters.name != folded;
                filters.name = folded;
                changed
            });
            // Text that folds to the filter it has matches the same recipes.
            if changed {
                apply(lua, "TRADE_SKILL_FILTER_UPDATE");
            }
            Ok(())
        })?,
    )?;
    g.set(
        "GetTradeSkillItemNameFilter",
        lua.create_function(|lua, ()| Ok(Some(current(lua).name).filter(|name| !name.is_empty())))?,
    )?;
    Ok(())
}
