//! Item targets for the spell waiting for a target. `SpellCanTargetItem()` is the targeting
//! word's item half (`TargetingWantsItem`, `0x6e6330`). `SpellTargetItem(item)` does nothing
//! unless that half is up; an argument neither a number nor a string raises the usage error;
//! otherwise the first carried item the argument names (`Item::Arg::Resolve`: an ID, an `item:`
//! string or link, else a name matched against the item's name with its suffix, any case) goes to
//! the bag click's validator (`0x495d60` with no confirm), as a click on its slot hands it over.
//! The walk is the inventory's (`0x6223f0` with no flags): the equipment, each equipped bag
//! followed by its contents, the backpack, the keyring; a broken item that is not wrapped and an
//! item with `ITEM_FIELD_FLAGS & 0x10` are passed over.
//!
//! The enchant item context: `C_Spell.GetTargetSpellID()` is the spell waiting for its target, 0
//! for none; `C_Spell.TargetSpellIsEnchanting()` is whether that spell wants an item and has an
//! `ENCHANT_ITEM` (53) or `ENCHANT_ITEM_TEMPORARY` (54) effect;
//! `C_Item.DoesItemMatchTargetEnchantingSpell(itemLocation)` runs the validator's enchant checks
//! (`0x495df7`-`0x495e6e`) on the location's item, its cached record read without asking (an
//! uncached one reads zeros): a charter is refused, a subclass mask needs the spell's item class
//! and the subclass bit, an inventory type mask the type bit. Then, as the 1.60.1 client does and
//! 1.12 leaves to the server, a permanent enchant's lowest item level. Once a frame the spell waiting for
//! an item is compared with the last one seen: a change, to none included, raises
//! `UPDATE_SPELL_TARGET_ITEM_CONTEXT`, then `ENCHANT_SPELL_SELECTED` when the new one enchants; a
//! frame on which the word is up with no spell read yet is no change.
//!
//! Follows ClassicAPI's `spell/TargetItem.cpp`.
// Deviation: the inventory walk also skips an item whose object has bit 0 of `[item+0xe4]` set;
// the layer reads no such state of an item object, so no item is passed over for it.

use std::collections::BTreeMap;

use mlua::{Lua, Table, Value};

use crate::script::protected::{self, Tag};
use crate::script::{ItemPick, Model, ScriptCall, EQUIPMENT_BAG};

/// `ITEM_FLAG_CHARTER` in the record's flags.
const ITEM_FLAG_CHARTER: u32 = 0x2000;
/// `ITEM_FIELD_FLAGS`: wrapped, and the flag the walk passes an item over for.
const FIELD_WRAPPED: u32 = 0x8;
const FIELD_SKIPPED: u32 = 0x10;
/// The keyring's container ID.
const KEYRING: i64 = -2;

/// What an enchanting spell's item must be (`Spell.dbc` columns 58-60).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EnchantTarget {
    /// `EquippedItemClass`, -1 for any.
    pub class: i32,
    pub subclass_mask: u32,
    pub inventory_type_mask: u32,
    /// The lowest item level a permanent enchant (53) goes on, its `BaseLevel`; 0 for a temporary
    /// one, whose level is the caster's.
    pub item_level: u32,
}

/// The spells with an enchant effect, by ID.
struct EnchantSpells(BTreeMap<u32, EnchantTarget>);

/// The spell last seen waiting for an item, 0 for none.
#[derive(Default)]
struct LastItemSpell(u32);

/// `TargetingWantsItem` at the call.
fn wants_item(lua: &Lua) -> bool {
    let model = lua.app_data_ref::<Model>().expect("model");
    crate::script::cursor::targeting_wants(lua, &model).item
}

/// The spell waiting for its target, 0 for none.
fn target_spell(lua: &Lua) -> u32 {
    crate::script::action::cast_view(lua).targeting.unwrap_or(0)
}

