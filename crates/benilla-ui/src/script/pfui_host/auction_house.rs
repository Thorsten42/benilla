//! The auction house's additions: `CanCancelAuction`, and the engine half of
//! `C_AuctionHouse.PostItem` (`engine_tail.lua` runs its split → post state machine): whether an
//! auctioneer is open, and one stack posted through the stock `StartAuction`.
//!
//! Follows ClassicAPI's `auctionhouse/Cancel.cpp` and `auctionhouse/PostItem.cpp`.

use mlua::{Lua, MultiValue, Value};

use crate::script::cursor::CursorItem;
use crate::script::{binding_abi, AuctioneerQuery, Model};

/// The stock `StartAuction`, kept at install so a post runs the engine's binding as the DLL calls
/// `Script_StartAuction` directly, whatever an addon hooks over the global.
const START_AUCTION: &str = "benilla.pfui.start_auction";

/// Whether an auctioneer session is open; no host lent reads none.
pub fn auctioneer_open(lua: &Lua) -> bool {
    crate::script::live::ask(lua, &AuctioneerQuery).unwrap_or(false)
}

/// `PostItem`'s post of the stack at `(bag, slot)`: the sell slot names its item, then the stock
/// `StartAuction(bid, buyout, runTime)` runs every check of its own and sends, and clears the
/// slot. Returns false when the slot holds nothing.
pub fn post_stack(
    lua: &Lua,
    (bag, slot): (i64, u32),
    bid: i64,
    buyout: i64,
    run_time: i64,
) -> mlua::Result<bool> {
    let found = {
        let model = lua.app_data_ref::<Model>().expect("model");
        crate::script::held::bag_slot(lua, &model, bag, slot)
            .filter(|s| s.item_id != 0 && s.guid != 0)
            .map(|s| (s.guid, s.item_id, s.item_class))
    };
    let Some((guid, item_id, item_class)) = found else {
        return Ok(false);
    };
    crate::script::tick::verb(lua, |model| {
        // Deviation: the DLL writes the sell slot's guid over whatever it held and leaves that
        // item's lock standing; the layer lifts the earlier item's lock first, silently, as the
        // slot's own clear does.
        if let Some(old) = model.auction_sell_item.take() {
            crate::script::cursor::unlock_item(model, old.guid);
        }
        model.auction_sell_item = Some(CursorItem {
            guid,
            bag,
            slot,
            item_id,
            item_class,
            texture: None,
            link: None,
            count: None,
            quality: None,
            equip_slots: Vec::new(),
            bar_placeable: false,
            consumable: false,
        });
    });
    let start: mlua::Function = lua.named_registry_value(START_AUCTION)?;
    start.call::<()>((bid, buyout, run_time))?;
    Ok(true)
}

/// `PostItem`'s `ReadSlot`: the item at `(bag, slot)` as its id, stack and guid; `None` empty.
pub fn slot_item(lua: &Lua, bag: i64, slot: i64) -> Option<(u32, u32, u64)> {
    let slot = u32::try_from(slot).ok().filter(|slot| *slot > 0)?;
    let model = lua.app_data_ref::<Model>().expect("model");
    crate::script::held::bag_slot(lua, &model, bag, slot)
        .filter(|s| s.item_id != 0)
        .map(|s| (s.item_id, s.count, s.guid))
}

/// `PostItem`'s free general-purpose bag slot for a split, as `(bag, slot)`.
pub fn free_general_slot(lua: &Lua) -> Option<(i64, u32)> {
    super::items::free_general_slot(lua)
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    if let Ok(start) = lua.globals().get::<mlua::Function>("StartAuction") {
        lua.set_named_registry_value(START_AUCTION, start)?;
    }
    // CanCancelAuction(index): nothing with no auctioneer, else 1 for an owner row that exists
    // (the stock `CancelAuction`'s gates; 1.12's owner records carry no sold flag).
    lua.globals().set(
        "CanCancelAuction",
        lua.create_function(|lua, index: Value| {
            let index = binding_abi::index_arg32(lua, index, "Usage: CanCancelAuction(index)")?;
            if !auctioneer_open(lua) {
                return Ok(MultiValue::new());
            }
            // The decrement is unsigned, so 0 and a negative miss.
            let row = index
                .checked_sub(1)
                .and_then(|n| crate::script::auction_live::owner_row(lua, n as usize + 1));
            Ok(MultiValue::from_vec(vec![if row.is_some() {
                Value::Integer(1)
            } else {
                Value::Nil
            }]))
        })?,
    )?;
    Ok(())
}
