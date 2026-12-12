//! The item ID companions (`GetMerchantItemID` and its kin) read the row's own item ID, found where
//! the stock link getter of the same row finds it, so a row whose item template is still in
//! flight answers its ID. A row that holds no item answers nothing: a header, an empty, taken or
//! coin slot, a recipe that makes nothing, a missing reagent, an index out of range.
//!
//! Follows ClassicAPI's `item/scrape/LootRollID.cpp`, `item/scrape/LootSlotID.cpp`,
//! `item/scrape/MerchantID.cpp`, `item/scrape/QuestItemID.cpp`, `item/scrape/QuestLogID.cpp`,
//! `item/scrape/TradeSkillID.cpp`, `item/scrape/TradeSkillReagentID.cpp`,
//! `item/scrape/CraftReagentID.cpp`, `item/scrape/AuctionID.cpp`, `item/scrape/TradePlayerID.cpp`,
//! `item/scrape/TradeTargetID.cpp`.

use mlua::{Lua, Value};

use crate::script::Model;

/// An argument the companion already checked and truncated, as a whole number.
fn whole(v: &Value) -> Option<i64> {
    match v {
        Value::Integer(i) => Some(*i),
        Value::Number(n) => Some(*n as i64),
        _ => None,
    }
}

/// A 1-based row argument; 0 and below name no row.
fn index(v: &Value) -> Option<usize> {
    whole(v).and_then(|n| usize::try_from(n).ok())
}

fn text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.to_string_lossy()),
        _ => None,
    }
}

/// The item ID of the row that the stock link getter `getter` reads for `(a, b)`, `None` for a
/// row with no item. The arguments are the companion's, checked and truncated in Lua.
pub fn row_item_id(lua: &Lua, getter: &str, a: Value, b: Value) -> mlua::Result<Option<u32>> {
    let id = match getter {
        "GetLootRollItemLink" => whole(&a)
            .and_then(|n| u32::try_from(n).ok())
            .and_then(|roll_id| crate::script::loot_roll::entry(lua, roll_id))
            .map(|r| r.item_id),
        // The coin row holds no item; the DLL's slot count steps past the money cell.
        "GetLootSlotLink" => index(&a).and_then(|slot| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            crate::script::loot::slot_now(lua, &model, slot)
                .flatten()
                .filter(|row| !row.is_coin)
                .map(|row| row.item_id)
        }),
        "GetMerchantItemLink" => index(&a).and_then(|i| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            crate::script::merchant::row(lua, &model, i.checked_sub(1)?).map(|row| row.item_id)
        }),
        // The engine's offer resolver (`0x501920`), which takes "required" as well.
        "GetQuestItemLink" => text(&a).zip(index(&b)).and_then(|(kind, i)| {
            let state = crate::script::quest::state(lua)?;
            let list = crate::script::quest::item_vec(&state, &kind)?;
            list.get(i.checked_sub(1)?).map(|item| item.item_id)
        }),
        "GetQuestLogItemLink" => text(&a).zip(index(&b)).and_then(|(kind, i)| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            crate::script::quest_log::selected_quest_item(&model, &kind, i).map(|item| item.item_id)
        }),
        // Deviation: the DLL reads the recipe spell's `EffectItemType[0]` whatever its effect; the
        // row carries that item only for a `CREATE_ITEM` effect, so another effect's item reads nil.
        "GetTradeSkillItemLink" => index(&a).and_then(|i| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            crate::script::tradeskill::view::recipe_at(&model, i).map(|r| r.product_item)
        }),
        // The reagents in order, empty slots left out, as the DLL counts the non-empty ones.
        "GetTradeSkillReagentItemLink" => index(&a).zip(index(&b)).and_then(|(i, n)| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let recipe = crate::script::tradeskill::view::recipe_at(&model, i)?;
            recipe.reagents.get(n.checked_sub(1)?).map(|re| re.item)
        }),
        "GetCraftReagentItemLink" => index(&a).zip(index(&b)).and_then(|(i, n)| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let recipe = crate::script::craft::recipe(&model, i)?;
            recipe.reagents.get(n.checked_sub(1)?).map(|re| re.item)
        }),
        "GetAuctionItemLink" => text(&a)
            .zip(index(&b))
            .and_then(|(kind, i)| crate::script::auction_live::row_at(lua, &kind, i))
            .map(|row| row.item_id),
        "GetTradePlayerItemLink" | "GetTradeTargetItemLink" => index(&a).and_then(|i| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let player = getter == "GetTradePlayerItemLink";
            crate::script::trade::slot_now(lua, &model, i, player).map(|slot| slot.item_id)
        }),
        _ => return Err(mlua::Error::runtime(format!("no item ID row for {getter}"))),
    };
    Ok(id.filter(|&id| id != 0))
}
