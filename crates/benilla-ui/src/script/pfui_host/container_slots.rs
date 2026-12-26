//! ClassicAPI's `C_Container` getters over one bag slot or one bag: occupancy, durability, repair
//! cost, quest state, the free slots and the bag's family, the item cooldown by ID, the
//! hearthstone, and the server-placed store.
//!
//! Follows ClassicAPI's `container/HasItem.cpp`, `container/Durability.cpp`,
//! `container/RepairCost.cpp`, `container/QuestInfo.cpp`, `container/FreeSlots.cpp`,
//! `container/Bag.cpp`, `container/Cooldown.cpp`, `item/Cooldown.cpp`,
//! `container/Hearthstone.cpp` and `container/AutoStoreItem.cpp`.

use mlua::{Lua, MultiValue, Table, Value};

use crate::script::binding_abi::number_arg;
use crate::script::{pfui_host::attributes::ClickAction, ScriptCall};
use crate::script::{BagAutoStore, ContainerSlot, ItemCall, Model};

/// The vanilla hearthstone, and the use spell a server's copy of it shares (`Offsets.h`).
const HEARTHSTONE_ITEM: u32 = 6948;
const HEARTHSTONE_SPELL: u32 = 8690;

/// Item class Quest (`ITEM_CLASS_QUEST`).
const CLASS_QUEST: u32 = 12;

/// The two numbers a bag-slot getter takes, truncated, else `usage` raised.
fn bag_and_slot(
    lua: &Lua,
    bag: Value,
    slot: Value,
    usage: &'static str,
) -> mlua::Result<(i64, i64)> {
    let bag = number_arg(lua, bag, usage)?;
    let slot = number_arg(lua, slot, usage)?;
    Ok((i64::from(bag), i64::from(slot)))
}

/// `Item::Location::ResolveBag`: the occupied slot, through the bank gates.
fn slot_item(lua: &Lua, bag: i64, slot: i64) -> Option<ContainerSlot> {
    let slot = u32::try_from(slot).ok().filter(|slot| *slot > 0)?;
    let model = lua.app_data_ref::<Model>().expect("model");
    crate::script::held::bag_slot(lua, &model, bag, slot)
}

/// `Container::Bag::ViewFor`: a container's slot count and family; `None` for one that is not
/// there: the keyring, an empty bag slot, a bank container while no banker is open.
struct View {
    slots: u32,
    family: u32,
}

fn view(lua: &Lua, bag: i64) -> Option<View> {
    let model = lua.app_data_ref::<Model>().expect("model");
    let slots = match bag {
        0 => 16,
        -1 => {
            model.bank.as_ref()?;
            24
        }
        1..=10 => crate::script::held::bag(lua, &model, bag)?.num_slots,
        _ => return None,
    };
    if slots == 0 {
        return None;
    }
    // The bag's own family, its record peeked (0 while not cached), the derived one included.
    let family = match bag {
        1..=10 => {
            let inv_slot = if bag <= 4 { bag + 19 } else { bag + 59 };
            super::super::inv_slot(lua, &model, "player", inv_slot as usize)
                .map(|view| view.item_id)
                .filter(|id| *id != 0)
                .map_or(0, |id| super::bag_family(lua, id))
        }
        _ => 0,
    };
    Some(View { slots, family })
}

/// The 1-based slots of `bag` that hold nothing.
fn free_slots(lua: &Lua, bag: i64, view: &View) -> Vec<u32> {
    let model = lua.app_data_ref::<Model>().expect("model");
    (1..=view.slots)
        .filter(|&slot| crate::script::held::bag_slot(lua, &model, bag, slot).is_none())
        .collect()
}

/// `PostItem`'s `FindFreeGeneralSlot`: the first empty slot of bags 0-4 whose bag takes any item.
/// A worn bag counts only with its record cached and no family (`BitmaskForRecord`, so a vanilla
/// quiver or soul bag is not general); an uncached one is not trusted.
pub(in crate::script::pfui_host) fn free_general_slot(lua: &Lua) -> Option<(i64, u32)> {
    (0..=4).find_map(|bag| {
        if bag > 0 {
            let id = {
                let model = lua.app_data_ref::<Model>().expect("model");
                super::super::inv_slot(lua, &model, "player", (bag + 19) as usize)
                    .map(|view| view.item_id)
                    .filter(|id| *id != 0)
            }?;
            super::cached(lua, Some(id), false)?;
            if super::bag_family(lua, id) != 0 {
                return None;
            }
        }
        let view = view(lua, bag)?;
        free_slots(lua, bag, &view).first().map(|&slot| (bag, slot))
    })
}

