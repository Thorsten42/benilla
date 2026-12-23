//! `C_NewItems`: one set of item GUIDs that lives as long as the process (no login, logout,
//! character switch or reload clears it, and an item leaving the bags stays in it), fed only by
//! the item-push packet. A push names a place, not an item, and arrives before its item's object
//! update, so each waits as a pending push until a bag change resolves it: the item now in the
//! pushed slot with the pushed item ID, or, for a push onto existing stacks, the stack of that
//! item in that bag whose count went up. `BAG_NEW_ITEMS_UPDATED` fires on every add, an item
//! already new included, while the set holds fewer than 50; never on a removal.
//!
//! Follows ClassicAPI's `item/NewItems.cpp`.

use super::Extras;
use crate::script::EQUIPMENT_BAG;
use mlua::{Lua, Value};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

/// 3.80.2's push handler adds only while the set holds fewer than this many entries; items that
/// are gone still count (`kMaxNew`).
const MAX_NEW: usize = 50;

/// The push's slot when the items went onto existing stacks.
const STACKED_SLOT: u32 = u32::MAX;

/// The push's bag byte for the player's own inventory list.
const PLAYER_LIST: u8 = 255;

/// One push waiting for its item.
#[derive(Clone, Debug)]
struct Pending {
    /// The character the push was for.
    player: u64,
    bag: u8,
    slot: u32,
    item_id: u32,
    /// A stacked push: the bag's stacks of the item as the push arrived, `(guid, count)`.
    stacks: Vec<(u64, u32)>,
}

#[derive(Default)]
struct Store {
    new: HashSet<u64>,
    pending: Vec<Pending>,
}

/// The process's set and pending pushes, handed to every interface the session builds.
#[derive(Clone, Default)]
pub struct NewItemsMemory(Arc<Mutex<Store>>);

impl NewItemsMemory {
    fn with<R>(&self, f: impl FnOnce(&mut Store) -> R) -> R {
        f(&mut self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()))
    }
}

/// Seat the session's store in a VM before its addons load.
pub fn retain(lua: &Lua, memory: NewItemsMemory) {
    lua.set_app_data(memory);
}

fn memory(lua: &Lua) -> Option<NewItemsMemory> {
    lua.app_data_ref::<NewItemsMemory>().map(|m| m.clone())
}

/// `Add`: the GUID joins the set while it holds fewer than 50, and the event fires.
fn add(lua: &Lua, memory: &NewItemsMemory, guid: u64) {
    if guid == 0
        || !memory.with(|store| {
            store.new.len() < MAX_NEW && {
                store.new.insert(guid);
                true
            }
        })
    {
        return;
    }
    crate::script::pfui_host::fire_pfui_event(lua, "BAG_NEW_ITEMS_UPDATED", vec![]);
}

/// The Lua bag and 1-based slot a packet's bag byte and 0-based slot name: the player's own list
/// (equipment, backpack, bank, keyring) or a container in a bag or bank-bag slot.
fn lua_place(bag: u8, slot: u32) -> Option<(i64, u32)> {
    let slot1 = slot.checked_add(1)?;
    match bag {
        PLAYER_LIST => match slot {
            0..=18 => Some((EQUIPMENT_BAG, slot1)),
            23..=38 => Some((0, slot - 22)),
            39..=62 => Some((-1, slot - 38)),
            81..=112 => Some((-2, slot - 80)),
            _ => None,
        },
        19..=22 => Some((i64::from(bag) - 18, slot1)),
        63..=68 => Some((i64::from(bag) - 58, slot1)),
        _ => None,
    }
}

/// Whether the snapshot's bag `bag` is part of the inventory a packet's bag byte names.
fn in_inventory(packet_bag: u8, bag: i64) -> bool {
    match packet_bag {
        PLAYER_LIST => [EQUIPMENT_BAG, 0, -1, -2].contains(&bag),
        19..=22 => bag == i64::from(packet_bag) - 18,
        63..=68 => bag == i64::from(packet_bag) - 58,
        _ => false,
    }
}

/// `SMSG_ITEM_PUSH_RESULT` (`OnPacket`): a push to the active player waits as a pending push; a
/// stacked one first takes the bag's stacks of the item, and none drops it. A later push to the
/// same place replaces one still waiting.
pub fn push(lua: &Lua, player: u64, bag: u8, slot: u32, item_id: u32) {
    let Some(memory) = memory(lua) else {
        return;
    };
    // A group member's loot, sent to the whole group.
    if player == 0 || player != crate::script::pfui_host::units::player_guid(lua) {
        return;
    }
    let mut pending = Pending {
        player,
        bag,
        slot,
        item_id,
        stacks: Vec::new(),
    };
    if slot == STACKED_SLOT {
        let Some(extras) = lua.app_data_ref::<Extras>() else {
            return;
        };
        pending.stacks = extras
            .instances
            .iter()
            .filter(|((at, _), item)| in_inventory(bag, *at) && item.item_id == item_id)
            .map(|(_, item)| (item.guid, item.count))
            .collect();
        if pending.stacks.is_empty() {
            return;
        }
    }
    memory.with(|store| {
        match store.pending.iter_mut().find(|q| {
            (q.player, q.bag, q.slot, q.item_id)
                == (pending.player, pending.bag, pending.slot, pending.item_id)
        }) {
            Some(waiting) => *waiting = pending,
            None => store.pending.push(pending),
        }
    });
}

