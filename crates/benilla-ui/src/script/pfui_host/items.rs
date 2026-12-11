//! Queries and operations over the stock item cache and inventory-operation queue.
//!
//! Follows ClassicAPI's `item/Info.cpp`, `item/Quality.cpp`, `item/InventoryType.cpp`.

use crate::script::{ContainerMove, ItemTemplateView, Model};
use mlua::{Lua, MultiValue, Value};
use std::collections::HashMap;

#[path = "equipment.rs"]
mod equipment;

#[path = "new_items.rs"]
mod new_items;

#[path = "inventory_events.rs"]
mod events;

#[path = "state_events.rs"]
mod state_events;

#[path = "item_actions.rs"]
mod actions;

#[path = "item_locations.rs"]
mod locations;
pub(super) use actions::{instance, request_use};

/// The host calls this once after the stock inventory feeds have delivered their events.
pub fn dispatch_inventory_events(lua: &Lua) {
    events::dispatch(lua);
    state_events::dispatch(lua);
}

/// Public-slot GUIDs come directly from the player descriptor, even before item objects arrive.
pub fn observe_equipment_guids(lua: &Lua, guids: [u64; 19]) {
    events::observe_equipment(lua, guids);
}

/// Modern atomic bag operations are paced independently of the stock cursor queue.
pub fn take_bag_moves(lua: &Lua) -> Vec<ContainerMove> {
    lua.app_data_mut::<Extras>()
        .map(|mut extras| std::mem::take(&mut extras.moves))
        .unwrap_or_default()
}

pub fn set_bag_busy(lua: &Lua, busy: bool) {
    events::set_bag_busy(lua, busy);
}

/// Whether a queued bag move may touch `(bag, slot)` now: a bank position only while the bank is
/// open. The host, which holds the bags, checks the slot against the bag's size.
pub fn bag_position_available(lua: &Lua, bag: i64, slot: u32) -> bool {
    let model = lua.app_data_ref::<Model>().expect("model");
    slot > 0 && !((bag == -1 || (5..=10).contains(&bag)) && model.bank.is_none())
}

pub fn bag_failure(lua: &Lua, guid: u64) {
    if let Some(mut extras) = lua.app_data_mut::<Extras>() {
        extras.failures.push(guid);
    }
}

/// One `SMSG_INVENTORY_CHANGE_FAILURE`'s two item guids, for the equipment-set swap's watch
/// (`equipmentset/Pending.cpp`); only the last few are kept between its reads.
pub fn inventory_refused(lua: &Lua, guids: [u64; 2]) {
    if let Some(mut extras) = lua.app_data_mut::<Extras>() {
        let refusals = &mut extras.refusals;
        refusals.extend(guids.into_iter().filter(|&guid| guid != 0));
        let over = refusals.len().saturating_sub(16);
        refusals.drain(..over);
    }
}

pub(super) fn take_refusals(lua: &Lua) -> Vec<u64> {
    lua.app_data_mut::<Extras>()
        .map(|mut extras| std::mem::take(&mut extras.refusals))
        .unwrap_or_default()
}

pub fn take_bag_failures(lua: &Lua) -> Vec<u64> {
    lua.app_data_mut::<Extras>()
        .map(|mut extras| std::mem::take(&mut extras.failures))
        .unwrap_or_default()
}

#[derive(Default)]
pub(super) struct Extras {
    metadata: HashMap<u32, (u32, u32)>,
    /// Each template's first on-use spell (`GetItemSpell`).
    use_spells: HashMap<u32, u32>,
    pub(super) instances: HashMap<(i64, u32), Instance>,
    moves: Vec<ContainerMove>,
    failures: Vec<u64>,
    refusals: Vec<u64>,
}

/// One real inventory object, including bank objects received at login.
pub struct Instance {
    pub guid: u64,
    pub item_id: u32,
    pub count: u32,
    pub uses: u32,
    pub name: Option<String>,
    /// `ITEM_FIELD_FLAGS & 1`, soulbound (ClassicAPI's `ITEM_FLAG_SOULBOUND`).
    pub bound: bool,
}