/// `Item::Cooldown::PushCooldown`: the use effect's cooldown of item `id` by its record, on the
/// `GetTime` clock; three zeros for no item.
fn cooldown(lua: &Lua, id: Option<u32>) -> (f64, f64, i64) {
    let Some(id) = id else {
        return (0.0, 0.0, 0);
    };
    // The query asks a missing record inside the call.
    let _ = super::cached(lua, Some(id), true);
    let now = crate::script::clock::now(lua);
    let live = crate::script::cooldown_read::read_live(lua, crate::script::CooldownQuery::Item(id));
    crate::script::container::item_cooldown_triple(live.flatten(), now)
}

/// `FindHearthstone`: the first slot of bags 0-4 whose item is the hearthstone or uses its spell.
fn hearthstone(lua: &Lua) -> Option<(u32, u64)> {
    for bag in 0..=4 {
        let slots = view(lua, bag).map_or(0, |view| view.slots);
        for slot in 1..=slots {
            let Some(item) = slot_item(lua, bag, i64::from(slot)) else {
                continue;
            };
            let id = item.item_id;
            if id == 0 {
                continue;
            }
            let use_spell = super::cached(lua, Some(id), false).and_then(|record| record.use_spell);
            if id == HEARTHSTONE_ITEM || use_spell == Some(HEARTHSTONE_SPELL) {
                return Some((id, item.guid));
            }
        }
    }
    None
}

