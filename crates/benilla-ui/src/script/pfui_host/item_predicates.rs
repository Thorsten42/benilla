//! ClassicAPI's item questions by ID, link or carried name: consumable, the item cast in flight,
//! helpful or harmful use, usable now, in range, dual wielding, the pickup by argument, and the
//! stat sums.
//!
//! Follows ClassicAPI's `item/Consumable.cpp`, `item/Current.cpp`, `item/Spell.cpp`,
//! `item/Usable.cpp`, `item/InRange.cpp`, `item/Equipment.cpp`, `item/Pickup.cpp` and
//! `item/Stats.cpp`.

use mlua::{Function, Lua, MultiValue, Table, Value};

use super::{cached, id, Model};
use crate::script::pfui_host::spell_state::{ItemConsumableQuery, ItemStatsQuery};
use crate::script::pfui_host::ItemUsableQuery;

/// The off-hand slot and item class Weapon.
const INVSLOT_OFFHAND: usize = 17;
const CLASS_WEAPON: u32 = 2;

/// `Item::Arg::Resolve`'s name: a string that names no ID.
fn arg_name(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.to_string_lossy().to_string()),
        _ => None,
    }
}

/// `Item::Location::IDForArg(…, INVMGR_SEARCH_BANK)`: the ID an argument names, else the first
/// carried item, the bank too, whose name it is.
fn id_for_arg(lua: &Lua, value: Value) -> mlua::Result<Option<u32>> {
    let name = arg_name(&value);
    Ok(id(lua, value)?.or_else(|| name.and_then(|name| super::carried_id_by_name(lua, &name))))
}

/// `OnUseSpellIDForItemID`: the record's first on-use spell, peeked; 0 for none.
fn use_spell(lua: &Lua, id: Option<u32>) -> u32 {
    cached(lua, id, false)
        .and_then(|record| record.use_spell)
        .unwrap_or(0)
}

/// 1 or nil, `PushFlag`.
fn flag(value: bool) -> Value {
    if value {
        Value::Integer(1)
    } else {
        Value::Nil
    }
}

/// A `C_Spell` function, called with `args`.
fn c_spell<R: mlua::FromLuaMulti>(
    lua: &Lua,
    name: &str,
    args: impl mlua::IntoLuaMulti,
) -> mlua::Result<R> {
    lua.globals()
        .get::<Table>("C_Spell")?
        .get::<Function>(name)?
        .call(args)
}

/// `ComputeUsability`: `(usable, noMana)` for an item ID, `(false, false)` with no player, an
/// uncached record or none carried.
fn usability(lua: &Lua, id: Option<u32>) -> mlua::Result<(bool, bool)> {
    let Some(id) = id else {
        return Ok((false, false));
    };
    if cached(lua, Some(id), false).is_none() {
        return Ok((false, false));
    }
    // `C_Item.GetItemCount`: the DLL registers no global of that name.
    let count: f64 = lua
        .globals()
        .get::<Table>("C_Item")?
        .get::<Function>("GetItemCount")?
        .call::<Option<f64>>(id)?
        .unwrap_or(0.0);
    if count <= 0.0 {
        return Ok((false, false));
    }
    Ok(crate::script::live::ask(lua, &ItemUsableQuery(id, count as u32)).unwrap_or((false, false)))
}

/// `PushAccumTable`: the sums into `table` (a new one when not a table); nothing while a record
/// is not cached or with no host to ask.
fn stats_table(lua: &Lua, query: ItemStatsQuery, table: Value) -> mlua::Result<Option<Table>> {
    let Some((sums, dps)) = crate::script::live::ask(lua, &query).flatten() else {
        return Ok(None);
    };
    let table = match table {
        Value::Table(table) => table,
        _ => lua.create_table()?,
    };
    for (key, value) in sums {
        table.set(key, value)?;
    }
    if dps.abs() > 1e-6 {
        table.set("ITEM_MOD_DAMAGE_PER_SECOND_SHORT", dps)?;
    }
    Ok(Some(table))
}

