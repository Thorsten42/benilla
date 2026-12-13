//! ClassicAPI's item type getters: an item class's name, a subclass's name and whether its items
//! carry an inventory type, the inventory types' `INVTYPE_*` keys and names, and an enchantment's
//! name and effects.
//!
//! Follows ClassicAPI's `item/TypeInfo.cpp` and `item/EnchantInfo.cpp`.

use std::collections::HashMap;
use std::rc::Rc;

use mlua::{Lua, MultiValue, Table, Value};

use crate::creature::{locale_slot, localized, number, rows_as_stored};

/// `ItemSubClass.dbc`'s `Flags` bit: the subclass's items carry an inventory type.
const USES_INVTYPE: u32 = 0x200;

/// The inventory types' global string keys, 0 to 28; 0 names none.
const INVTYPE_KEYS: [&str; 29] = [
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
];

/// One `ItemSubClass.dbc` row: the verbose name, the short one and the flags.
#[derive(Clone, Debug, Default)]
struct SubClass {
    class: u32,
    subclass: u32,
    verbose: String,
    name: String,
    flags: u32,
}

/// One `SpellItemEnchantment.dbc` row: the name and the three effects `(type, amount, arg)`.
#[derive(Clone, Debug, Default)]
struct Enchant {
    name: String,
    effects: [(i32, i32, i32); 3],
}

/// `ItemClass.dbc`'s names, `ItemSubClass.dbc`'s rows in file order and the named
/// `SpellItemEnchantment.dbc` rows.
#[derive(Clone, Debug, Default)]
pub struct Catalog {
    classes: HashMap<u32, String>,
    subclasses: Vec<SubClass>,
    enchants: HashMap<u32, Enchant>,
}

impl Catalog {
    /// Reads both tables for `locale`; a table the install lacks leaves its getter with no rows.
    pub fn read(
        read: &dyn Fn(&str) -> Option<Vec<u8>>,
        locale: &str,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let slot = locale_slot(locale);
        let mut catalog = Self::default();
        if let Ok(rows) = rows_as_stored(read, "ItemClass") {
            for row in rows.records() {
                let name = localized(&rows, row, 3, slot)?;
                if !name.is_empty() {
                    catalog.classes.insert(number(row, 0)?, name);
                }
            }
        }
        if let Ok(rows) = rows_as_stored(read, "ItemSubClass") {
            for row in rows.records() {
                catalog.subclasses.push(SubClass {
                    class: number(row, 0)?,
                    subclass: number(row, 1)?,
                    flags: number(row, 4)?,
                    name: localized(&rows, row, 10, slot)?,
                    verbose: localized(&rows, row, 19, slot)?,
                });
            }
        }
        if let Ok(rows) = rows_as_stored(read, "SpellItemEnchantment") {
            for row in rows.records() {
                // The client's locale, else the enUS slot.
                let mut name = localized(&rows, row, 13, slot)?;
                if name.is_empty() {
                    name = localized(&rows, row, 13, 0)?;
                }
                if name.is_empty() {
                    continue;
                }
                let signed = |col: usize| -> Result<i32, Box<dyn std::error::Error>> {
                    Ok(number(row, col)? as i32)
                };
                let mut effects = [(0, 0, 0); 3];
                for (i, effect) in effects.iter_mut().enumerate() {
                    *effect = (signed(1 + i)?, signed(4 + i)?, signed(10 + i)?);
                }
                catalog
                    .enchants
                    .insert(number(row, 0)?, Enchant { name, effects });
            }
        }
        Ok(catalog)
    }