/// The item ID of a carried item named `name`, any case (Nampower's `FindPlayerItem(0, name)`):
/// worn, in the bags, the bank or the keyring.
pub fn carried_id_by_name(lua: &Lua, name: &str) -> Option<u32> {
    let extras = lua.app_data_ref::<Extras>()?;
    extras
        .instances
        .values()
        .find(|item| {
            item.name
                .as_deref()
                .is_some_and(|own| own.eq_ignore_ascii_case(name))
        })
        .map(|item| item.item_id)
}

/// Publish wire-only metadata before the stock template-arrival event.
pub fn set_metadata(lua: &Lua, id: u32, level: u32, family: u32) {
    if let Some(mut extras) = lua.app_data_mut::<Extras>() {
        extras.metadata.insert(id, (level, family));
    }
}

/// Replace the instance snapshot before inventory events. Slots use the Lua bag numbering.
pub fn set_instances(lua: &Lua, slots: impl IntoIterator<Item = ((i64, u32), Instance)>) {
    if let Some(mut extras) = lua.app_data_mut::<Extras>() {
        extras.instances.clear();
        extras.instances.extend(slots);
    }
    new_items::update(lua);
}

/// Publish an item template's first on-use (trigger 0) spell, which `GetItemSpell` answers.
pub fn set_use_spell(lua: &Lua, id: u32, spell_id: u32) {
    if let Some(mut extras) = lua.app_data_mut::<Extras>() {
        extras.use_spells.insert(id, spell_id);
    }
}

/// ClassicAPI's `GetItemSpell` lookup (`item/Spell.cpp`): the on-use (trigger 0) spell of the
/// item an id, an `item:` string or a link names; nothing for an item without one. An uncached
/// item answers nothing and is asked for.
/// Deviation: a name finds the carried item (bags 0-4, then the equipped slots), any case, as the
/// function's documentation says and ClassicAPI's castsequence relies on; the DLL's
/// `ResolveItemID` drops a name (`CLASSICAPI-FINDINGS.md` 5).
pub fn use_spell(lua: &Lua, item: Value) -> mlua::Result<Option<u32>> {
    let name = match &item {
        Value::String(text) => Some(text.to_string_lossy()),
        _ => None,
    };
    let Some(id) = id(lua, item)?.or_else(|| name.and_then(|name| carried(lua, &name))) else {
        return Ok(None);
    };
    let Some(record) = cached(lua, Some(id), true) else {
        return Ok(None);
    };
    // The record's own spell; the side table serves a record seated without one (tests).
    let extras = lua.app_data_ref::<Extras>().expect("pfUI item state");
    Ok(record
        .use_spell
        .or_else(|| extras.use_spells.get(&id).copied()))
}

/// The id of the first carried item whose display name is `name`, any case: bags 0-4 in slot
/// order, then the equipped slots.
fn carried(lua: &Lua, name: &str) -> Option<u32> {
    let extras = lua.app_data_ref::<Extras>()?;
    let bags = (0..=4).chain([crate::script::EQUIPMENT_BAG]);
    bags.flat_map(|bag| {
        let mut slots: Vec<_> = extras
            .instances
            .iter()
            .filter(|((b, _), _)| *b == bag)
            .collect();
        slots.sort_by_key(|((_, slot), _)| *slot);
        slots
    })
    .find(|(_, item)| {
        item.name
            .as_deref()
            .is_some_and(|have| have.to_lowercase() == name.to_lowercase())
    })
    .map(|(_, item)| item.item_id)
}

/// An item's level and bag family: the side table where the host published them, else the
/// record's own (a record seated before this module was installed has no side entry).
fn record_metadata(lua: &Lua, id: Option<u32>, record: &ItemTemplateView) -> (u32, u32) {
    id.and_then(|id| metadata(lua, id))
        .unwrap_or((record.item_level, record.bag_family))
}

fn metadata(lua: &Lua, id: u32) -> Option<(u32, u32)> {
    lua.app_data_ref::<Extras>()?.metadata.get(&id).copied()
}

