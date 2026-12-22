//! Nampower's getters over the items the player holds, another player's worn items, the item uses
//! by ID or name, and the cooldown details.
//!
//! The getters answer with one table per slot, reused by every later call, as Nampower's do.
//! Deviation: a slot's table always follows the slot, because Nampower skips a slot whose item
//! equals the last one it wrote: a worn slot emptied and refilled with the same item stays nil,
//! and a slot past a smaller bag's end keeps the old bag's item.
//!
//! Follows Nampower's `item_scripts.cpp`, `items.cpp` and `cooldown_scripts.cpp`.

use super::nampower_records::{
    copies, id, integer, item_icon_path, query as records, result_table, text, unit_guid, usage,
};
use benilla_ui::script::{live, pfui_host::items, UnitReachQuery};
use mlua::{Lua, Table, Value};

/// The questions the getters ask the host.
pub mod query {
    use super::{Bag, CooldownLegs, HeldItem};
    use benilla_ui::script::live::LiveQuery;

    /// The active player's 19 worn slots; none without a player.
    pub struct Worn;
    impl LiveQuery for Worn {
        type Answer = Vec<Option<HeldItem>>;
    }

    /// A container the player holds, by Nampower's index; answered `None` within for no bag.
    pub struct Container(pub i64);
    impl LiveQuery for Container {
        type Answer = Option<Bag>;
    }

    /// The 12 buyback slots.
    pub struct Buyback;
    impl LiveQuery for Buyback {
        type Answer = Vec<Option<HeldItem>>;
    }

    /// A player's 19 visible items: entry, permanent and temporary enchant, random property.
    pub struct Visible(pub u64);
    impl LiveQuery for Visible {
        type Answer = Vec<Option<[u32; 4]>>;
    }

    /// `PLAYER_AMMO_ID`, 0 for none.
    pub struct Ammo;
    impl LiveQuery for Ammo {
        type Answer = u32;
    }

    /// The live cooldowns of `spell` cast from `item` (0 for none), `category` in place of the
    /// spell's own when not 0; none for an unknown spell.
    pub struct Cooldown {
        pub spell: u32,
        pub item: u32,
        pub category: u32,
    }
    impl LiveQuery for Cooldown {
        type Answer = CooldownLegs;
    }
}

/// An item object's descriptor values.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HeldItem {
    pub guid: u64,
    pub entry: u32,
    pub stack: u32,
    pub duration: u32,
    pub charges: [i32; 5],
    pub flags: u32,
    pub random_property: u32,
    pub permanent_enchant: u32,
    pub temporary_enchant: u32,
    pub temporary_ms: u32,
    pub temporary_charges: u32,
    pub durability: u32,
    pub max_durability: u32,
}

/// A container's slots, as many as it has.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bag {
    pub items: Vec<Option<HeldItem>>,
}

/// One running cooldown on the `GetTime` clock, in ms.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Leg {
    pub start: i64,
    pub duration: u32,
    pub remaining: u32,
}

/// A spell's three cooldown legs, and the record's own values a cold leg shows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CooldownLegs {
    pub own: Option<Leg>,
    pub category: Option<Leg>,
    pub gcd: Option<Leg>,
    /// The recovery, category recovery and start recovery times.
    pub base: [u32; 3],
    pub category_id: u32,
    pub gcd_category_id: u32,
}

const BANK: i64 = -1;
const KEYRING: i64 = -2;

fn worn(lua: &Lua) -> Option<Vec<Option<HeldItem>>> {
    live::ask(lua, &query::Worn)
}

fn container(lua: &Lua, bag: i64) -> Option<Bag> {
    live::ask(lua, &query::Container(bag)).flatten()
}

impl HeldItem {
    fn fill(&self, table: &Table) -> mlua::Result<()> {
        let charges = self.charges.iter().map(|c| c.unsigned_abs()).max();
        for (key, value) in [
            ("itemId", self.entry),
            ("stackCount", self.stack),
            ("duration", self.duration),
            ("spellChargesRemaining", charges.unwrap_or(0)),
            ("flags", self.flags),
            ("randomPropertiesId", self.random_property),
            ("permanentEnchantId", self.permanent_enchant),
            ("tempEnchantId", self.temporary_enchant),
            ("tempEnchantmentTimeLeftMs", self.temporary_ms),
            ("tempEnchantmentCharges", self.temporary_charges),
            ("durability", self.durability),
            ("maxDurability", self.max_durability),
        ] {
            table.raw_set(key, value)?;
        }
        Ok(())
    }
}