/// `EnchantingRecord`: the waiting spell's enchant requirements while it wants an item and has an
/// enchant effect.
fn enchanting(lua: &Lua) -> Option<EnchantTarget> {
    if !wants_item(lua) {
        return None;
    }
    let spell = target_spell(lua);
    lua.app_data_ref::<EnchantSpells>()?.0.get(&spell).copied()
}

/// `ItemMatches`: the enchant checks on item `item_id`'s cached record, zeros for an uncached one.
fn item_matches(lua: &Lua, target: EnchantTarget, item_id: u32) -> bool {
    let model = lua.app_data_ref::<Model>().expect("model");
    let (flags, class, subclass, inventory_type, item_level) = model
        .item_templates
        .get(&item_id)
        .map_or((0, 0, 0, 0, 0), |item| {
            (
                item.flags,
                item.class,
                item.subclass,
                item.inventory_type,
                item.item_level,
            )
        });
    if flags & ITEM_FLAG_CHARTER != 0 {
        return false;
    }
    if target.subclass_mask != 0
        && (class != target.class as u32 || target.subclass_mask & (1 << (subclass & 0x1f)) == 0)
    {
        return false;
    }
    if target.inventory_type_mask != 0
        && target.inventory_type_mask & (1 << (inventory_type & 0x1f)) == 0
    {
        return false;
    }
    item_level >= target.item_level
}

/// One carried item as the walk reaches it.
struct Carried {
    bag: i64,
    slot: u32,
    item_id: u32,
    link: Option<String>,
    durability: Option<(u32, u32)>,
    flags: u32,
}

impl Carried {
    /// The walk's skips: a broken item that is not wrapped, and the flag `0x10`.
    fn passed_over(&self) -> bool {
        self.flags & FIELD_SKIPPED != 0
            || (self.flags & FIELD_WRAPPED == 0
                && self
                    .durability
                    .is_some_and(|(now, max)| max > 0 && now == 0))
    }
}

/// The inventory walk's order: equipment slots 1-19, each equipped bag (slots 20-23) followed by
/// its contents, the backpack, the keyring.
fn carried(lua: &Lua, model: &Model) -> Vec<Carried> {
    let worn = |slot: u32| {
        crate::script::worn::worn_slot(lua, model, slot as usize)
            .filter(|view| view.item_id != 0)
            .map(|view| Carried {
                bag: EQUIPMENT_BAG,
                slot,
                item_id: view.item_id,
                link: view.link,
                durability: view.durability,
                flags: view.flags,
            })
    };
    let held = crate::script::held::bag_items(lua, model);
    let contents = |bag: i64| {
        held.iter()
            .filter(move |(b, _, _)| *b == bag)
            .map(|(bag, slot, item)| Carried {
                bag: *bag,
                slot: *slot,
                item_id: item.item_id,
                link: item.link.clone(),
                durability: item.durability,
                flags: item.flags,
            })
    };
    let mut out: Vec<Carried> = (1..=19).filter_map(worn).collect();
    for bag in 1..=4 {
        out.extend(worn(19 + bag as u32));
        out.extend(contents(bag));
    }
    out.extend(contents(0));
    out.extend(contents(KEYRING));
    out
}

/// The name inside a link's `|h[…]|h`.
fn link_name(link: &str) -> Option<&str> {
    let (_, rest) = link.split_once("|h[")?;
    rest.split_once("]|h").map(|(name, _)| name)
}

/// `Item::Arg::Resolve`'s name half: a string that names no ID.
fn arg_name(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.to_string_lossy()).filter(|name| !name.is_empty()),
        _ => None,
    }
}

