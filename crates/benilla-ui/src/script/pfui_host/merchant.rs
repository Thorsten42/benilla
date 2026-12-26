//! Merchant queries and paced junk sales read the open vendor live (the window's head and its
//! buy-back rows, as the stock getters do) and reuse the sell queue.
//!
//! Follows ClassicAPI's `merchant/Frame.cpp`.

use crate::script::Model;
use mlua::Lua;

fn junk(lua: &Lua) -> Vec<(i64, u32, u64)> {
    let model = lua.app_data_ref::<Model>().expect("model");
    if !crate::script::merchant::head(lua, &model).open {
        return vec![];
    }
    let mut result: Vec<_> = super::items::carried_objects(lua)
        .into_iter()
        .filter_map(|((bag, slot), item)| {
            if !(0..=4).contains(&bag) {
                return None;
            }
            let state = crate::script::held::bag_slot(lua, &model, bag, slot)?;
            // The slot's quality as the bag reads it live; the VM's template copy only where the
            // slot carries none (the copy is seated on demand, so a grey item may have none).
            let quality = state
                .quality
                .or_else(|| model.item_templates.get(&item.item_id).map(|t| t.quality))?;
            // No lock test: the DLL counts and sells a locked grey item too (the server refuses
            // the sale).
            (item.guid != 0 && quality == 0).then_some((bag, slot, item.guid))
        })
        .collect();
    result.sort_unstable_by_key(|&(bag, slot, _)| (bag, slot));
    result
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let api = lua.create_table()?;
    api.set(
        "GetBuybackItemID",
        lua.create_function(|lua, index: mlua::Value| {
            let Some(index) = lua.coerce_number(index)? else {
                return Err(mlua::Error::runtime(
                    "Usage: C_MerchantFrame.GetBuybackItemID(slot)",
                ));
            };
            let index = index as i64;
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(usize::try_from(index)
                .ok()
                .and_then(|index| index.checked_sub(1))
                .filter(|index| *index < 12)
                .and_then(|index| crate::script::merchant::buyback_row(lua, &model, index))
                .map(|item| item.item_id)
                .filter(|id| *id != 0))
        })?,
    )?;
    // GetBuybackItemLink(slot): the buy-back object's link; no vendor test, as the DLL's.
    lua.globals().set(
        "GetBuybackItemLink",
        lua.create_function(|lua, index: mlua::Value| {
            let Some(index) = lua.coerce_number(index)? else {
                return Err(mlua::Error::runtime("Usage: GetBuybackItemLink(slot)"));
            };
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(usize::try_from(index as i64)
                .ok()
                .and_then(|index| index.checked_sub(1))
                .and_then(|index| crate::script::merchant::buyback_row(lua, &model, index))
                .and_then(|item| item.link))
        })?,
    )?;
    // C_MerchantFrame.GetItemInfo(slot): the vendor row as retail's `MerchantItemInfo`, from what
    // 1.12 holds; nothing with no vendor, out of range or on an empty row.
    api.set(
        "GetItemInfo",
        lua.create_function(|lua, index: mlua::Value| {
            let Some(index) = lua.coerce_number(index)? else {
                return Err(mlua::Error::runtime(
                    "Usage: C_MerchantFrame.GetItemInfo(slot)",
                ));
            };
            let item = {
                let model = lua.app_data_ref::<Model>().expect("model");
                let head = crate::script::merchant::head(lua, &model);
                usize::try_from(index as i64)
                    .ok()
                    .and_then(|index| index.checked_sub(1))
                    .filter(|index| head.open && *index < head.items)
                    .and_then(|index| crate::script::merchant::row(lua, &model, index))
                    .filter(|item| item.item_id != 0)
            };
            let Some(item) = item else {
                return Ok(None);
            };
            // The name, icon and usability as `GetMerchantItemInfo` (`0x4fb150`) gives them: the
            // icon comes with the vendor's list, the name with the item's record, which it asks
            // for (`MERCHANT_UPDATE` follows), and an item counts as usable until its record says
            // otherwise.
            if item.name.is_none() {
                crate::script::calls::ask(
                    lua,
                    crate::script::RecordAsk::Item {
                        entry: item.item_id,
                        owner: 0,
                        callback: crate::script::ItemCallback::Merchant,
                    },
                )?;
            }
            let (usable, begins_quest) = {
                use crate::script::item_stats::item_usable_by_id;
                let model = lua.app_data_ref::<Model>().expect("model");
                let record = model.item_templates.get(&item.item_id);
                (
                    item_usable_by_id(lua, &model, item.item_id),
                    record.is_some_and(|record| record.start_quest != 0),
                )
            };
            let info = lua.create_table()?;
            info.set("name", item.name)?;
            info.set(
                "texture",
                item.texture
                    .as_deref()
                    .unwrap_or(crate::script::item_stats::MISSING_ITEM_ICON),
            )?;
            info.set("isUsable", usable)?;
            info.set("isQuestStartItem", begins_quest)?;
            info.set("itemID", item.item_id)?;
            info.set("price", item.price)?;
            info.set("stackCount", item.quantity)?;
            info.set("numAvailable", item.num_available)?;
            info.set("isPurchasable", true)?;
            info.set("isThrottled", false)?;
            info.set("hasExtendedCost", false)?;
            Ok(Some(info))
        })?,
    )?;
    // 1.12 has no refunds, and no client gate on selling junk.
    api.set(
        "IsMerchantItemRefundable",
        lua.create_function(|_, _: mlua::MultiValue| Ok(false))?,
    )?;
    api.set(
        "IsSellAllJunkEnabled",
        lua.create_function(|_, ()| Ok(true))?,
    )?;
    api.set(
        "GetNumJunkItems",
        lua.create_function(|lua, ()| Ok(junk(lua).len()))?,
    )?;
    let bridge = lua.create_table()?;
    bridge.set(
        "snapshot",
        lua.create_function(|lua, ()| {
            let result = lua.create_table()?;
            for (_, _, guid) in junk(lua) {
                result.push(format!("0x{guid:016X}"))?;
            }
            Ok(result)
        })?,
    )?;
    bridge.set(
        "context",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model");
            // The vendor as the client holds it now: the window's head and the `npc` global.
            if !crate::script::merchant::head(lua, &model).open {
                return Ok(None);
            }
            let npc = crate::script::unit::token_guid(lua, &model.unit_guids, "npc")?;
            Ok(Some(format!("0x{:016X}", npc.unwrap_or(0))))
        })?,
    )?;
    bridge.set(
        "sell",
        lua.create_function(|lua, guid: String| {
            let id = guid
                .strip_prefix("0x")
                .and_then(|hex| u64::from_str_radix(hex, 16).ok());
            let item = junk(lua).into_iter().find(|(_, _, guid)| Some(*guid) == id);
            if let Some((_, _, item_guid)) = item {
                // `CMSG_SELL_ITEM` for the whole stack, as a vendor sale of a held item sends it.
                crate::script::calls::submit(
                    lua,
                    crate::script::ScriptCall::Merchant(crate::script::MerchantCall::Sell {
                        item_guid,
                        count: 0,
                    }),
                )?;
            }
            Ok(item.is_some())
        })?,
    )?;
    lua.globals().set("C_MerchantFrame", api)?;
    lua.set_named_registry_value("benilla.pfui.merchant_bridge", bridge)
}