/// The one table `GetBagItem` and `GetEquippedItem` answer with.
fn one_item(lua: &Lua, item: Option<&HeldItem>) -> mlua::Result<Value> {
    let Some(item) = item else {
        return Ok(Value::Nil);
    };
    let table = result_table(lua, "heldItem", "", false)?;
    item.fill(&table)?;
    Ok(Value::Table(table))
}

/// The table of `place`'s slots, each slot's own table within, an empty slot nil.
fn slots_table(lua: &Lua, place: &str, items: &[Option<HeldItem>]) -> mlua::Result<Table> {
    let out = result_table(lua, "slots", place, false)?;
    for (at, item) in items.iter().enumerate() {
        match item {
            Some(item) => {
                let table = result_table(lua, place, &at.to_string(), false)?;
                item.fill(&table)?;
                out.raw_set(at + 1, table)?;
            }
            None => out.raw_set(at + 1, Value::Nil)?,
        }
    }
    for slot in items.len() + 1..=36 {
        out.raw_set(slot, Value::Nil)?;
    }
    Ok(out)
}

fn visible_item(lua: &Lua, part: &str, item: [u32; 4]) -> mlua::Result<Table> {
    let table = result_table(lua, "visibleItem", part, false)?;
    for (key, value) in [
        "itemId",
        "permanentEnchantId",
        "tempEnchantId",
        "randomPropertiesId",
    ]
    .into_iter()
    .zip(item)
    {
        table.raw_set(key, value)?;
    }
    Ok(table)
}

/// Where [`find`] met an item.
pub(crate) struct Found {
    /// None for a worn slot.
    bag: Option<i64>,
    /// 1-based.
    slot: usize,
    item: HeldItem,
}

/// What a getter's first argument asks for.
enum Wanted {
    Id(u32),
    Name(String),
}

impl Wanted {
    /// A number's ID, or a name's when an earlier search met it, else the name.
    fn read(lua: &Lua, value: &Value, wrong: &str) -> mlua::Result<Self> {
        if integer(lua, value)?.is_some() {
            return Ok(Wanted::Id(id(lua, value, wrong)?));
        }
        let name = text(lua, value, wrong)?;
        Ok(match super::nampower::cached_item(lua, &name) {
            Some(id) => Wanted::Id(id),
            None => Wanted::Name(name),
        })
    }

    fn matches(&self, lua: &Lua, item: &HeldItem) -> bool {
        match self {
            // A search for item 0 has neither ID nor name.
            Wanted::Id(id) => *id != 0 && item.entry == *id,
            Wanted::Name(name) => {
                let found =
                    item_name(lua, item.entry).is_some_and(|own| own.eq_ignore_ascii_case(name));
                if found {
                    super::nampower::cache_item(lua, name, item.entry);
                }
                found
            }
        }
    }
}

fn item_name(lua: &Lua, entry: u32) -> Option<String> {
    live::ask(lua, &records::Item { entry, ask: true }).map(|record| record.name().to_string())
}

/// `FindPlayerItem`: the worn slots, bags 0 to 4, the bank while open, then the keyring.
fn find(lua: &Lua, wanted: &Wanted) -> Option<Found> {
    let hit = |bag: Option<i64>, items: Vec<Option<HeldItem>>| {
        items.into_iter().enumerate().find_map(|(at, item)| {
            let item = item?;
            wanted.matches(lua, &item).then_some(Found {
                bag,
                slot: at + 1,
                item,
            })
        })
    };
    if let Some(found) = hit(None, worn(lua)?) {
        return Some(found);
    }
    let bank: &[i64] = if items::bank_open(lua) {
        &[BANK, 5, 6, 7, 8, 9, 10]
    } else {
        &[]
    };
    [0, 1, 2, 3, 4]
        .iter()
        .chain(bank)
        .chain(&[KEYRING])
        .find_map(|&bag| hit(Some(bag), container(lua, bag)?.items))
}