fn spell_target_item(lua: &Lua, value: Value) -> mlua::Result<()> {
    if !wants_item(lua) {
        return Ok(());
    }
    // `lua_isnumber` or `lua_isstring`: a number or a string.
    if !matches!(
        value,
        Value::Integer(_) | Value::Number(_) | Value::String(_)
    ) {
        return Err(mlua::Error::runtime(
            "Usage: SpellTargetItem(itemID|\"name\"|\"itemlink\")",
        ));
    }
    let id = super::items::item_id(lua, value.clone())?;
    let name = if id.is_none() { arg_name(&value) } else { None };
    if id.is_none() && name.is_none() {
        return Ok(());
    }
    let found = {
        let model = lua.app_data_ref::<Model>().expect("model");
        carried(lua, &model)
            .into_iter()
            .filter(|item| item.item_id != 0 && !item.passed_over())
            .find(|item| match (id, name.as_deref()) {
                (Some(id), _) => item.item_id == id,
                (None, Some(name)) => item
                    .link
                    .as_deref()
                    .and_then(link_name)
                    .is_some_and(|own| own.eq_ignore_ascii_case(name)),
                (None, None) => false,
            })
            .map(|item| (item.bag, item.slot))
    };
    let Some((bag, slot)) = found else {
        return Ok(());
    };
    // The validator's bind (`0x6e5b40`) asks the gate's tag 2, as for a click.
    let may_cast = protected::gate(lua, Tag::CAST);
    crate::script::calls::submit(
        lua,
        ScriptCall::PickItem(ItemPick {
            bag,
            slot,
            may_cast,
        }),
    )
}

/// Installs the calls, with the spells that enchant.
pub fn install(lua: &Lua, spells: BTreeMap<u32, EnchantTarget>) -> mlua::Result<()> {
    lua.set_app_data(EnchantSpells(spells));
    lua.set_app_data(LastItemSpell::default());
    let globals = lua.globals();
    globals.set(
        "SpellCanTargetItem",
        lua.create_function(|lua, ()| Ok(wants_item(lua)))?,
    )?;
    globals.set(
        "SpellTargetItem",
        lua.create_function(|lua, value: Value| spell_target_item(lua, value))?,
    )?;
    let spell: Table = globals.get("C_Spell")?;
    spell.set(
        "TargetSpellIsEnchanting",
        lua.create_function(|lua, ()| Ok(enchanting(lua).is_some()))?,
    )?;
    spell.set(
        "GetTargetSpellID",
        lua.create_function(|lua, ()| Ok(target_spell(lua)))?,
    )?;
    // `C_Item` is the layer's ([`super::items`]); a VM without it gets the spell's half only.
    let Value::Table(item) = globals.get::<Value>("C_Item")? else {
        return Ok(());
    };
    item.set(
        "DoesItemMatchTargetEnchantingSpell",
        lua.create_function(|lua, location: Value| {
            if !matches!(location, Value::Table(_) | Value::String(_)) {
                return Err(mlua::Error::runtime(
                    "Usage: C_Item.DoesItemMatchTargetEnchantingSpell(itemLocation)",
                ));
            }
            let Some(target) = enchanting(lua) else {
                return Ok(false);
            };
            let item =
                super::items::located_item(lua, "DoesItemMatchTargetEnchantingSpell", &location)?;
            Ok(item.is_some_and(|item| item_matches(lua, target, item)))
        })?,
    )
}

/// `PollItemTarget`, once a frame at the world tick.
pub fn frame(lua: &Lua) {
    if lua.app_data_ref::<LastItemSpell>().is_none() {
        return;
    }
    let mut spell = 0;
    if wants_item(lua) {
        spell = target_spell(lua);
        if spell == 0 {
            return;
        }
    }
    {
        let mut last = lua.app_data_mut::<LastItemSpell>().expect("installed");
        if last.0 == spell {
            return;
        }
        last.0 = spell;
    }
    super::fire_pfui_event(lua, "UPDATE_SPELL_TARGET_ITEM_CONTEXT", Vec::new());
    if enchanting(lua).is_some() {
        super::fire_pfui_event(lua, "ENCHANT_SPELL_SELECTED", Vec::new());
    }
}