/// C's `atoi`: leading blanks, a sign, then digits; 0 when none.
fn atoi(text: &str) -> i64 {
    let text = text.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    let (sign, digits) = match text.as_bytes().first() {
        Some(b'-') => (-1, &text[1..]),
        Some(b'+') => (1, &text[1..]),
        _ => (1, text),
    };
    let value = digits
        .bytes()
        .take_while(u8::is_ascii_digit)
        .fold(0i64, |n, d| {
            n.saturating_mul(10).saturating_add(i64::from(d - b'0'))
        });
    sign * value
}

/// ClassicAPI's `Item::Arg::Resolve` (`item/Arg.cpp`): a number is truncated; a string holding
/// `item:` (case as written) reads the number after it; any other string is `atoi`'d. An id
/// below 1 names no item.
fn id(lua: &Lua, value: Value) -> mlua::Result<Option<u32>> {
    let number = match &value {
        Value::Integer(_) | Value::Number(_) | Value::String(_) => {
            lua.coerce_number(value.clone())?
        }
        _ => return Ok(None),
    };
    let id = match (number, &value) {
        (Some(number), _) if number.is_finite() => number.trunc() as i64,
        (Some(_), _) => 0,
        (None, Value::String(text)) => {
            let text = text.to_string_lossy();
            match text.split_once("item:") {
                Some((_, tail)) => atoi(tail),
                None => atoi(&text),
            }
        }
        (None, _) => 0,
    };
    Ok(u32::try_from(id).ok().filter(|id| *id > 0))
}

/// An item id from a number, an `item:` string or a link.
pub(crate) fn item_id(lua: &Lua, value: Value) -> mlua::Result<Option<u32>> {
    id(lua, value)
}

/// The item id at an item location, else `usage` raised (`item/Data.cpp`'s
/// `LocationItemIDOrError`).
pub(crate) fn location_item_or_usage(lua: &Lua, value: &Value, usage: &str) -> mlua::Result<u32> {
    locations::item_or_usage(lua, value, usage)
}

fn location_id(lua: &Lua, value: Value) -> mlua::Result<Option<u32>> {
    if let Value::Table(location) = value {
        let bag: Option<i64> = location.get("bagID")?;
        let slot: Option<u32> = location.get("slotIndex")?;
        let model = lua.app_data_ref::<Model>().expect("model");
        if let (Some(bag), Some(slot)) = (bag, slot) {
            return Ok(crate::script::held::bag_slot(lua, &model, bag, slot)
                .map(|s| s.item_id)
                .filter(|id| *id != 0));
        }
        let equip: Option<usize> = location.get("equipmentSlotIndex")?;
        return Ok(equip
            .and_then(|i| crate::script::worn::worn_slot(lua, &model, i))
            .map(|v| v.item_id));
    }
    id(lua, value)
}

/// ClassicAPI's `C_Item.GetStackCount(itemLocation)` (`item/StackCount.cpp`): the stack in one
/// slot, the item's `ITEM_FIELD_STACK_COUNT`, where `GetItemCount` sums every stack of an id. The
/// location is a bag and slot, an equipment slot, or an item GUID string as `GetItemGUID` writes
/// it; anything else, or an empty slot, is 0.
fn stack_count(lua: &Lua, value: Value) -> mlua::Result<u32> {
    match value {
        Value::Table(location) => {
            let bag: Option<i64> = location.get("bagID")?;
            let slot: Option<u32> = location.get("slotIndex")?;
            let model = lua.app_data_ref::<Model>().expect("model");
            if let (Some(bag), Some(slot)) = (bag, slot) {
                return Ok(crate::script::held::bag_slot(lua, &model, bag, slot)
                    .filter(|s| s.item_id != 0)
                    .map_or(0, |s| s.count));
            }
            let equip: Option<usize> = location.get("equipmentSlotIndex")?;
            Ok(equip
                .and_then(|i| crate::script::worn::worn_slot(lua, &model, i))
                .filter(|v| v.item_id != 0)
                .map_or(0, |v| v.count))
        }
        Value::String(text) => {
            let text = text.to_string_lossy();
            let Some(guid) = text
                .strip_prefix("0x")
                .or_else(|| text.strip_prefix("0X"))
                .and_then(|hex| u64::from_str_radix(hex, 16).ok())
                .filter(|guid| *guid != 0)
            else {
                return Ok(0);
            };
            Ok(lua
                .app_data_ref::<Extras>()
                .and_then(|extras| {
                    extras
                        .instances
                        .values()
                        .find(|instance| instance.guid == guid)
                        .map(|instance| instance.count)
                })
                .unwrap_or(0))
        }
        _ => Ok(0),
    }
}