/// `ResolvePending`, after the frame's `BAG_UPDATE_DELAYED`: a push for another character is
/// dropped; a push to a slot resolves once an item is there (flagged when its item ID is the
/// pushed one); a stacked push once one of its stacks grew.
pub(super) fn resolve(lua: &Lua) {
    let Some(memory) = memory(lua) else {
        return;
    };
    let player = crate::script::pfui_host::units::player_guid(lua);
    let pending = memory.with(|store| std::mem::take(&mut store.pending));
    if pending.is_empty() {
        return;
    }
    let mut waiting = Vec::new();
    let mut flagged = Vec::new();
    {
        let Some(extras) = lua.app_data_ref::<Extras>() else {
            memory.with(|store| store.pending = pending);
            return;
        };
        for p in pending {
            if p.player != player {
                continue;
            }
            match settle(&extras, &p) {
                Settled::Waits => waiting.push(p),
                Settled::Done(guid) => flagged.extend(guid),
            }
        }
    }
    memory.with(|store| {
        // A push that arrived while these resolved stays behind them.
        waiting.append(&mut store.pending);
        store.pending = waiting;
    });
    for guid in flagged {
        add(lua, &memory, guid);
    }
}

enum Settled {
    Waits,
    Done(Option<u64>),
}

/// A missing container leaves its slots and stacks unfound, so its push waits as the DLL's
/// does on a missing inventory.
fn settle(extras: &Extras, p: &Pending) -> Settled {
    if p.slot != STACKED_SLOT {
        let Some(place) = lua_place(p.bag, p.slot) else {
            return Settled::Waits;
        };
        return match extras.instances.get(&place) {
            None => Settled::Waits,
            Some(item) => Settled::Done((item.item_id == p.item_id).then_some(item.guid)),
        };
    }
    for &(guid, count) in &p.stacks {
        if extras
            .instances
            .values()
            .any(|item| item.guid == guid && item.count > count)
        {
            return Settled::Done(Some(guid));
        }
    }
    Settled::Waits
}

/// The item at `(containerIndex, slotIndex)`, as 3.80.2's readers take them: both numbers, the bag
/// in int range and the slot from 0 to 2^32 - 1, else the usage error; the slot truncated after
/// `slot - 1`, so slot 0 and a slot past the bag are no item.
fn slot_item(lua: &Lua, usage: &str, bag: Value, slot: Value) -> mlua::Result<Option<u64>> {
    let number = |value: Value| lua.coerce_number(value).ok().flatten();
    let (Some(bag), Some(slot)) = (number(bag), number(slot)) else {
        return Err(mlua::Error::runtime(usage));
    };
    if !(-2_147_483_648.0..=2_147_483_647.0).contains(&bag)
        || !(0.0..=4_294_967_295.0).contains(&slot)
    {
        return Err(mlua::Error::runtime(usage));
    }
    let slot0 = slot - 1.0;
    if slot0 >= 2_147_483_647.0 {
        return Ok(None);
    }
    let (bag, slot1) = (bag as i64, (slot0 as i64) + 1);
    if bag == EQUIPMENT_BAG || slot1 < 1 {
        return Ok(None);
    }
    Ok(lua
        .app_data_ref::<Extras>()
        .and_then(|extras| {
            extras
                .instances
                .get(&(bag, slot1 as u32))
                .map(|item| item.guid)
        })
        .filter(|guid| *guid != 0))
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    // A VM with no session store (a harness) keeps its own.
    if lua.app_data_ref::<NewItemsMemory>().is_none() {
        lua.set_app_data(NewItemsMemory::default());
    }
    let api = lua.create_table()?;
    api.set(
        "IsNewItem",
        lua.create_function(|lua, (bag, slot): (Value, Value)| {
            let item = slot_item(
                lua,
                "Usage: local isNew = C_NewItems.IsNewItem(containerIndex, slotIndex)",
                bag,
                slot,
            )?;
            Ok(item.is_some_and(|guid| {
                memory(lua).is_some_and(|m| m.with(|store| store.new.contains(&guid)))
            }))
        })?,
    )?;
    api.set(
        "RemoveNewItem",
        lua.create_function(|lua, (bag, slot): (Value, Value)| {
            let item = slot_item(
                lua,
                "Usage: C_NewItems.RemoveNewItem(containerIndex, slotIndex)",
                bag,
                slot,
            )?;
            if let (Some(guid), Some(memory)) = (item, memory(lua)) {
                memory.with(|store| store.new.remove(&guid));
            }
            Ok(())
        })?,
    )?;
    api.set(
        "ClearAll",
        lua.create_function(|lua, ()| {
            if let Some(memory) = memory(lua) {
                memory.with(|store| store.new.clear());
            }
            Ok(())
        })?,
    )?;
    lua.globals().set("C_NewItems", api)
}