/// `GetUnitGuidFromLuaParam`: a number is a GUID, a string a token or a hexadecimal one.
fn guid_arg(lua: &Lua, value: &Value) -> mlua::Result<Option<u64>> {
    if let Some(number) = lua.coerce_number(value.clone())? {
        return Ok(Some(number as u64).filter(|guid| *guid != 0));
    }
    Ok(match value {
        Value::String(unit) => unit_guid(lua, &unit.to_string_lossy())?,
        _ => None,
    })
}

fn player(lua: &Lua) -> u64 {
    super::nampower::player(lua)
}

/// The unit whose worn items `value` names, through the original's inspect check.
fn inspected(lua: &Lua, guid: u64) -> mlua::Result<bool> {
    if guid == player(lua) {
        return Ok(true);
    }
    match live::ask(lua, &UnitReachQuery(guid)).flatten() {
        None => usage("Unable to get unit"),
        // Out of range only past 10 yards, so a NaN distance passes (`0x494531`).
        Some(reach) if reach.inspectable && (reach.dist_sq <= 100.0 || reach.dist_sq.is_nan()) => {
            Ok(false)
        }
        Some(_) => usage("Cannot inspect unit"),
    }
}

fn install_worn(lua: &Lua) -> mlua::Result<()> {
    let globals = lua.globals();
    globals.set(
        "GetEquippedItems",
        lua.create_function(|lua, args: mlua::MultiValue| {
            let guid = match args.front() {
                None => player(lua),
                Some(unit) => match guid_arg(lua, unit)? {
                    Some(guid) => guid,
                    None => {
                        return usage(
                            "Usage: GetEquippedItems() or GetEquippedItems(unitStr) or \
                             GetEquippedItems(guid)",
                        )
                    }
                },
            };
            if inspected(lua, guid)? {
                return match worn(lua) {
                    Some(items) => slots_table(lua, "worn", &items),
                    None => usage("Unable to get unit"),
                };
            }
            let items = live::ask(lua, &query::Visible(guid)).unwrap_or_default();
            let out = result_table(lua, "slots", "visible", false)?;
            for at in 0..19 {
                match items.get(at).copied().flatten() {
                    Some(item) => out.raw_set(at + 1, visible_item(lua, &at.to_string(), item)?)?,
                    None => out.raw_set(at + 1, Value::Nil)?,
                }
            }
            Ok(out)
        })?,
    )?;
    globals.set(
        "GetEquippedItem",
        lua.create_function(|lua, args: mlua::MultiValue| {
            const USAGE: &str =
                "Usage: GetEquippedItem(unitStr, slot) or GetEquippedItem(guid, slot)";
            let (Some(unit), Some(slot)) = (args.front(), args.get(1)) else {
                return usage(USAGE);
            };
            let Some(guid) = guid_arg(lua, unit)? else {
                return usage(USAGE);
            };
            let Some(slot) = integer(lua, slot)? else {
                return usage("Slot must be a number between 1 and 19");
            };
            if !(1..=19).contains(&slot) {
                return usage("Slot must be between 1 and 19");
            }
            let at = slot as usize - 1;
            if inspected(lua, guid)? {
                return match worn(lua) {
                    Some(items) => one_item(lua, items.get(at).and_then(Option::as_ref)),
                    None => usage("Unable to get unit"),
                };
            }
            let items = live::ask(lua, &query::Visible(guid)).unwrap_or_default();
            items
                .get(at)
                .copied()
                .flatten()
                .map_or(Ok(Value::Nil), |item| {
                    visible_item(lua, "one", item).map(Value::Table)
                })
        })?,
    )
}