/// The item in a bag slot (Lua bag numbering): its id, whether it is soulbound, and its display
/// name.
pub(crate) fn bag_slot(lua: &Lua, bag: i64, slot: u32) -> Option<(u32, bool, Option<String>)> {
    let extras = lua.app_data_ref::<Extras>()?;
    let item = extras.instances.get(&(bag, slot))?;
    Some((item.item_id, item.bound, item.name.clone()))
}

/// The cached record of the item an argument names (as [`id`] reads it), never asked for: the
/// DLL's `Item::PeekRecord`.
pub(crate) fn cached_peek(lua: &Lua, value: Value) -> mlua::Result<Option<ItemTemplateView>> {
    Ok(cached(lua, id(lua, value)?, false))
}

/// The VM's copy of item `id`'s record, asking for a miss (`Item::Data::WarmCache`).
pub(super) fn record_or_request(lua: &Lua, id: u32) -> Option<ItemTemplateView> {
    cached(lua, Some(id), true)
}

/// The VM's copy of item `id`'s record; a miss with `request` asks for it inside the getter's call,
/// and its landing signals `GET_ITEM_INFO_RECEIVED`.
fn cached(lua: &Lua, id: Option<u32>, request: bool) -> Option<ItemTemplateView> {
    let id = id?;
    let result = lua
        .app_data_ref::<Model>()
        .expect("model")
        .item_templates
        .get(&id)
        .cloned();
    if result.is_none() && request {
        let _ = super::super::calls::ask(
            lua,
            super::super::RecordAsk::Item {
                entry: id,
                owner: 0,
                callback: super::super::ItemCallback::Extension,
            },
        );
    }
    result
}

fn equip_token(value: u32) -> &'static str {
    [
        "",
        "INVTYPE_HEAD",
        "INVTYPE_NECK",
        "INVTYPE_SHOULDER",
        "INVTYPE_BODY",
        "INVTYPE_CHEST",
        "INVTYPE_WAIST",
        "INVTYPE_LEGS",
        "INVTYPE_FEET",
        "INVTYPE_WRIST",
        "INVTYPE_HAND",
        "INVTYPE_FINGER",
        "INVTYPE_TRINKET",
        "INVTYPE_WEAPON",
        "INVTYPE_SHIELD",
        "INVTYPE_RANGED",
        "INVTYPE_CLOAK",
        "INVTYPE_2HWEAPON",
        "INVTYPE_BAG",
        "INVTYPE_TABARD",
        "INVTYPE_ROBE",
        "INVTYPE_WEAPONMAINHAND",
        "INVTYPE_WEAPONOFFHAND",
        "INVTYPE_HOLDABLE",
        "INVTYPE_AMMO",
        "INVTYPE_THROWN",
        "INVTYPE_RANGEDRIGHT",
        "INVTYPE_QUIVER",
        "INVTYPE_RELIC",
    ]
    .get(value as usize)
    .copied()
    .unwrap_or("")
}

fn string(lua: &Lua, value: Option<&str>) -> mlua::Result<Value> {
    value
        .map(|s| lua.create_string(s).map(Value::String))
        .unwrap_or(Ok(Value::Nil))
}