pub(super) fn install(lua: &Lua, api: &Table) -> mlua::Result<()> {
    let globals = lua.globals();
    // Ammo, thrown weapons, and items whose use spell spends charges or takes reagents; the
    // record peeked, never asked for.
    let consumable = |lua: &Lua, item: Value| -> mlua::Result<bool> {
        let Some(id) = id_for_arg(lua, item)? else {
            return Ok(false);
        };
        Ok(crate::script::live::ask(lua, &ItemConsumableQuery(id))
            .flatten()
            .unwrap_or(false))
    };
    globals.set(
        "IsConsumableItem",
        lua.create_function(move |lua, item: Value| Ok(flag(consumable(lua, item)?)))?,
    )?;
    api.set(
        "IsConsumableItem",
        lua.create_function(move |lua, item: Value| consumable(lua, item))?,
    )?;
    // The item the cast in flight came from is this one.
    globals.set(
        "IsCurrentItem",
        lua.create_function(|lua, item: Value| {
            let id = id_for_arg(lua, item)?;
            let current = crate::script::action::cast_view(lua).item;
            Ok(flag(id.is_some() && id == current))
        })?,
    )?;
    // The use spell's targets, as `IsSpellHelpful` and `IsSpellHarmful` read them.
    for (name, test) in [
        ("IsHelpfulItem", "IsSpellHelpful"),
        ("IsHarmfulItem", "IsSpellHarmful"),
    ] {
        globals.set(
            name,
            lua.create_function(move |lua, item: Value| {
                let spell = use_spell(lua, id_for_arg(lua, item)?);
                Ok(flag(spell != 0 && c_spell::<bool>(lua, test, spell)?))
            })?,
        )?;
    }
    // By ID or link alone: the action bar's item gate, with the count carried.
    globals.set(
        "IsUsableItem",
        lua.create_function(|lua, item: Value| {
            let (usable, no_mana) = usability(lua, id(lua, item)?)?;
            Ok(MultiValue::from_vec(vec![flag(usable), flag(no_mana)]))
        })?,
    )?;
    api.set(
        "IsUsableItem",
        lua.create_function(|lua, item: Value| usability(lua, id(lua, item)?))?,
    )?;
    // The use spell has a range, as `SpellHasRange` reads it.
    let has_range = |lua: &Lua, item: Value| -> mlua::Result<bool> {
        let spell = use_spell(lua, id(lua, item)?);
        Ok(spell != 0
            && super::super::spell_state::spell_reach(lua, spell).is_some_and(|r| r.has_range))
    };
    globals.set(
        "ItemHasRange",
        lua.create_function(move |lua, item: Value| Ok(flag(has_range(lua, item)?)))?,
    )?;
    api.set(
        "ItemHasRange",
        lua.create_function(move |lua, item: Value| has_range(lua, item))?,
    )?;
    // The use spell against a unit, as `C_Spell.IsSpellInRange` measures it: nil with no ranged
    // use spell, no unit or no answer.
    api.set(
        "IsItemInRange",
        lua.create_function(|lua, (item, unit): (Value, Value)| {
            let spell = use_spell(lua, id(lua, item)?);
            if spell == 0
                || !matches!(
                    unit,
                    Value::String(_) | Value::Integer(_) | Value::Number(_)
                )
            {
                return Ok(Value::Nil);
            }
            c_spell::<Value>(lua, "IsSpellInRange", (spell, unit))
        })?,
    )?;
    // `item/Stats.cpp`: the record's stats, its equip spells' and its random suffix's, under the
    // global string keys, plus `ITEM_MOD_DAMAGE_PER_SECOND_SHORT`; the delta subtracts the
    // second item. Written into the table argument when one is given; nothing while a record is
    // not cached (none is asked for).
    api.set(
        "GetItemStats",
        lua.create_function(|lua, (item, table): (Value, Value)| {
            let suffix = super::arg_suffix(&item);
            let id = id(lua, item)?;
            let (Some(id), true) = (id, matches!(table, Value::Nil | Value::Table(_))) else {
                return Err(mlua::Error::runtime(
                    "Usage: C_Item.GetItemStats(itemLink[, statTable])",
                ));
            };
            stats_table(lua, ItemStatsQuery((id, suffix), None), table)
        })?,
    )?;
    api.set(
        "GetItemStatDelta",
        lua.create_function(|lua, (first, second, table): (Value, Value, Value)| {
            let (suffix1, suffix2) = (super::arg_suffix(&first), super::arg_suffix(&second));
            let (id1, id2) = (id(lua, first)?, id(lua, second)?);
            let (Some(id1), Some(id2), true) =
                (id1, id2, matches!(table, Value::Nil | Value::Table(_)))
            else {
                return Err(mlua::Error::runtime(
                    "Usage: C_Item.GetItemStatDelta(itemLink1, itemLink2[, statTable])",
                ));
            };
            stats_table(
                lua,
                ItemStatsQuery((id1, suffix1), Some((id2, suffix2))),
                table,
            )
        })?,
    )?;
    // A weapon in the off hand, its record peeked, and Dual Wield known.
    globals.set(
        "IsDualWielding",
        lua.create_function(|lua, ()| {
            let offhand = {
                let model = lua.app_data_ref::<Model>().expect("model");
                crate::script::worn::worn_slot(lua, &model, INVSLOT_OFFHAND)
                    .map(|view| view.item_id)
                    .filter(|id| *id != 0)
            };
            let weapon = cached(lua, offhand, false).is_some_and(|r| r.class == CLASS_WEAPON);
            Ok(weapon
                && lua
                    .globals()
                    .get::<Function>("CanDualWield")?
                    .call::<bool>(())?)
        })?,
    )?;
    // The first match, worn slots first, then bags 0-4, onto the cursor as the stock pickups
    // put it there; nothing when none matches.
    api.set(
        "PickupItem",
        lua.create_function(|lua, item: Value| match find_by_arg(lua, item)?.place {
            Some(Place::Worn(slot, _)) => lua
                .globals()
                .get::<Function>("PickupInventoryItem")?
                .call::<()>(slot),
            Some(Place::Bag(bag, slot, _)) => lua
                .globals()
                .get::<Function>("PickupContainerItem")?
                .call::<()>((bag, slot)),
            None => Ok(()),
        })?,
    )?;
    Ok(())
}