/// `GetBagItems(bag)`'s table; none where Nampower returns nothing, for a bank while no banker is
/// open.
fn bag_items(lua: &Lua, bag: i64) -> mlua::Result<Option<Table>> {
    match bag {
        0..=4 => {}
        BANK | 5..=10 => {
            if !items::bank_open(lua) {
                return Ok(None);
            }
        }
        _ => {
            return usage(
                "Invalid bag index. Valid values: 0 (backpack), 1-4, -1 (bank backpack), 5-10 \
                 (bank)",
            )
        }
    }
    let items = container(lua, bag).unwrap_or_default().items;
    slots_table(lua, &format!("bag{bag}"), &items).map(Some)
}

fn install_bags(lua: &Lua) -> mlua::Result<()> {
    let globals = lua.globals();
    // With every bag asked for, a closed bank's entries stay as they were last read.
    globals.set(
        "GetBagItems",
        lua.create_function(|lua, args: mlua::MultiValue| {
            if args.len() == 1 {
                let Some(bag) = integer(lua, &args[0])? else {
                    return usage("Bag index must be a number");
                };
                return Ok(match bag_items(lua, bag)? {
                    Some(table) => mlua::Variadic::from_iter([table]),
                    None => mlua::Variadic::new(),
                });
            }
            let out = result_table(lua, "slots", "every bag", false)?;
            for bag in [0, 1, 2, 3, 4, BANK, 5, 6, 7, 8, 9, 10] {
                if let Some(table) = bag_items(lua, bag)? {
                    out.raw_set(bag, table)?;
                }
            }
            Ok(mlua::Variadic::from_iter([out]))
        })?,
    )?;
    globals.set(
        "GetBagItem",
        lua.create_function(|lua, args: mlua::MultiValue| {
            let (Some(bag), Some(slot)) = (args.front(), args.get(1)) else {
                return usage("Usage: GetBagItem(bagIndex, slot)");
            };
            let Some(bag) = integer(lua, bag)? else {
                return usage("Bag index must be a number");
            };
            let Some(slot) = integer(lua, slot)? else {
                return usage("Slot must be a number");
            };
            let at = usize::try_from(slot - 1).unwrap_or(usize::MAX);
            match bag {
                0 if at >= 16 => return usage("Slot must be between 1 and 16 for bag 1"),
                KEYRING if at >= 16 => {
                    return usage("For bag -2 (keyring), slot must be 1-16 (Lua 1-indexed)")
                }
                BANK if (30..42).contains(&at) => {
                    let items = live::ask(lua, &query::Buyback).unwrap_or_default();
                    return one_item(lua, items.get(at - 30).and_then(Option::as_ref));
                }
                BANK if at >= 24 => {
                    return usage(
                        "For bag -1, slot must be 1-24 (bank) or 31-42 (buyback) (Lua 1-indexed)",
                    )
                }
                BANK | 5..=10 if !items::bank_open(lua) => return usage("Bank is not open"),
                BANK | KEYRING | 0..=10 => {}
                _ => {
                    return usage(
                        "Invalid bag index. Valid values: 0, 1-4, -1, 5-10 (bank), -2 (keyring)",
                    )
                }
            }
            let Some(held) = container(lua, bag) else {
                return Ok(Value::Nil);
            };
            if (1..=10).contains(&bag) && at >= held.items.len() {
                return usage("Slot exceeds bag size");
            }
            one_item(lua, held.items.get(at).and_then(Option::as_ref))
        })?,
    )?;
    // Nothing found answers two nils, a worn item nil and its slot.
    globals.set(
        "FindPlayerItemSlot",
        lua.create_function(|lua, item: Value| {
            if worn(lua).is_none() {
                return usage("Unable to get player unit");
            }
            let wanted = Wanted::read(
                lua,
                &item,
                "Usage: FindPlayerItemSlot(itemName) or FindPlayerItemSlot(itemId)",
            )?;
            Ok(match find(lua, &wanted) {
                Some(found) => (found.bag, Some(found.slot)),
                None => (None, None),
            })
        })?,
    )?;
    globals.set(
        "GetAmmo",
        lua.create_function(|lua, ()| {
            let ammo = live::ask(lua, &query::Ammo).unwrap_or(0);
            if ammo == 0 {
                return Ok((None, None));
            }
            let count: u32 = (0..=4)
                .filter_map(|bag| container(lua, bag))
                .flat_map(|bag| bag.items.into_iter().flatten())
                .filter(|item| item.entry == ammo)
                .map(|item| item.stack)
                .sum();
            Ok((Some(ammo), Some(count)))
        })?,
    )
}