/// Registry key of the table `benilla-pfui`'s `bagsort.lua` takes: `busy()`, whether queued bag
/// moves are still going out, and `bank_open()`.
pub const BAG_ENGINE: &str = "benilla.pfui.bag_engine";

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(Extras::default());
    new_items::install(lua)?;
    equipment::install(lua)?;
    events::install(lua)?;
    state_events::install(lua);
    let api = lua.create_table()?;
    actions::install(lua, &api)?;
    locations::install(lua, &api)?;
    locations::install_global(lua)?;
    api.set("GetItemID", lua.create_function(location_id)?)?;
    api.set("GetStackCount", lua.create_function(stack_count)?)?;
    // ClassicAPI's `C_Item.DoesItemExistByID` (`item/Exists.cpp`): 1.12 has no client item
    // database, so any positive item id (a number or an `item:` string or link) exists; whether
    // its record is cached is `IsItemDataCachedByID`'s question. Never raises.
    api.set(
        "DoesItemExistByID",
        lua.create_function(|lua, value: Value| Ok(id(lua, value).ok().flatten().is_some()))?,
    )?;
    for name in [
        "GetItemName",
        "GetItemNameByID",
        "GetItemQuality",
        "GetItemQualityByID",
        "GetItemInventoryType",
        "GetItemInventoryTypeByID",
        "GetItemMaxStackSizeByID",
        "GetItemSellPriceByID",
        "GetCurrentItemLevel",
        "GetDetailedItemLevelInfo",
        "GetItemFamily",
    ] {
        api.set(
            name,
            lua.create_function(move |lua, input: Value| {
                let id = location_id(lua, input)?;
                let Some(item) = cached(lua, id, true) else {
                    return Ok(Value::Nil);
                };
                let value = match name {
                    "GetItemName" | "GetItemNameByID" => return string(lua, Some(&item.name)),
                    "GetItemQuality" | "GetItemQualityByID" => item.quality,
                    "GetItemInventoryType" | "GetItemInventoryTypeByID" => item.inventory_type,
                    "GetItemMaxStackSizeByID" => item.stackable,
                    "GetItemSellPriceByID" => item.sell_price,
                    "GetCurrentItemLevel" | "GetDetailedItemLevelInfo" => {
                        record_metadata(lua, id, &item).0
                    }
                    "GetItemFamily" => {
                        let family = record_metadata(lua, id, &item).1;
                        if family == 0 {
                            0
                        } else {
                            1u32.checked_shl(family - 1).unwrap_or(0)
                        }
                    }
                    _ => unreachable!(),
                };
                Ok(Value::Integer(i64::from(value)))
            })?,
        )?;
    }
    api.set(
        "GetItemCount",
        lua.create_function(
            |lua, (input, bank, uses): (Value, Option<bool>, Option<bool>)| {
                let item_id = id(lua, input.clone())?;
                let name = match input {
                    Value::String(s) if item_id.is_none() => {
                        Some(s.to_string_lossy().to_lowercase())
                    }
                    _ => None,
                };
                let extras = lua.app_data_ref::<Extras>().expect("pfUI item state");
                Ok(extras
                    .instances
                    .iter()
                    .filter(|((bag, _), item)| {
                        (bank == Some(true) || !(*bag == -1 || (5..=10).contains(bag)))
                            && (item_id == Some(item.item_id)
                                || name.as_ref().is_some_and(|n| {
                                    item.name.as_ref().is_some_and(|s| s.to_lowercase() == *n)
                                }))
                    })
                    .map(|(_, item)| {
                        if uses == Some(true) {
                            u64::from(item.uses)
                        } else {
                            u64::from(item.count)
                        }
                    })
                    .sum::<u64>())
            },
        )?,
    )?;
    api.set(
        "IsItemDataCachedByID",
        lua.create_function(|lua, input: Value| Ok(cached(lua, id(lua, input)?, false).is_some()))?,
    )?;
    api.set(
        "IsEquippedItem",
        lua.create_function(|lua, input: Value| {
            let id = id(lua, input)?;
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(id.is_some_and(|id| {
                (1..20).any(|slot| {
                    crate::script::worn::worn_slot(lua, &model, slot)
                        .is_some_and(|s| s.item_id == id)
                })
            }))
        })?,
    )?;
    api.set(
        "GetItemUniquenessByID",
        lua.create_function(|lua, input: Value| {
            let Some(item) = cached(lua, id(lua, input)?, true) else {
                return Ok(MultiValue::new());
            };
            Ok(MultiValue::from_vec(vec![
                Value::Boolean(item.max_count > 0),
                Value::Nil,
                if item.max_count > 0 {
                    Value::Integer(i64::from(item.max_count))
                } else {
                    Value::Nil
                },
                Value::Nil,
            ]))
        })?,
    )?;
    api.set(
        "GetItemInfoInstant",
        lua.create_function(|lua, input: Value| {
            let Some(id) = id(lua, input)? else {
                return Ok(MultiValue::new());
            };
            let item = cached(lua, Some(id), false);
            let mut result = vec![Value::Integer(i64::from(id))];
            if let Some(item) = item {
                result.extend([
                    string(lua, item.item_type.as_deref())?,
                    string(lua, item.item_sub_type.as_deref())?,
                    string(lua, Some(equip_token(item.inventory_type)))?,
                    string(lua, item.icon.as_deref())?,
                    Value::Integer(i64::from(item.class)),
                    Value::Integer(i64::from(item.subclass)),
                ]);
            } else {
                result.resize(7, Value::Nil);
            }
            Ok(MultiValue::from_vec(result))
        })?,
    )?;
    // ClassicAPI's `C_Item.GetItemIconByID` (`item/Info.cpp`): the icon path of a cached item;
    // an uncached one answers nil and is asked for.
    api.set(
        "GetItemIconByID",
        lua.create_function(|lua, input: Value| match id(lua, input)? {
            Some(id) => locations::icon(lua, id),
            None => Ok(Value::Nil),
        })?,
    )?;
    api.set(
        "GetItemInfo",
        lua.create_function(|lua, input: Value| {
            let Some(id) = id(lua, input)? else {
                return Ok(MultiValue::new());
            };
            let Some(v) = cached(lua, Some(id), true) else {
                return Ok(MultiValue::new());
            };
            let link = format!(
                "|c{}|Hitem:{id}:0:0:0|h[{}]|h|r",
                quality_color(v.quality),
                v.name
            );
            Ok(MultiValue::from_vec(vec![
                string(lua, Some(&v.name))?,
                string(lua, Some(&link))?,
                Value::Integer(i64::from(v.quality)),
                Value::Integer(i64::from(record_metadata(lua, Some(id), &v).0)),
                Value::Integer(i64::from(v.required_level)),
                string(lua, v.item_type.as_deref())?,
                string(lua, v.item_sub_type.as_deref())?,
                Value::Integer(i64::from(v.stackable)),
                string(lua, Some(equip_token(v.inventory_type)))?,
                string(lua, v.icon.as_deref())?,
                Value::Integer(i64::from(v.sell_price)),
                Value::Integer(i64::from(v.class)),
                Value::Integer(i64::from(v.subclass)),
                Value::Integer(i64::from(v.bonding)),
                Value::Integer(0),
                if v.item_set == 0 {
                    Value::Nil
                } else {
                    Value::Integer(i64::from(v.item_set))
                },
                Value::Boolean(false),
                string(lua, Some(&v.description))?,
            ]))
        })?,
    )?;
    lua.globals().set("C_Item", api)?;
    let player = lua.create_table()?;
    player.set(
        "CanUseItem",
        lua.create_function(|lua, input: Value| {
            let Some(item) = cached(lua, id(lua, input)?, true) else {
                return Ok(false);
            };
            let book = super::player_book(lua);
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(crate::script::item_stats::item_usable(
                &item,
                &model.player_req,
                |id| book.slots.iter().any(|s| s.spell_id == id),
            ))
        })?,
    )?;
    lua.globals().set("C_PlayerInfo", player)?;
    let container = lua.create_table()?;
    container.set(
        "GetContainerItemID",
        lua.create_function(|lua, (bag, slot): (i64, u32)| {
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(crate::script::held::bag_slot(lua, &model, bag, slot)
                .map(|slot| slot.item_id)
                .filter(|id| *id > 0))
        })?,
    )?;
    container.set(
        "IsContainerItemOpenable",
        lua.create_function(|lua, (bag, slot): (i64, u32)| {
            let instance = {
                let model = lua.app_data_ref::<Model>().expect("model");
                crate::script::held::bag_slot(lua, &model, bag, slot)
            };
            let Some(instance) = instance else {
                return Ok((None, None));
            };
            let Some(item) = cached(lua, Some(instance.item_id), true) else {
                return Ok((None, None));
            };
            let openable = item.flags & 4 != 0;
            Ok((
                Some(openable),
                Some(openable && (item.lock_id == 0 || instance.flags & 4 != 0)),
            ))
        })?,
    )?;
    container.set(
        "GetContainerItemCharges",
        lua.create_function(|lua, (bag, slot): (i64, u32)| {
            let uses = lua
                .app_data_ref::<Extras>()
                .and_then(|extras| extras.instances.get(&(bag, slot)).map(|item| item.uses));
            if uses.is_some() {
                return Ok(uses);
            }
            // nil for an empty slot; 0 for an item whose instance has not been fed yet, which the
            // stock getter already shows.
            let info: mlua::Function = lua.globals().get("GetContainerItemInfo")?;
            let texture: Value = info.call((bag, slot))?;
            Ok((!texture.is_nil()).then_some(0))
        })?,
    )?;
    for name in ["SwapItems", "MoveItem"] {
        container.set(
            name,
            lua.create_function(
                move |lua,
                      (src_bag, src_slot, dst_bag, dst_slot, count): (
                    i64,
                    u32,
                    i64,
                    u32,
                    Option<u32>,
                )| {
                    if name == "MoveItem" && !count.is_some_and(|c| c > 0 && c <= 255) {
                        return Ok(false);
                    }
                    let model = lua.app_data_ref::<Model>().expect("model");
                    if (src_bag == -1
                        || dst_bag == -1
                        || (5..=10).contains(&src_bag)
                        || (5..=10).contains(&dst_bag))
                        && model.bank.is_none()
                    {
                        return Ok(false);
                    }
                    let Some(src) = crate::script::held::bag_slot(lua, &model, src_bag, src_slot)
                    else {
                        return Ok(false);
                    };
                    if crate::script::cursor::item_locked(&model, src.guid) || src.count == 0 {
                        return Ok(false);
                    }
                    let Some(dst) = crate::script::held::bag(lua, &model, dst_bag) else {
                        return Ok(false);
                    };
                    if dst_slot == 0
                        || dst_slot > dst.num_slots
                        || crate::script::held::bag_slot(lua, &model, dst_bag, dst_slot)
                            .is_some_and(|s| crate::script::cursor::item_locked(&model, s.guid))
                    {
                        return Ok(false);
                    }
                    if src_bag == dst_bag && src_slot == dst_slot {
                        return Ok(false);
                    }
                    // A sort models later swaps over its virtual grid, so validate positions
                    // here and re-read counts/locks when each operation actually sends.
                    drop(model);
                    let mut extras = lua.app_data_mut::<Extras>().expect("item extras");
                    if extras.moves.len() >= 512 {
                        return Err(mlua::Error::runtime("pfUI bag operation queue is full"));
                    }
                    extras.moves.push(ContainerMove {
                        src_bag,
                        src_slot,
                        dst_bag,
                        dst_slot,
                        count: if name == "MoveItem" { count } else { None },
                    });
                    drop(extras);
                    events::set_bag_busy(lua, true);
                    Ok(true)
                },
            )?,
        )?;
    }
    lua.globals().set("C_Container", container)?;
    let engine = lua.create_table()?;
    engine.set(
        "busy",
        lua.create_function(|lua, ()| {
            Ok(events::bag_busy(lua)
                || lua
                    .app_data_ref::<Extras>()
                    .is_some_and(|extras| !extras.moves.is_empty()))
        })?,
    )?;
    engine.set(
        "bank_open",
        lua.create_function(|lua, ()| {
            Ok(lua
                .app_data_ref::<Model>()
                .is_some_and(|model| model.bank.is_some()))
        })?,
    )?;
    lua.set_named_registry_value(BAG_ENGINE, engine)
}

pub(super) fn quality_color(quality: u32) -> &'static str {
    [
        "ff9d9d9d", "ffffffff", "ff1eff00", "ff0070dd", "ffa335ee", "ffff8000", "ffe6cc80",
    ]
    .get(quality as usize)
    .copied()
    .unwrap_or("ffffffff")
}