    /// Installs the getters.
    pub fn install(&self, lua: &Lua) -> mlua::Result<()> {
        let me = Rc::new(self.clone());
        let globals = lua.globals();
        let items: Table = match globals.get::<Option<Table>>("C_Item")? {
            Some(items) => items,
            None => {
                let items = lua.create_table()?;
                globals.set("C_Item", items.clone())?;
                items
            }
        };
        // `GetItemClassInfo(classID)`: the class's name, nil for none or an empty one.
        let class_info = {
            let me = me.clone();
            lua.create_function(move |lua, id: Value| {
                let Some(id) = lua.coerce_number(id)? else {
                    return Err(mlua::Error::runtime("Usage: GetItemClassInfo(classID)"));
                };
                Ok(me.classes.get(&(id as i64 as u32)).cloned())
            })?
        };
        globals.set("GetItemClassInfo", class_info.clone())?;
        items.set("GetItemClassInfo", class_info)?;
        // `GetItemSubClassInfo(classID, subClassID)`: the first row of the pair, its verbose
        // name else its short one, and whether its items carry an inventory type; nil for none.
        let sub_info = {
            let me = me.clone();
            lua.create_function(move |lua, (class, subclass): (Value, Value)| {
                let usage = || {
                    mlua::Error::runtime("Usage: C_Item.GetItemSubClassInfo(classID, subClassID)")
                };
                let class = lua.coerce_number(class)?.ok_or_else(usage)? as i64 as u32;
                let subclass = lua.coerce_number(subclass)?.ok_or_else(usage)? as i64 as u32;
                let Some(row) = me
                    .subclasses
                    .iter()
                    .find(|r| r.class == class && r.subclass == subclass)
                else {
                    return Ok(MultiValue::from_vec(vec![Value::Nil]));
                };
                let name = if row.verbose.is_empty() {
                    &row.name
                } else {
                    &row.verbose
                };
                Ok(MultiValue::from_vec(vec![
                    Value::String(lua.create_string(name)?),
                    Value::Boolean(row.flags & USES_INVTYPE != 0),
                ]))
            })?
        };
        globals.set("GetItemSubClassInfo", sub_info.clone())?;
        items.set("GetItemSubClassInfo", sub_info)?;
        // `C_Item.GetItemInventorySlotKey(inventorySlot)`: the type's `INVTYPE_*` key, nil for 0
        // or out of range.
        items.set(
            "GetItemInventorySlotKey",
            lua.create_function(|lua, slot: Value| {
                let usage = "Usage: C_Item.GetItemInventorySlotKey(inventorySlot)";
                Ok(invtype_key(lua, slot, usage)?.map(str::to_owned))
            })?,
        )?;
        // `C_Item.GetItemInventorySlotInfo(inventorySlot)`: the key's global string, the key
        // itself when the global is missing.
        items.set(
            "GetItemInventorySlotInfo",
            lua.create_function(|lua, slot: Value| {
                let usage = "Usage: C_Item.GetItemInventorySlotInfo(inventorySlot)";
                let Some(key) = invtype_key(lua, slot, usage)? else {
                    return Ok(None);
                };
                Ok(Some(match lua.globals().get::<Value>(key)? {
                    Value::String(text) => text.to_string_lossy(),
                    _ => key.to_owned(),
                }))
            })?,
        )?;
        // `C_Item.GetEnchantInfo(enchantID)`: `{enchantID, name, effects = {{type, amount, arg}},
        // spellID}`, the effects of type 0 left out, `spellID` the first spell effect's (types 1,
        // 3 and 7) nonzero arg; nil for a non-number, no row or an unnamed one.
        items.set(
            "GetEnchantInfo",
            lua.create_function(move |lua, id: Value| {
                let id = match id {
                    Value::Integer(_) | Value::Number(_) | Value::String(_) => {
                        lua.coerce_number(id)?
                    }
                    _ => None,
                };
                let Some(id) = id.map(|n| n as i64).filter(|n| *n > 0) else {
                    return Ok(None);
                };
                let Some(row) = me.enchants.get(&(id as u32)) else {
                    return Ok(None);
                };
                let info = lua.create_table()?;
                info.set("enchantID", id)?;
                info.set("name", row.name.as_str())?;
                let effects = lua.create_table()?;
                let mut spell = 0;
                for &(kind, amount, arg) in row.effects.iter().filter(|e| e.0 != 0) {
                    if spell == 0 && matches!(kind, 1 | 3 | 7) && arg != 0 {
                        spell = arg;
                    }
                    let effect = lua.create_table()?;
                    effect.set("type", kind)?;
                    effect.set("amount", amount)?;
                    effect.set("arg", arg)?;
                    effects.raw_push(effect)?;
                }
                info.set("effects", effects)?;
                if spell != 0 {
                    info.set("spellID", spell)?;
                }
                Ok(Some(info))
            })?,
        )?;
        Ok(())
    }
}

/// The `INVTYPE_*` key of argument `slot`, truncated; `usage` for a non-number, `None` for 0 or
/// out of range.
fn invtype_key(lua: &Lua, slot: Value, usage: &str) -> mlua::Result<Option<&'static str>> {
    let Some(slot) = lua.coerce_number(slot)? else {
        return Err(mlua::Error::runtime(usage));
    };
    Ok(usize::try_from(slot as i64)
        .ok()
        .and_then(|i| INVTYPE_KEYS.get(i))
        .copied()
        .filter(|key| !key.is_empty()))
}