/// The worn slot a trinket argument names: 1 or 13, 2 or 14.
fn trinket_slot(number: Option<i64>) -> Option<usize> {
    match number? {
        1 | 13 => Some(12),
        2 | 14 => Some(13),
        _ => None,
    }
}

/// The item handed to the client's use at the named target, else the selection, else the player.
/// Deviation: answers 1 once the use is handed over, because the client's own checks run as the
/// call applies, where Nampower returns what the use itself answered.
fn use_item(lua: &Lua, item: &HeldItem, target: u64) -> mlua::Result<i32> {
    items::use_object(lua, item.guid, target)?;
    Ok(1)
}

fn use_target(lua: &Lua, args: &mlua::MultiValue, wrong: &str) -> mlua::Result<u64> {
    let Some(target) = args.get(1) else {
        return Ok(unit_guid(lua, "target")?.unwrap_or_else(|| player(lua)));
    };
    if !matches!(
        target,
        Value::String(_) | Value::Integer(_) | Value::Number(_)
    ) {
        return usage(wrong);
    }
    match guid_arg(lua, target)? {
        Some(guid) => Ok(guid),
        None => usage("Unable to determine target guid"),
    }
}

fn install_uses(lua: &Lua) -> mlua::Result<()> {
    let globals = lua.globals();
    globals.set(
        "UseItemIdOrName",
        lua.create_function(|lua, args: mlua::MultiValue| {
            const USAGE: &str = "Usage: UseItemIdOrName(itemIdOrName, [target])";
            let wanted = Wanted::read(lua, args.front().unwrap_or(&Value::Nil), USAGE)?;
            let target = use_target(lua, &args, USAGE)?;
            match find(lua, &wanted) {
                Some(found) => use_item(lua, &found.item, target),
                None => Ok(0),
            }
        })?,
    )?;
    globals.set(
        "UseTrinket",
        lua.create_function(|lua, args: mlua::MultiValue| {
            const USAGE: &str = "Usage: UseTrinket(slot|itemIdOrName, [target])";
            let which = args.front().unwrap_or(&Value::Nil);
            let slot = trinket_slot(integer(lua, which)?);
            let wanted = Wanted::read(lua, which, USAGE)?;
            let target = use_target(lua, &args, USAGE)?;
            match worn_trinket(lua, slot, &wanted) {
                Some(Some(item)) => use_item(lua, &item, target),
                _ => Ok(-1),
            }
        })?,
    )
}

/// The trinket in `slot`, else the worn one `wanted` names; none without a player.
fn worn_trinket(lua: &Lua, slot: Option<usize>, wanted: &Wanted) -> Option<Option<HeldItem>> {
    let mut items = worn(lua)?;
    let mut take = |at: usize| items.get_mut(at).and_then(Option::take);
    Some(match slot {
        Some(at) => take(at),
        None => [12, 13]
            .into_iter()
            .find_map(|at| take(at).filter(|item| wanted.matches(lua, item))),
    })
}

const TRINKET: u32 = 12;

