//! The 3.x recipe getters of the trade-skill and trainer windows: `GetTradeSkillRecipeLink` (the
//! row's recipe spell as an `enchant:` link), `GetTradeSkillDescription` (its expanded
//! description) and `GetTrainerServiceItemLink` (the item a profession trainer's recipe makes).
//!
//! Follows ClassicAPI's `tradeskill/Recipe.cpp` and `trainer/Service.cpp`.

use mlua::{Lua, MultiValue, Value};

use super::spell_state::TrainerProductQuery;
use crate::script::binding_abi::number_arg;
use crate::script::Model;

/// `TRAINER_TYPE_TRADESKILLS`, the only trainer whose rows link a product.
const TRAINER_TYPE_TRADESKILLS: u32 = 2;

/// The recipe spell and its name in 1-based row `index`, read as every trade-skill row getter
/// reads it (truncated, compared unsigned); `None` on a header or out of range, and with the
/// window's skill line name.
fn row_recipe(lua: &Lua, index: i32) -> Option<(u32, String, String)> {
    let model = lua.app_data_ref::<Model>().expect("model");
    let recipe = crate::script::tradeskill::recipe_at(&model, index as u32 as usize)?;
    let line = model.trade_skill.as_ref()?.line_name.clone();
    Some((recipe.spell_id, recipe.name.clone(), line))
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    // GetTradeSkillRecipeLink(index): `|cffffd000|Henchant:<id>|h[<skill line>: <name>]|h|r`, 3.3.5's
    // literal; nothing on a header. The window lists only `SPELL_ATTR_TRADESPELL` spells, and only
    // those of its own line, so the line SkillLineAbility names for the player's race and class
    // is the window's.
    g.set(
        "GetTradeSkillRecipeLink",
        lua.create_function(|lua, index: Value| {
            let index = number_arg(lua, index, "Usage: GetTradeSkillRecipeLink(index)")?;
            let Some((spell, name, line)) = row_recipe(lua, index) else {
                return Ok(MultiValue::new());
            };
            let link = if line.is_empty() {
                format!("|cffffd000|Henchant:{spell}|h[{name}]|h|r")
            } else {
                format!("|cffffd000|Henchant:{spell}|h[{line}: {name}]|h|r")
            };
            Ok(MultiValue::from_vec(vec![Value::String(
                lua.create_string(&link)?,
            )]))
        })?,
    )?;
    // GetTradeSkillDescription(index): the recipe's description with its tokens filled in, nil on
    // a header or for a recipe with none.
    g.set(
        "GetTradeSkillDescription",
        lua.create_function(|lua, index: Value| {
            let index = number_arg(lua, index, "Usage: GetTradeSkillDescription(index)")?;
            Ok(row_recipe(lua, index)
                .and_then(|(spell, _, _)| super::spell_description::spell_description(lua, spell)))
        })?,
    )?;
    // GetTrainerServiceItemLink(index): at a profession trainer, the plain link of the item the
    // row's taught recipe makes, while that item is cached; else nil.
    g.set(
        "GetTrainerServiceItemLink",
        lua.create_function(|lua, index: Value| {
            let index = number_arg(lua, index, "Usage: GetTrainerServiceItemLink(index)")?;
            let wire = {
                let model = lua.app_data_ref::<Model>().expect("model");
                model
                    .trainer
                    .as_ref()
                    .filter(|t| t.trainer_type == TRAINER_TYPE_TRADESKILLS)
                    .and_then(|_| {
                        crate::script::trainer::service(&model, index as u32 as usize)
                            .map(|s| s.spell_id)
                    })
            };
            let item = wire
                .and_then(|wire| crate::script::live::ask(lua, &TrainerProductQuery(wire)))
                .flatten();
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(item.and_then(|item| {
                model
                    .item_templates
                    .get(&item)
                    .map(|t| crate::script::item_stats::item_link(item, &t.name, t.quality))
            }))
        })?,
    )?;
    Ok(())
}
