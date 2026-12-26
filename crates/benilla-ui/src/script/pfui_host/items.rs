//! Queries and operations over the stock item cache and inventory-operation queue.
//!
//! Follows ClassicAPI's `item/Info.cpp`, `item/Quality.cpp`, `item/InventoryType.cpp`,
//! `item/Count.cpp`.

use crate::script::binding_abi::bool_or_default;
use crate::script::live::{ask, LiveQuery};
use crate::script::pfui_host::guid_events::parse_guid;
use crate::script::{ContainerMove, ItemTemplateView, Model};
use mlua::{Lua, MultiValue, Value};
use std::collections::HashMap;
use std::rc::Rc;

#[path = "equipment.rs"]
mod equipment;

#[path = "new_items.rs"]
pub mod new_items;

#[path = "inventory_events.rs"]
mod events;

#[path = "state_events.rs"]
pub mod state_events;

#[path = "item_actions.rs"]
mod actions;

#[path = "item_locations.rs"]
mod locations;
pub(super) use locations::{carries, location_of};

#[path = "container_slots.rs"]
mod container_slots;
pub(super) use container_slots::free_general_slot;

#[path = "item_predicates.rs"]
mod predicates;
pub(super) use actions::{instance, use_at_cursor, use_by_name};
pub(super) use predicates::{find_by_arg, Place as FoundPlace};

/// The item id of the carried item `input` names ([`instance`]), `None` with none.
pub(super) fn instance_item_id(lua: &Lua, input: Value) -> mlua::Result<Option<u32>> {
    let Some(guid) = instance(lua, input)? else {
        return Ok(None);
    };
    Ok(carried_objects(lua)
        .into_iter()
        .find(|(_, item)| item.guid == guid)
        .map(|(_, item)| item.item_id)
        .filter(|id| *id > 0))
}

/// The host calls this once after the stock inventory feeds have delivered their events.
pub fn dispatch_inventory_events(lua: &Lua) {
    events::dispatch(lua);
}

/// Public-slot GUIDs come directly from the player descriptor, even before item objects arrive.
pub fn observe_equipment_guids(lua: &Lua, guids: [u64; 19]) {
    events::observe_equipment(lua, guids);
}