fn install_trinkets(lua: &Lua) -> mlua::Result<()> {
    lua.globals().set(
        "GetTrinkets",
        lua.create_function(|lua, copy: Value| {
            let copy = copies(lua, &copy)?;
            let out = result_table(lua, "slots", "trinkets", copy)?;
            let mut count = 0;
            let Some(worn) = worn(lua) else {
                return Ok(out);
            };
            let worn = worn.into_iter().enumerate().skip(12).take(2);
            let mut places: Vec<(Option<i64>, usize, HeldItem)> = worn
                .filter_map(|(at, item)| Some((None, at + 1, item?)))
                .collect();
            for bag in 0..=4 {
                let held = container(lua, bag).unwrap_or_default();
                places.extend(
                    held.items
                        .into_iter()
                        .enumerate()
                        .filter_map(|(at, item)| Some((Some(bag), at + 1, item?))),
                );
            }
            for (bag, slot, item) in places {
                let entry = item.entry;
                let Some(record) = live::ask(lua, &records::Item { entry, ask: true }) else {
                    continue;
                };
                if record.word(11) != TRINKET {
                    continue;
                }
                count += 1;
                let part = format!("{bag:?} {slot}");
                let table = result_table(lua, "trinket", &part, copy)?;
                table.raw_set("itemId", entry)?;
                table.raw_set("bagIndex", bag)?;
                table.raw_set("slotIndex", slot)?;
                let name = record.name();
                table.raw_set(
                    "trinketName",
                    if name.is_empty() { "Unknown" } else { name },
                )?;
                table.raw_set("itemLevel", record.word(14))?;
                table.raw_set("texture", item_icon_path(lua, record.word(6)))?;
                out.raw_set(count, table)?;
            }
            let mut stale = count + 1;
            while out.raw_get::<Value>(stale)? != Value::Nil {
                out.raw_set(stale, Value::Nil)?;
                stale += 1;
            }
            Ok(out)
        })?,
    )
}

/// `CooldownDetail`.
#[derive(Clone, Copy, Default)]
struct Detail {
    legs: CooldownLegs,
    item: u32,
    active_spell: Option<u32>,
}

/// An item's five spell blocks: spell, cooldown, category, category cooldown.
type Blocks = [(u32, u32, u32, u32); 5];

fn blocks(lua: &Lua, item: u32) -> Option<Blocks> {
    let record = live::ask(
        lua,
        &records::Item {
            entry: item,
            ask: true,
        },
    )?;
    // A negative cooldown means the spell's own.
    let ms = |at: usize| (record.word(at) as i32).max(0) as u32;
    Some(std::array::from_fn(|i| {
        (
            record.word(71 + i),
            ms(86 + i),
            record.word(91 + i),
            ms(96 + i),
        )
    }))
}

impl Detail {
    fn spell(lua: &Lua, spell: u32) -> Self {
        let ask = query::Cooldown {
            spell,
            item: 0,
            category: 0,
        };
        Detail {
            legs: live::ask(lua, &ask).unwrap_or_default(),
            ..Default::default()
        }
    }

    /// The block's cooldown, or the item's first block with one where this has none.
    fn block(lua: &Lua, item: u32, blocks: &Blocks, at: usize) -> Self {
        let (spell, own, category, shared) = blocks[at];
        let ask = query::Cooldown {
            spell,
            item,
            category,
        };
        let Some(legs) = live::ask(lua, &ask) else {
            let active = own > 0 || shared > 0;
            let mut out = Detail::default();
            if active {
                out.activate(spell, own, shared);
            }
            return out;
        };
        let mut out = Detail {
            legs,
            item,
            active_spell: None,
        };
        if let Some(&(first, own, _, shared)) = blocks.iter().find(|b| b.1 > 0 || b.3 > 0) {
            out.activate(first, own, shared);
        }
        if own > 0 || shared > 0 {
            out.activate(spell, own, shared);
        } else {
            out.hide_gcd();
        }
        out
    }

    fn activate(&mut self, spell: u32, own: u32, shared: u32) {
        self.active_spell = Some(spell);
        self.legs.base[..2].copy_from_slice(&[own, shared]);
        // The item's times replace a running leg's length too.
        if let Some(leg) = &mut self.legs.own {
            leg.duration = own;
        }
        if let Some(leg) = &mut self.legs.category {
            leg.duration = shared;
        }
    }

    fn hide_gcd(&mut self) {
        self.legs.base[2] = 0;
        self.legs.gcd_category_id = 0;
        if let Some(leg) = &mut self.legs.gcd {
            leg.duration = 0;
        }
    }

    fn remaining(&self) -> u32 {
        [self.legs.own, self.legs.category, self.legs.gcd]
            .into_iter()
            .flatten()
            .map(|leg| leg.remaining)
            .max()
            .unwrap_or(0)
    }