/// Where `FindByArg` found a carried item: a worn slot (1-19) or a bag slot (bags 0-4), with the
/// item's ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::script::pfui_host) enum Place {
    Worn(u32, u32),
    Bag(i64, u32, u32),
}

/// `FindByArg`'s answer: the first carried match, and the ID the argument names itself (a number,
/// an `item:` string or a link; `None` for a name).
pub(in crate::script::pfui_host) struct FoundArg {
    pub place: Option<Place>,
    pub explicit: Option<u32>,
}

/// `Item::Location::FindByArg`: the item an ID, an `item:` string, a link or a name names, worn
/// slots first, then bags 0-4 in order.
pub(in crate::script::pfui_host) fn find_by_arg(lua: &Lua, item: Value) -> mlua::Result<FoundArg> {
    let name = arg_name(&item).filter(|_| id(lua, item.clone()).ok().flatten().is_none());
    let wanted = id(lua, item)?;
    if wanted.is_none() && name.is_none() {
        return Ok(FoundArg {
            place: None,
            explicit: None,
        });
    }
    let matches = |item_id: u32| {
        wanted.map_or_else(
            || {
                name.as_deref().is_some_and(|name| {
                    cached(lua, Some(item_id), false)
                        .is_some_and(|r| r.name.eq_ignore_ascii_case(name))
                })
            },
            |id| id == item_id,
        )
    };
    let model = lua.app_data_ref::<Model>().expect("model");
    let worn = (1..=19).find_map(|slot| {
        crate::script::worn::worn_slot(lua, &model, slot)
            .filter(|view| view.item_id != 0 && matches(view.item_id))
            .map(|view| Place::Worn(slot as u32, view.item_id))
    });
    let place = worn.or_else(|| {
        crate::script::held::bag_items(lua, &model)
            .into_iter()
            .filter(|(bag, _, item)| (0..=4).contains(bag) && matches(item.item_id))
            .min_by_key(|(bag, slot, _)| (*bag, *slot))
            .map(|(bag, slot, item)| Place::Bag(bag, slot, item.item_id))
    });
    Ok(FoundArg {
        place,
        explicit: wanted,
    })
}
