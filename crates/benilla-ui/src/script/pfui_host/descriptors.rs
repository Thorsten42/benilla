//! Small extension queries over action and equipment snapshots.
//!
//! Follows ClassicAPI's `item/Durability.cpp`, `mail/InboxItemLink.cpp`, `mail/SendMailItemLink.cpp`,
//! `item/scrape/AuctionSellID.cpp`.

use crate::script::binding_abi::{number_arg, string_arg};
use crate::script::{action, Model};
use mlua::{Lua, MultiValue, Value};

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let globals = lua.globals();
    globals.set(
        "GetActionInfo",
        lua.create_function(|lua, slot: Value| {
            let slot = number_arg(lua, slot, "Usage: GetActionInfo(slot)")?;
            let model = lua.app_data_ref::<Model>().expect("model");
            let action = u32::try_from(slot)
                .ok()
                .filter(|slot| (1..=super::action_find::LAST_SLOT).contains(slot))
                .and_then(|slot| model.actions.get(&slot));
            let Some(action) = action.filter(|action| action.action != 0) else {
                return Ok(MultiValue::new());
            };
            let (kind, id, subtype) = match action.kind & 0xf0 {
                action::ACTION_KIND_SPELL => ("spell", Some(action.action), Some("spell")),
                action::ACTION_KIND_ITEM => ("item", Some(action.action), None),
                // `MacroSlotForID`: the macro's 1-based index, not the id its word holds; a button
                // whose macro is gone answers nothing.
                action::ACTION_KIND_MACRO => {
                    let index = action::macro_slot_id(action.kind, action.action)
                        .filter(|&id| model.macros.by_id(id).is_some())
                        .and_then(|id| model.macros.index_of_id(id));
                    let Some(index) = index else {
                        return Ok(MultiValue::new());
                    };
                    ("macro", Some(index as u32), None)
                }
                _ => return Ok(MultiValue::new()),
            };
            let mut values = vec![Value::String(lua.create_string(kind)?)];
            values.push(id.map_or(Value::Nil, |id| Value::Integer(i64::from(id))));
            if let Some(subtype) = subtype {
                values.push(Value::String(lua.create_string(subtype)?));
            }
            Ok(MultiValue::from_vec(values))
        })?,
    )?;
    globals.set(
        "GetInventoryItemID",
        lua.create_function(|lua, (token, slot): (Value, Value)| {
            const USAGE: &str = "Usage: GetInventoryItemID(unit, slot)";
            let token = string_arg(lua, token, USAGE)?;
            let slot = number_arg(lua, slot, USAGE)?;
            let model = lua.app_data_ref::<Model>().expect("model");
            let player = crate::script::unit::guid_of(lua, &model, "player")?;
            let resolved = crate::script::unit::guid_of(lua, &model, &token)
                .ok()
                .flatten();
            let token = if player.is_some() && resolved == player {
                "player"
            } else {
                &token
            };
            Ok(usize::try_from(slot)
                .ok()
                .filter(|slot| *slot >= 1)
                .and_then(|slot| super::inv_slot(lua, &model, token, slot))
                .map(|slot| slot.item_id)
                .filter(|id| *id != 0))
        })?,
    )?;
    globals.set(
        "GetInventoryItemDurability",
        lua.create_function(|lua, slot: Value| {
            let slot = number_arg(lua, slot, "Usage: GetInventoryItemDurability(invSlot)")?;
            let model = lua.app_data_ref::<Model>().expect("model");
            let durability = (1..=19)
                .contains(&slot)
                .then(|| crate::script::worn::worn_slot(lua, &model, slot as usize))
                .flatten()
                .and_then(|slot| slot.durability)
                .filter(|(_, max)| *max > 0);
            Ok(match durability {
                Some((current, max)) => MultiValue::from_vec(vec![
                    Value::Integer(i64::from(current)),
                    Value::Integer(i64::from(max)),
                ]),
                None => MultiValue::new(),
            })
        })?,
    )?;
    // The stock repair feed's cost for a worn slot, the tooltip's third value; 0 with nothing
    // to repair or outside the nineteen equipment slots.
    globals.set(
        "GetInventoryItemRepairCost",
        lua.create_function(|lua, slot: Value| {
            let slot = number_arg(lua, slot, "Usage: GetInventoryItemRepairCost(invSlot)")?;
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(if (1..=19).contains(&slot) {
                model.inv_repair_cost(lua, slot as usize)
            } else {
                0
            })
        })?,
    )?;
    // The inbox row's item as the basic entry link the stock builder writes, with its entry;
    // nothing for no row, no item or an attachment other than 1.
    globals.set(
        "GetInboxItemLink",
        lua.create_function(|lua, (index, attachment): (Value, Value)| {
            let index = number_arg(
                lua,
                index,
                "Usage: GetInboxItemLink(messageIndex[, attachmentIndex])",
            )?;
            if !attachment_is_first(lua, attachment)? {
                return Ok(MultiValue::new());
            }
            let model = lua.app_data_ref::<Model>().expect("model");
            let row = usize::try_from(index)
                .ok()
                .and_then(|index| crate::script::mail::row_now(lua, &model, index))
                .filter(|row| row.item_id != 0);
            let Some((row, name)) = row
                .as_ref()
                .and_then(|row| Some((row, row.item_name.as_deref()?)))
            else {
                return Ok(MultiValue::new());
            };
            let link = crate::script::item_stats::item_link(
                row.item_id,
                name,
                row.item_quality.unwrap_or(1),
            );
            Ok(MultiValue::from_vec(vec![
                Value::String(lua.create_string(link)?),
                Value::Integer(i64::from(row.item_id)),
            ]))
        })?,
    )?;
    globals.set(
        "GetInboxItemID",
        // A number truncated toward zero, else `Usage: GetInboxItemID(mailID)` (`InboxID.cpp`).
        lua.create_function(|lua, index: Value| {
            let index =
                crate::script::binding_abi::index_arg(lua, index, "Usage: GetInboxItemID(mailID)")?;
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(crate::script::mail::row_now(lua, &model, index)
                .map(|row| row.item_id)
                .filter(|id| *id != 0))
        })?,
    )?;
    // The item in the Auctions tab's sell slot; nil when the slot is empty.
    globals.set(
        "GetAuctionSellItemID",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(model
                .auction_sell_item
                .as_ref()
                .map(|item| item.item_id)
                .filter(|id| *id != 0))
        })?,
    )?;
    // The attached item is still the carried instance, so its own link is returned; nothing for
    // no item or an attachment other than 1.
    globals.set(
        "GetSendMailItemLink",
        lua.create_function(|lua, attachment: Value| {
            if !attachment_is_first(lua, attachment)? {
                return Ok(MultiValue::new());
            }
            let model = lua.app_data_ref::<Model>().expect("model");
            let Some((link, id)) = model
                .mail_send_item
                .as_ref()
                .and_then(|item| Some((item.link.clone()?, item.item_id)))
            else {
                return Ok(MultiValue::new());
            };
            Ok(MultiValue::from_vec(vec![
                Value::String(lua.create_string(link)?),
                Value::Integer(i64::from(id)),
            ]))
        })?,
    )?;
    Ok(())
}

/// The mail calls' optional attachment index: read only when it is a number (a numeric string
/// too), and then only 1 names the one attachment 1.12 has.
fn attachment_is_first(lua: &Lua, attachment: Value) -> mlua::Result<bool> {
    let number = match &attachment {
        Value::Integer(_) | Value::Number(_) | Value::String(_) => lua.coerce_number(attachment)?,
        _ => None,
    };
    Ok(number.is_none_or(|n| crate::script::binding_abi::ftol(n) == 1))
}