pub(super) fn install(lua: &Lua, container: &Table) -> mlua::Result<()> {
    container.set(
        "HasContainerItem",
        lua.create_function(|lua, (bag, slot): (Value, Value)| {
            let (bag, slot) = bag_and_slot(
                lua,
                bag,
                slot,
                "Usage: C_Container.HasContainerItem(bagIndex, slotIndex)",
            )?;
            Ok(slot_item(lua, bag, slot).is_some())
        })?,
    )?;
    // Current and max, nothing for an empty slot or an item with no durability.
    container.set(
        "GetContainerItemDurability",
        lua.create_function(|lua, (bag, slot): (Value, Value)| {
            let (bag, slot) = bag_and_slot(
                lua,
                bag,
                slot,
                "Usage: C_Container.GetContainerItemDurability(containerIndex, slotIndex)",
            )?;
            Ok(
                match slot_item(lua, bag, slot).and_then(|item| item.durability) {
                    Some((current, max)) if max > 0 => MultiValue::from_vec(vec![
                        Value::Integer(i64::from(current)),
                        Value::Integer(i64::from(max)),
                    ]),
                    _ => MultiValue::new(),
                },
            )
        })?,
    )?;
    // The merchant's charge for the item, 0 for an empty slot or nothing to repair.
    container.set(
        "GetContainerItemRepairCost",
        lua.create_function(|lua, (bag, slot): (Value, Value)| {
            let (bag, slot) = bag_and_slot(
                lua,
                bag,
                slot,
                "Usage: C_Container.GetContainerItemRepairCost(containerIndex, slotIndex)",
            )?;
            let Some(item) = slot_item(lua, bag, slot) else {
                return Ok(0);
            };
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(crate::script::merchant::item_repair_cost(
                lua, &model, item.guid,
            ))
        })?,
    )?;
    // Always a table: `isQuestItem` (class Quest), `questID` for an item that begins a quest,
    // absent otherwise, and `isActive`, that quest in the log. An uncached record is asked for.
    container.set(
        "GetContainerItemQuestInfo",
        lua.create_function(|lua, (bag, slot): (Value, Value)| {
            let (bag, slot) = bag_and_slot(
                lua,
                bag,
                slot,
                "Usage: C_Container.GetContainerItemQuestInfo(containerIndex, slotIndex)",
            )?;
            let id = slot_item(lua, bag, slot)
                .map(|item| item.item_id)
                .filter(|id| *id != 0);
            let record = id.and_then(|id| super::cached(lua, Some(id), true));
            let table = lua.create_table()?;
            table.set(
                "isQuestItem",
                record.as_ref().is_some_and(|r| r.class == CLASS_QUEST),
            )?;
            let start = record.as_ref().map_or(0, |r| r.start_quest);
            if start > 0 {
                table.set("questID", start)?;
                let on_quest: mlua::Function =
                    lua.globals().get::<Table>("C_QuestLog")?.get("IsOnQuest")?;
                table.set("isActive", on_quest.call::<bool>(start)?)?;
            } else {
                table.set("isActive", false)?;
            }
            Ok(table)
        })?,
    )?;
    // The count and the bag's family; only 0 for a container that is not there.
    container.set(
        "GetContainerNumFreeSlots",
        lua.create_function(|lua, bag: Value| {
            let bag = number_arg(
                lua,
                bag,
                "Usage: C_Container.GetContainerNumFreeSlots(bagID)",
            )?;
            let bag = i64::from(bag);
            Ok(match view(lua, bag) {
                Some(view) => MultiValue::from_vec(vec![
                    Value::Integer(free_slots(lua, bag, &view).len() as i64),
                    Value::Integer(i64::from(view.family)),
                ]),
                None => MultiValue::from_vec(vec![Value::Integer(0)]),
            })
        })?,
    )?;
    // The empty slots in ascending order; nothing for a container that is not there.
    container.set(
        "GetContainerFreeSlots",
        lua.create_function(|lua, bag: Value| {
            let bag = number_arg(lua, bag, "Usage: C_Container.GetContainerFreeSlots(bagID)")?;
            let bag = i64::from(bag);
            Ok(match view(lua, bag) {
                Some(view) => MultiValue::from_vec(vec![Value::Table(
                    lua.create_sequence_from(free_slots(lua, bag, &view))?,
                )]),
                None => MultiValue::new(),
            })
        })?,
    )?;
    // The free slots of the backpack and the equipped bags of family 0.
    container.set(
        "CalculateTotalNumberOfFreeBagSlots",
        lua.create_function(|lua, ()| {
            let mut total = 0;
            for bag in 0..=4 {
                if let Some(view) = view(lua, bag).filter(|view| view.family == 0) {
                    total += free_slots(lua, bag, &view).len();
                }
            }
            Ok(total as i64)
        })?,
    )?;
    // By ID only: a number, a numeric string, an `item:` string or a link; the global takes any
    // `ItemInfo` (`item/Cooldown.cpp`).
    container.set(
        "GetItemCooldown",
        lua.create_function(|lua, item: Value| Ok(cooldown(lua, super::id(lua, item)?)))?,
    )?;
    lua.globals().set(
        "GetItemCooldown",
        lua.create_function(|lua, item: Value| {
            Ok(cooldown(lua, super::id_for_arg(lua, item, true)?))
        })?,
    )?;
    // The first hearthstone in bags 0-4 (6948, or any item that uses its spell): its ID, nothing
    // for none.
    container.set(
        "PlayerHasHearthstone",
        lua.create_function(|lua, ()| Ok(hearthstone(lua).map(|(id, _)| id)))?,
    )?;
    // Uses it as a bag click with no target would; false when there is none.
    container.set(
        "UseHearthstone",
        lua.create_function(|lua, ()| {
            let Some((_, guid)) = hearthstone(lua).filter(|(_, guid)| *guid != 0) else {
                return Ok(false);
            };
            crate::script::calls::submit(
                lua,
                ScriptCall::PfuiClick(ClickAction::Item { guid, target: None }),
            )?;
            Ok(true)
        })?,
    )?;
    // The server places the item, merging it into partial stacks first: `dstBag` 0 (the default)
    // is anywhere in the inventory, 1-4 prefers that bag, -1 sends it to the bank; a bank item
    // goes back to the inventory with `dstBag` 0. True once the request is away.
    container.set(
        "AutoStoreItem",
        lua.create_function(|lua, (bag, slot, dst): (Value, Value, Value)| {
            let (bag, slot) = bag_and_slot(
                lua,
                bag,
                slot,
                "Usage: C_Container.AutoStoreItem(srcBag, srcSlot [, dstBag])",
            )?;
            let dst = crate::script::binding_abi::is_number(lua, dst)
                .map_or(0, |n| i64::from(crate::script::binding_abi::ftol(n)));
            if slot_item(lua, bag, slot).is_none() {
                return Ok(false);
            }
            let src_is_bank = bag == -1 || (5..=10).contains(&bag);
            let to_bank = if src_is_bank {
                if dst != 0 {
                    return Ok(false);
                }
                true
            } else if dst == -1 {
                true
            } else if !(0..=4).contains(&dst) {
                return Ok(false);
            } else {
                false
            };
            let slot = slot as u32;
            crate::script::item_calls::submit(
                lua,
                if to_bank {
                    ItemCall::BankStore { bag, slot }
                } else {
                    ItemCall::AutoStore(BagAutoStore {
                        src_bag: bag,
                        src_slot: slot,
                        dst_bag: dst,
                        count: None,
                    })
                },
            )?;
            Ok(true)
        })?,
    )?;
    Ok(())
}