/// The bag moves the calls made since the last take, each with whether the layer's sort made it
/// (a sort's move locks what it relocates and is waited on; any other goes out as it is).
pub fn take_bag_moves(lua: &Lua) -> Vec<(ContainerMove, bool)> {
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

#[derive(Default)]
pub(super) struct Extras {
    metadata: HashMap<u32, (u32, u32)>,
    /// Each template's first on-use spell (`GetItemSpell`).
    use_spells: HashMap<u32, u32>,
    pub(super) instances: HashMap<(i64, u32), Instance>,
    moves: Vec<(ContainerMove, bool)>,
    /// The layer's sort is queuing its round's moves.
    sorting: bool,
    refusals: Vec<u64>,
}

/// One real inventory object, including bank objects received at login.
#[derive(Clone)]
pub struct Instance {
    pub guid: u64,
    pub item_id: u32,
    pub count: u32,
    pub uses: u32,
    pub name: Option<String>,
    /// `ITEM_FIELD_FLAGS & 1`, soulbound (ClassicAPI's `ITEM_FLAG_SOULBOUND`).
    pub bound: bool,
}

/// The object in a slot as of the call, `None` for an empty one: `bag` in the Lua numbering, a worn
/// slot's [`EQUIPMENT_BAG`](crate::script::EQUIPMENT_BAG). An event's handler runs ahead of the
/// frame's feed of [`Extras::instances`], which answers where no host is lent.
#[derive(Clone, Copy, Debug)]
pub struct SlotObjectQuery {
    pub bag: i64,
    pub slot: u32,
}

impl LiveQuery for SlotObjectQuery {
    type Answer = Option<Instance>;
}

/// Every object the player holds, by place, as of the call.
#[derive(Clone, Copy, Debug)]
pub struct CarriedObjectsQuery;

impl LiveQuery for CarriedObjectsQuery {
    type Answer = Vec<((i64, u32), Instance)>;
}

/// [`SlotObjectQuery`] asked.
fn object_at(lua: &Lua, bag: i64, slot: u32) -> Option<Instance> {
    ask(lua, &SlotObjectQuery { bag, slot }).unwrap_or_else(|| {
        lua.app_data_ref::<Extras>()?
            .instances
            .get(&(bag, slot))
            .cloned()
    })
}

/// [`CarriedObjectsQuery`] asked.
pub(super) fn carried_objects(lua: &Lua) -> Vec<((i64, u32), Instance)> {
    ask(lua, &CarriedObjectsQuery).unwrap_or_else(|| {
        lua.app_data_ref::<Extras>()
            .map_or_else(Vec::new, |extras| {
                let held = extras.instances.iter();
                held.map(|(place, item)| (*place, item.clone())).collect()
            })
    })
}

/// Whether a banker is open.
pub fn bank_open(lua: &Lua) -> bool {
    lua.app_data_ref::<Model>()
        .is_some_and(|model| model.bank.is_some())
}

/// The held item object `guid` handed to the client's use at `target`.
pub fn use_object(lua: &Lua, guid: u64, target: u64) -> mlua::Result<()> {
    crate::script::calls::submit(
        lua,
        crate::script::ScriptCall::PfuiClick(super::attributes::ClickAction::Item {
            guid,
            target: Some(target),
        }),
    )
}

/// How many of `item` the player holds, as the engine's inventory walk counts them (`0x622130`):
/// the worn items, the bags themselves, the backpack, the keyring and the bags' contents, the
/// bank's too with `bank`, broken items skipped. With `charges`, the copies' absolute first-spell
/// charges summed instead (`0x622180`), the bank never.
#[derive(Clone, Copy, Debug)]
pub struct CarriedCountQuery {
    pub item: u32,
    pub bank: bool,
    pub charges: bool,
}

impl LiveQuery for CarriedCountQuery {
    type Answer = u32;
}

/// The ID of the first item the same walk meets whose name, its random suffix included, is
/// `name` in any case (`Item::Location::IDForName`).
#[derive(Clone, Debug)]
pub struct CarriedNameQuery {
    pub name: String,
    pub bank: bool,
}

impl LiveQuery for CarriedNameQuery {
    type Answer = Option<u32>;
}

/// Whether container `bag` is the bank's.
fn is_bank(bag: i64) -> bool {
    bag == -1 || (5..=10).contains(&bag)
}

/// [`CarriedCountQuery`] asked, off the last snapshot with no host to ask.
pub fn carried(lua: &Lua, item: u32, bank: bool, charges: bool) -> u32 {
    let query = CarriedCountQuery {
        item,
        bank,
        charges,
    };
    ask(lua, &query).unwrap_or_else(|| {
        lua.app_data_ref::<Extras>().map_or(0, |extras| {
            extras
                .instances
                .iter()
                .filter(|((bag, _), held)| {
                    held.item_id == item && (bank && !charges || !is_bank(*bag))
                })
                .map(|(_, held)| if charges { held.uses } else { held.count })
                .sum()
        })
    })
}

/// [`CarriedNameQuery`] asked, off the last snapshot with no host to ask.
fn carried_named(lua: &Lua, name: &str, bank: bool) -> Option<u32> {
    let query = CarriedNameQuery {
        name: name.to_string(),
        bank,
    };
    ask(lua, &query).unwrap_or_else(|| {
        let extras = lua.app_data_ref::<Extras>()?;
        extras
            .instances
            .iter()
            .filter(|((bag, _), held)| {
                (bank || !is_bank(*bag))
                    && held
                        .name
                        .as_deref()
                        .is_some_and(|own| own.eq_ignore_ascii_case(name))
            })
            .min_by_key(|(place, _)| **place)
            .map(|(_, held)| held.item_id)
    })
}

/// The item ID of a carried item named `name`, any case (Nampower's `FindPlayerItem(0, name)`):
/// worn, in the bags, the bank or the keyring.
pub fn carried_id_by_name(lua: &Lua, name: &str) -> Option<u32> {
    carried_named(lua, name, true)
}

/// How often the carried reagents of a spell allow it (`Spell::CastCount::ForSpell`), 0 for a
/// spell that needs none.
pub type CastsOf = dyn Fn(&Lua, u32) -> u32;

/// The [`CastsOf`] the crate that holds the spell records sets.
#[derive(Clone)]
pub struct ReagentCasts(pub Rc<CastsOf>);

/// `CountUses` for `item_id`, of which `total` are carried: an unstackable item whose first use
/// spell spends its charges counts the charges carried, and one whose use spell needs reagents
/// the casts they allow.
fn uses_left(lua: &Lua, item_id: u32, total: u32) -> u32 {
    let Some(record) = cached(lua, Some(item_id), false).filter(|record| record.stackable <= 1)
    else {
        return total;
    };
    let left = if record.use_spell_charges < 0 {
        carried(lua, item_id, false, true)
    } else {
        total
    };
    let casts = lua.app_data_ref::<ReagentCasts>().map(|c| c.0.clone());
    match (casts, record.use_spell) {
        (Some(casts), Some(spell)) => match casts(lua, spell) {
            0 => left,
            casts => casts,
        },
        _ => left,
    }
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
}

/// Publish an item template's first on-use (trigger 0) spell, which `GetItemSpell` answers.
pub fn set_use_spell(lua: &Lua, id: u32, spell_id: u32) {
    if let Some(mut extras) = lua.app_data_mut::<Extras>() {
        extras.use_spells.insert(id, spell_id);
    }
}

/// The two names `ItemSubClass.dbc` gives a cached item's subclass, as ClassicAPI's
/// `SubClassNamed` compares them (`item/TypeInfo.cpp`): the display name ("Sword") and the long
/// one ("One-Handed Swords", the display name where the row has none); `None` for an uncached
/// item.
pub fn sub_class_names(lua: &Lua, item_id: u32) -> Option<(Option<String>, Option<String>)> {
    let model = lua.app_data_ref::<Model>()?;
    let template = model.item_templates.get(&item_id)?;
    Some((
        template.sub_class_display.clone(),
        template.item_sub_type.clone(),
    ))
}

/// A cached item's spell slots' nonzero ids in slot order; empty for an uncached item.
pub fn spell_ids(lua: &Lua, item_id: u32) -> Vec<u32> {
    lua.app_data_ref::<Model>()
        .and_then(|model| {
            model
                .item_templates
                .get(&item_id)
                .map(|t| t.spell_ids.clone())
        })
        .unwrap_or_default()
}

/// ClassicAPI's `GetItemSpell` lookup (`item/Spell.cpp`): the on-use (trigger 0) spell of the
/// item an argument names ([`id_for_arg`]); nothing for an item without one. An uncached item
/// answers nothing and is asked for.
pub fn use_spell(lua: &Lua, item: Value) -> mlua::Result<Option<u32>> {
    let Some(id) = id_for_arg(lua, item, true)? else {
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
pub fn item_id(lua: &Lua, value: Value) -> mlua::Result<Option<u32>> {
    id(lua, value)
}

/// `Item::Location::IDForArg` (`item/Location.cpp`), the reader of an `ItemInfo` argument: a string
/// is first tried as an item GUID, the held object's ID (none for an object not held); then an ID
/// ([`id`]); then the name of the first carried item that has it, in any case, the bank's too with
/// `bank`.
pub fn id_for_arg(lua: &Lua, value: Value, bank: bool) -> mlua::Result<Option<u32>> {
    let text = match &value {
        Value::String(text) => Some(text.to_string_lossy()),
        _ => None,
    };
    if let Some(guid) = text.as_deref().and_then(parse_guid) {
        return Ok(carried_objects(lua)
            .into_iter()
            .find(|(_, item)| item.guid == guid)
            .map(|(_, item)| item.item_id));
    }
    // `item:` with no number after it names nothing, not an item of that name.
    let name = text.filter(|text| !text.contains("item:"));
    Ok(id(lua, value)?.or_else(|| name.and_then(|name| carried_named(lua, &name, bank))))
}

/// The item id at an item location, else `usage` raised (`item/Data.cpp`'s
/// `LocationItemIDOrError`).
pub(crate) fn location_item_or_usage(lua: &Lua, value: &Value, usage: &str) -> mlua::Result<u32> {
    locations::item_or_usage(lua, value, usage)
}

/// The item id at an item location (`Item::Location::Resolve`): `call`'s usage error for no
/// location, `None` for a place that holds no item.
pub(crate) fn located_item(lua: &Lua, call: &str, value: &Value) -> mlua::Result<Option<u32>> {
    locations::located_item(lua, call, value)
}

/// The random suffix `Item::Arg::Resolve` reads: in a string holding `item:`, the number after the
/// second colon past the id (`id:enchant:suffix`), the walk stopping at a link's `|`; 0 otherwise.
fn arg_suffix(value: &Value) -> i32 {
    match value {
        Value::String(text) => link_suffix(&text.to_string_lossy()),
        _ => 0,
    }
}

/// The random suffix in `text`, an item link or string; 0 for none.
pub(crate) fn link_suffix(text: &str) -> i32 {
    let Some((_, tail)) = text.split_once("item:") else {
        return 0;
    };
    let tail = tail.split('|').next().unwrap_or("");
    tail.split(':')
        .nth(2)
        .map_or(0, |field| i32::try_from(atoi(field)).unwrap_or(0))
}

/// One value, or none.
fn returns(value: Option<Value>) -> MultiValue {
    value.map_or_else(MultiValue::new, |value| MultiValue::from_vec(vec![value]))
}

/// `PushNameForItemID` (`item/Name.cpp`) with `suffix`, `NameFromIDSuffix`'s builder (`0x5d8b00`,
/// [`crate::script::item_stats::suffixed_name`]): nothing for an uncached record (asked for) or an
/// empty name.
pub(super) fn name_for_id(lua: &Lua, id: u32, suffix: i32) -> mlua::Result<MultiValue> {
    let Some(item) = record_or_request(lua, id) else {
        return Ok(MultiValue::new());
    };
    let name = if suffix == 0 {
        item.name
    } else {
        crate::script::item_stats::suffixed_name(lua, &item.name, suffix)
    };
    if name.is_empty() {
        return Ok(MultiValue::new());
    }
    Ok(returns(Some(Value::String(lua.create_string(&name)?))))
}

/// `Item::BagFamily::BitmaskForRecord`: the record's `BagFamily`, else for a bag or quiver whose
/// field is empty the family its subclass names (stock: soul, herb, enchanting and engineering
/// bags, quiver and ammo pouch; `turtle/BagFamily.cpp`: Turtle's mining, leatherworking, meat and
/// fish bags), as the modern bitmask `1 << (id - 1)`.
/// Turtle's four (6-9) exist in Turtle's data alone, stock 1.12 having no container subclass past
/// 4, so the data gates them as `Turtle::Detected()` does in the DLL.
fn family_bitmask(raw: u32, class: u32, subclass: u32) -> u32 {
    let raw = match (raw, class, subclass) {
        (0, 1, 1) => 3,
        (0, 1, 2) => 6,
        (0, 1, 3) => 7,
        (0, 1, 4) => 8,
        (0, 1, 6) => 13,
        (0, 1, 7) => 12,
        (0, 1, 8) => 10,
        (0, 1, 9) => 11,
        (0, 11, 2) => 1,
        (0, 11, 3) => 2,
        (raw, ..) => raw,
    };
    if raw == 0 {
        0
    } else {
        1u32.checked_shl(raw - 1).unwrap_or(0)
    }
}

/// `BitmaskForRecord` of item `id`'s record peeked, never asked for: 0 while it is not cached.
fn bag_family(lua: &Lua, id: u32) -> u32 {
    cached(lua, Some(id), false).map_or(0, |item| {
        family_bitmask(
            record_metadata(lua, Some(id), &item).1,
            item.class,
            item.subclass,
        )
    })
}

/// The item in a bag slot (Lua bag numbering): its id, whether it is soulbound, and its display
/// name.
pub(crate) fn bag_slot(lua: &Lua, bag: i64, slot: u32) -> Option<(u32, bool, Option<String>)> {
    let item = object_at(lua, bag, slot)?;
    Some((item.item_id, item.bound, item.name))
}

/// The cached record of the item an argument names (as [`id`] reads it), never asked for: the
/// DLL's `Item::PeekRecord`.
pub(crate) fn cached_peek(lua: &Lua, value: Value) -> mlua::Result<Option<ItemTemplateView>> {
    Ok(cached(lua, id(lua, value)?, false))
}

/// The VM's copy of item `id`'s record, asking for a miss (`Item::Data::WarmCache`).
pub fn record_or_request(lua: &Lua, id: u32) -> Option<ItemTemplateView> {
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
    state_events::install(lua)?;
    let api = lua.create_table()?;
    actions::install(lua, &api)?;
    locations::install(lua, &api)?;
    locations::install_global(lua)?;
    // `item/ID.cpp`: a location only; nil for a place that holds no item.
    api.set(
        "GetItemID",
        lua.create_function(|lua, value: Value| locations::located_item(lua, "GetItemID", &value))?,
    )?;
    api.set(
        "GetStackCount",
        lua.create_function(|lua, value: Value| Ok(locations::stack_count(lua, &value)))?,
    )?;
    // ClassicAPI's `C_Item.DoesItemExistByID` (`item/Exists.cpp`): 1.12 has no client item
    // database, so any positive item id (a number or an `item:` string or link) exists; whether
    // its record is cached is `IsItemDataCachedByID`'s question. Never raises.
    api.set(
        "DoesItemExistByID",
        lua.create_function(|lua, value: Value| Ok(id(lua, value).ok().flatten().is_some()))?,
    )?;
    // `item/Name.cpp`'s ByID form: the name with the argument's random suffix.
    api.set(
        "GetItemNameByID",
        lua.create_function(|lua, value: Value| match id(lua, value.clone())? {
            Some(item) => name_for_id(lua, item, arg_suffix(&value)),
            None => Ok(MultiValue::new()),
        })?,
    )?;
    // One record field per getter (`Quality.cpp`, `InventoryType.cpp`, `MaxStackSize.cpp`,
    // `SellPrice.cpp`, `Level.cpp`, `Info.cpp`): the location forms raise their usage error for
    // no location; the ByID forms take an id, an `item:` string or a link, and `GetItemFamily` any
    // `ItemInfo` ([`id_for_arg`]). Nothing for no item or an uncached record, which is asked for.
    for (name, location) in [
        ("GetItemQuality", true),
        ("GetItemQualityByID", false),
        ("GetItemInventoryType", true),
        ("GetItemInventoryTypeByID", false),
        ("GetItemMaxStackSizeByID", false),
        ("GetItemSellPriceByID", false),
        ("GetItemSellPrice", true),
        ("GetCurrentItemLevel", true),
        ("GetDetailedItemLevelInfo", false),
        ("GetItemFamily", false),
        // Nothing for an item of no set (`item/Set.cpp`).
        ("GetItemSetID", true),
        ("GetItemSetIDByID", false),
    ] {
        api.set(
            name,
            lua.create_function(move |lua, input: Value| {
                let id = if location {
                    locations::located_item(lua, name, &input)?
                } else if name == "GetItemFamily" {
                    id_for_arg(lua, input, true)?
                } else {
                    id(lua, input)?
                };
                let Some(item) = cached(lua, id, true) else {
                    return Ok(MultiValue::new());
                };
                let value = match name {
                    "GetItemQuality" | "GetItemQualityByID" => item.quality,
                    "GetItemInventoryType" | "GetItemInventoryTypeByID" => item.inventory_type,
                    "GetItemMaxStackSizeByID" => item.stackable,
                    "GetItemSellPriceByID" | "GetItemSellPrice" => item.sell_price,
                    "GetCurrentItemLevel" | "GetDetailedItemLevelInfo" => {
                        record_metadata(lua, id, &item).0
                    }
                    "GetItemFamily" => {
                        family_bitmask(record_metadata(lua, id, &item).1, item.class, item.subclass)
                    }
                    _ if item.item_set == 0 => return Ok(MultiValue::new()),
                    _ => item.item_set,
                };
                Ok(returns(Some(Value::Integer(i64::from(value)))))
            })?,
        )?;
    }
    // `item/Count.cpp`: the stacks of the item an argument names ([`id_for_arg`]); the bank with
    // the second flag, in the search for a name as well, the uses left with the third
    // ([`uses_left`]). Both are the engine's loose flags.
    api.set(
        "GetItemCount",
        lua.create_function(|lua, args: MultiValue| {
            let bank = bool_or_default(args.get(1), false);
            let uses = bool_or_default(args.get(2), false);
            let input = args.front().cloned().unwrap_or(Value::Nil);
            let Some(item_id) = id_for_arg(lua, input, bank)? else {
                return Ok(0);
            };
            let total = carried(lua, item_id, bank, false);
            Ok(if total != 0 && uses {
                uses_left(lua, item_id, total)
            } else {
                total
            })
        })?,
    )?;
    // `item/Data.cpp`: an id, an `item:` string or a link, else the usage error.
    api.set(
        "IsItemDataCachedByID",
        lua.create_function(|lua, input: Value| {
            if !matches!(
                input,
                Value::Integer(_) | Value::Number(_) | Value::String(_)
            ) {
                return Err(mlua::Error::runtime(
                    "Usage: local isCached = C_Item.IsItemDataCachedByID(itemInfo)",
                ));
            }
            Ok(cached(lua, id(lua, input)?, false).is_some())
        })?,
    )?;
    // `item/Equipment.cpp`: whether an equipped slot (1-19) holds the item an id names, or one
    // whose name (its random suffix included) matches a name, any case.
    api.set(
        "IsEquippedItem",
        lua.create_function(|lua, input: Value| {
            let name = match &input {
                Value::String(text) => Some(text.to_string_lossy()),
                _ => None,
            };
            let id = id(lua, input)?;
            let name = name.filter(|name| id.is_none() && !name.contains("item:"));
            if id.is_none() && name.is_none() {
                return Ok(false);
            }
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok((1..=19).any(|slot| {
                crate::script::worn::worn_slot(lua, &model, slot)
                    .filter(|worn| worn.item_id != 0)
                    .is_some_and(|worn| match (id, &name) {
                        (Some(id), _) => worn.item_id == id,
                        (None, Some(name)) => worn
                            .name
                            .as_deref()
                            .is_some_and(|own| own.eq_ignore_ascii_case(name)),
                        (None, None) => false,
                    })
            }))
        })?,
    )?;
    // `item/Uniqueness.cpp`, both by an `ItemInfo` ([`id_for_arg`]), never a location: limit
    // category 0 (1.12 has none) and the record's MaxCount; nothing for no item or an uncached
    // record (asked for).
    api.set(
        "GetItemUniqueness",
        lua.create_function(|lua, input: Value| {
            let Some(item) = cached(lua, id_for_arg(lua, input, true)?, true) else {
                return Ok(MultiValue::new());
            };
            Ok(MultiValue::from_vec(vec![
                Value::Integer(0),
                Value::Integer(i64::from(item.max_count)),
            ]))
        })?,
    )?;
    api.set(
        "GetItemUniquenessByID",
        lua.create_function(|lua, input: Value| {
            let Some(item) = cached(lua, id_for_arg(lua, input, true)?, true) else {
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
            let Some(id) = id_for_arg(lua, input, true)? else {
                return Ok(MultiValue::new());
            };
            let item = cached(lua, Some(id), false);
            let mut result = vec![Value::Integer(i64::from(id))];
            if let Some(item) = item {
                // `item/Info.cpp`: the class name and the icon are "" when missing, the subclass
                // name nil when its row is.
                result.extend([
                    string(lua, Some(item.item_type.as_deref().unwrap_or("")))?,
                    string(lua, item.item_sub_type.as_deref())?,
                    string(lua, Some(equip_token(item.inventory_type)))?,
                    string(lua, Some(item.icon.as_deref().unwrap_or("")))?,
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
        lua.create_function(|lua, input: Value| match id_for_arg(lua, input, true)? {
            Some(id) => locations::icon(lua, id),
            None => Ok(Value::Nil),
        })?,
    )?;
    // `item/Info.cpp`: the record's 18 fields, the name and the link carrying the argument's
    // random suffix (`NameFromIDSuffix`, `BasicFromIDSuffix`); a carried item's name gives the base
    // item, and a GUID string names none here (`Arg::Resolve`, then `IDForName`). Nothing for no
    // item or an uncached record, which is asked for.
    api.set(
        "GetItemInfo",
        lua.create_function(|lua, input: Value| {
            let suffix = arg_suffix(&input);
            let item = match &input {
                Value::String(text) if parse_guid(&text.to_string_lossy()).is_some() => None,
                _ => id_for_arg(lua, input, true)?,
            };
            let Some(id) = item else {
                return Ok(MultiValue::new());
            };
            let Some(v) = cached(lua, Some(id), true) else {
                return Ok(MultiValue::new());
            };
            let name = if suffix == 0 {
                v.name.clone()
            } else {
                crate::script::item_stats::suffixed_name(lua, &v.name, suffix)
            };
            let link = (!name.is_empty()).then(|| {
                format!(
                    "|c{}|Hitem:{id}:0:{suffix}:0|h[{name}]|h|r",
                    quality_color(v.quality),
                )
            });
            Ok(MultiValue::from_vec(vec![
                string(lua, Some(&name))?,
                string(lua, link.as_deref())?,
                Value::Integer(i64::from(v.quality)),
                Value::Integer(i64::from(record_metadata(lua, Some(id), &v).0)),
                Value::Integer(i64::from(v.required_level)),
                string(lua, Some(v.item_type.as_deref().unwrap_or("")))?,
                string(lua, v.item_sub_type.as_deref())?,
                Value::Integer(i64::from(v.stackable)),
                string(lua, Some(equip_token(v.inventory_type)))?,
                string(lua, Some(v.icon.as_deref().unwrap_or("")))?,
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
    predicates::install(lua, &api)?;
    lua.globals().set("C_Item", api)?;
    let player = lua.create_table()?;
    // `player/CanUseItem.cpp`: a number in the int range, or a string naming an item, else the
    // argument error; false for an uncached record (none is asked for) or before login.
    player.set(
        "CanUseItem",
        lua.create_function(|lua, input: Value| {
            const USAGE: &str = "Usage: local isUseable = C_PlayerInfo.CanUseItem(itemID)";
            let item = match &input {
                Value::Integer(_) | Value::Number(_) => {
                    let number = lua.coerce_number(input.clone())?.unwrap_or(f64::NAN);
                    if !(-2_147_483_648.0..=2_147_483_647.0).contains(&number) {
                        return Err(mlua::Error::runtime(super::arg_error(
                            1,
                            "CanUseItem",
                            &format!(
                                "outside of expected range -2147483648 to 2147483647 - {USAGE}"
                            ),
                        )));
                    }
                    u32::try_from(number.trunc() as i64).ok()
                }
                Value::String(_) => match id(lua, input.clone())? {
                    Some(item) => Some(item),
                    None => {
                        return Err(mlua::Error::runtime(super::arg_error(
                            1,
                            "CanUseItem",
                            USAGE,
                        )))
                    }
                },
                _ => {
                    return Err(mlua::Error::runtime(super::arg_error(
                        1,
                        "CanUseItem",
                        USAGE,
                    )))
                }
            };
            let Some(item) = cached(lua, item.filter(|id| *id > 0), false) else {
                return Ok(false);
            };
            if crate::script::requirements::no_player(lua) {
                return Ok(false);
            }
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(crate::script::item_stats::record_refusal(lua, &model, &item).is_none())
        })?,
    )?;
    lua.globals().set("C_PlayerInfo", player)?;
    let container = lua.create_table()?;
    // `container/ID.cpp`, `Openable.cpp`, `Charges.cpp`: a bag and a slot, both numbers (else the
    // usage error), truncated; the item there through the bank gates.
    fn bag_slot_args(
        lua: &Lua,
        (bag, slot): (Value, Value),
        usage: &'static str,
    ) -> mlua::Result<Option<crate::script::ContainerSlot>> {
        let bag = crate::script::binding_abi::number_arg(lua, bag, usage)?;
        let slot = crate::script::binding_abi::number_arg(lua, slot, usage)?;
        let model = lua.app_data_ref::<Model>().expect("model");
        Ok(u32::try_from(slot)
            .ok()
            .and_then(|slot| crate::script::held::bag_slot(lua, &model, i64::from(bag), slot))
            .filter(|held| held.item_id != 0))
    }
    container.set(
        "GetContainerItemID",
        lua.create_function(|lua, args: (Value, Value)| {
            let held = bag_slot_args(
                lua,
                args,
                "Usage: C_Container.GetContainerItemID(bagIndex, slotIndex)",
            )?;
            Ok(returns(
                held.map(|held| Value::Integer(i64::from(held.item_id))),
            ))
        })?,
    )?;
    // `item/Openable.cpp`: openable for the template's openable flag (`0x4`) or a wrapper
    // (`0x200`) whose instance is wrapped (`0x8`); a locked one opens once unlocked (`0x4` on the
    // instance). Nothing for an empty slot or an uncached record, which is asked for.
    container.set(
        "IsContainerItemOpenable",
        lua.create_function(|lua, args: (Value, Value)| {
            let Some(instance) = bag_slot_args(
                lua,
                args,
                "Usage: C_Container.IsContainerItemOpenable(containerIndex, slotIndex)",
            )?
            else {
                return Ok(MultiValue::new());
            };
            let Some(item) = cached(lua, Some(instance.item_id), true) else {
                return Ok(MultiValue::new());
            };
            let openable = item.flags & 0x4 != 0;
            let gift = item.flags & 0x200 != 0 && instance.flags & 0x8 != 0;
            let can_open = gift || (openable && (item.lock_id == 0 || instance.flags & 0x4 != 0));
            Ok(MultiValue::from_vec(vec![
                Value::Boolean(openable || gift),
                Value::Boolean(can_open),
            ]))
        })?,
    )?;
    // `item/Charges.cpp`: the stack times the uses per item (the spell charges, negated, when
    // negative; else 1); nothing for an empty slot.
    container.set(
        "GetContainerItemCharges",
        lua.create_function(|lua, (bag, slot): (Value, Value)| {
            let usage = "Usage: C_Container.GetContainerItemCharges(containerIndex, slotIndex)";
            let held = bag_slot_args(lua, (bag.clone(), slot.clone()), usage)?;
            let bag = i64::from(crate::script::binding_abi::number_arg(lua, bag, usage)?);
            let slot = u32::try_from(crate::script::binding_abi::number_arg(lua, slot, usage)?)
                .unwrap_or(0);
            // The item object's own count and charges; a slot whose object is not held counts one
            // use per item.
            let uses = object_at(lua, bag, slot)
                .map(|item| item.uses)
                .or(held.map(|held| held.count));
            Ok(returns(uses.map(|uses| Value::Integer(i64::from(uses)))))
        })?,
    )?;
    for name in ["SwapItems", "MoveItem"] {
        container.set(
            name,
            lua.create_function(
                move |lua, (a, b, c, d, e): (Value, Value, Value, Value, Value)| {
                    // `container/SwapItems.cpp`, `MoveItem.cpp`: four numbers (five with the
                    // count), truncated, else the usage error.
                    let usage = if name == "MoveItem" {
                        "Usage: C_Container.MoveItem(srcBag, srcSlot, dstBag, dstSlot, count)"
                    } else {
                        "Usage: C_Container.SwapItems(srcBag, srcSlot, dstBag, dstSlot)"
                    };
                    let number = |v: Value| crate::script::binding_abi::number_arg(lua, v, usage);
                    let (src_bag, src_slot, dst_bag, dst_slot) =
                        (number(a)?, number(b)?, number(c)?, number(d)?);
                    let count = if name == "MoveItem" {
                        Some(number(e)?)
                    } else {
                        None
                    };
                    let (Ok(src_slot), Ok(dst_slot)) =
                        (u32::try_from(src_slot), u32::try_from(dst_slot))
                    else {
                        return Ok(false);
                    };
                    let (src_bag, dst_bag) = (i64::from(src_bag), i64::from(dst_bag));
                    if name == "MoveItem" && !count.is_some_and(|c| c > 0 && c <= 255) {
                        return Ok(false);
                    }
                    let count = count.map(|c| c as u32);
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
                    let sort = extras.sorting;
                    extras.moves.push((
                        ContainerMove {
                            src_bag,
                            src_slot,
                            dst_bag,
                            dst_slot,
                            count: if name == "MoveItem" { count } else { None },
                        },
                        sort,
                    ));
                    drop(extras);
                    events::set_bag_busy(lua, true);
                    Ok(true)
                },
            )?,
        )?;
    }
    container_slots::install(lua, &container)?;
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
    // The sort's round: the swaps `queue` makes are the sort's own.
    engine.set(
        "sort_round",
        lua.create_function(|lua, queue: mlua::Function| {
            if let Some(mut extras) = lua.app_data_mut::<Extras>() {
                extras.sorting = true;
            }
            let result = queue.call::<()>(());
            if let Some(mut extras) = lua.app_data_mut::<Extras>() {
                extras.sorting = false;
            }
            result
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