    /// The item's block with the longest time left, a later one on a tie.
    fn item(lua: &Lua, item: u32) -> Self {
        let Some(blocks) = blocks(lua, item) else {
            return Self::default();
        };
        (0..5)
            .filter(|&at| blocks[at].0 != 0)
            .map(|at| Self::block(lua, item, &blocks, at))
            .max_by_key(Self::remaining)
            .unwrap_or_default()
    }

    fn table(&self, lua: &Lua) -> mlua::Result<Table> {
        let table = result_table(lua, "cooldown", "", false)?;
        let legs = [
            (
                self.legs.own,
                "individualStartS",
                "individualDurationMs",
                "individualRemainingMs",
                "isOnIndividualCooldown",
            ),
            (
                self.legs.category,
                "categoryStartS",
                "categoryDurationMs",
                "categoryRemainingMs",
                "isOnCategoryCooldown",
            ),
            (
                self.legs.gcd,
                "gcdCategoryStartS",
                "gcdCategoryDurationMs",
                "gcdCategoryRemainingMs",
                "isOnGcdCategoryCooldown",
            ),
        ];
        let running = legs.iter().any(|leg| leg.0.is_some());
        table.raw_set("isOnCooldown", i32::from(running))?;
        table.raw_set("cooldownRemainingMs", self.remaining())?;
        table.raw_set("itemId", self.item)?;
        table.raw_set("itemHasActiveSpell", i32::from(self.active_spell.is_some()))?;
        table.raw_set("itemActiveSpellId", self.active_spell.unwrap_or(0))?;
        table.raw_set("categoryId", self.legs.category_id)?;
        table.raw_set("gcdCategoryId", self.legs.gcd_category_id)?;
        for ((leg, start, duration, remaining, on), base) in legs.into_iter().zip(self.legs.base) {
            let shown = leg.unwrap_or(Leg {
                duration: base,
                ..Default::default()
            });
            table.raw_set(start, shown.start as f64 / 1000.0)?;
            table.raw_set(duration, shown.duration)?;
            table.raw_set(remaining, shown.remaining)?;
            table.raw_set(on, i32::from(leg.is_some()))?;
        }
        Ok(table)
    }
}

fn install_cooldowns(lua: &Lua) -> mlua::Result<()> {
    let globals = lua.globals();
    globals.set(
        "GetSpellIdCooldown",
        lua.create_function(|lua, spell: Value| {
            let spell = id(lua, &spell, "Usage: GetSpellCooldown(spellId)")?;
            Detail::spell(lua, spell).table(lua)
        })?,
    )?;
    globals.set(
        "GetItemIdCooldown",
        lua.create_function(|lua, item: Value| {
            if integer(lua, &item)?.is_none() && matches!(item, Value::String(_)) {
                return usage("Item name lookup not yet implemented");
            }
            const USAGE: &str = "Usage: GetItemCooldown(itemId) or GetItemCooldown(itemName)";
            Detail::item(lua, id(lua, &item, USAGE)?).table(lua)
        })?,
    )?;
    // A trinket not worn is looked up by its ID, or by its name among everything held.
    globals.set(
        "GetTrinketCooldown",
        lua.create_function(|lua, which: Value| {
            let slot = trinket_slot(integer(lua, &which)?);
            let wanted = Wanted::read(lua, &which, "Usage: GetTrinketCooldown(slot|itemIdOrName)")?;
            let Some(item) = worn_trinket(lua, slot, &wanted) else {
                return Ok(Value::Integer(-1));
            };
            let item = match (item, &wanted) {
                (Some(item), _) => item.entry,
                (None, _) if slot.is_some() => 0,
                (None, Wanted::Id(id)) => *id,
                (None, Wanted::Name(_)) => find(lua, &wanted).map_or(0, |f| f.item.entry),
            };
            Detail::item(lua, item).table(lua).map(Value::Table)
        })?,
    )
}

pub fn install(lua: &Lua) -> mlua::Result<()> {
    install_worn(lua)?;
    install_bags(lua)?;
    install_uses(lua)?;
    install_trinkets(lua)?;
    install_cooldowns(lua)
}

#[cfg(test)]
#[path = "nampower_items_tests.rs"]
mod tests;
