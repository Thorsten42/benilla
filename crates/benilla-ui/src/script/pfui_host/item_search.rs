//! The engine half of ClassicAPI's bag search (`benilla-pfui`'s `engine_tail.lua`): the text
//! fold that search text and item names go through, and the cached record fields an item is
//! matched by. Follows ClassicAPI's `container/Search.cpp`.

use super::items;
use mlua::{Lua, MultiValue, Value};

/// Registry key of the table `engine_tail.lua` takes: `fold(text, locale)` and `fields(itemID)`.
pub const ITEM_SEARCH: &str = "benilla.pfui.item_search";

/// 4.3.4's fold buffers hold 512 UTF-16 units (`kFoldCap`).
const FOLD_CAP: usize = 512;

/// 4.3.4's `ToLower` (`0x004E6930`): ASCII, Latin-1 `0xC0..=0xDE`, Œ and Cyrillic.
fn to_lower(c: u16) -> u16 {
    if c.wrapping_sub(u16::from(b'A')) <= 25 || c.wrapping_sub(0xC0) <= 30 {
        return c + 32;
    }
    match c {
        0x152 => 0x153,
        0x410..=0x42F => c + 32,
        0x401 => 0x451,
        _ => c,
    }
}

/// The accent fold of the client's locale; æ, œ and ß become two letters.
fn fold_accent(locale: &str, c: u16, out: &mut Vec<u16>) {
    let pair = |out: &mut Vec<u16>, a: u8, b: u8| {
        out.push(u16::from(a));
        out.push(u16::from(b));
    };
    let c = match locale {
        "frFR" => match c {
            0xE0 | 0xE2 | 0xE4 => u16::from(b'a'),
            0xE6 => return pair(out, b'a', b'e'),
            0xE7 => u16::from(b'c'),
            0xE8..=0xEB => u16::from(b'e'),
            0xEE | 0xEF => u16::from(b'i'),
            0xF2 | 0xF3 | 0xF4 | 0xF6 => u16::from(b'o'),
            0x153 => return pair(out, b'o', b'e'),
            0xF9..=0xFC => u16::from(b'u'),
            _ => c,
        },
        "deDE" if c == 0xDF => return pair(out, b's', b's'),
        "esES" | "esMX" => match c {
            0xE1 => u16::from(b'a'),
            0xE9 => u16::from(b'e'),
            0xED => u16::from(b'i'),
            0xF3 => u16::from(b'o'),
            0xFA | 0xFC => u16::from(b'u'),
            0xF1 => u16::from(b'n'),
            _ => c,
        },
        "ruRU" if c == 0x451 => 0x435,
        _ => c,
    };
    out.push(c);
}

/// `Fold` (4.3.4's `CaseAccentInsensitiveParse`, `0x004E6990`): UTF-16, lowercased, then
/// accent-folded for `locale`, cut where 4.3.4's buffers end.
pub(crate) fn fold(text: &str, locale: &str) -> String {
    let wide: Vec<u16> = text.encode_utf16().take(FOLD_CAP - 1).collect();
    let mut out = Vec::with_capacity(wide.len());
    for &c in wide.iter().take_while(|c| **c != 0) {
        if out.len() + 2 >= FOLD_CAP {
            break;
        }
        fold_accent(locale, to_lower(c), &mut out);
    }
    String::from_utf16_lossy(&out)
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    let engine = lua.create_table()?;
    engine.set(
        "fold",
        lua.create_function(|_, (text, locale): (mlua::String, Option<String>)| {
            Ok(fold(
                &text.to_string_lossy(),
                locale.as_deref().unwrap_or(""),
            ))
        })?,
    )?;
    // `record(itemID)`: nil for an item whose record is not cached (`Item::PeekRecord`, no
    // query sent), else a table of the fields the bag search and `GetContainerItemInfo` read:
    // `shortName` (`ItemSubClass.dbc`'s DisplayName, "" for no row), `subClassFlags`,
    // `invType`, `flags`, `sellPrice`, `quality`, `icon` (nil for no path), `name` and
    // `itemLevel`.
    engine.set(
        "record",
        lua.create_function(|lua, item_id: Value| {
            let Some(item) = items::cached_peek(lua, item_id)? else {
                return Ok(Value::Nil);
            };
            let record = lua.create_table()?;
            record.set("shortName", item.sub_class_display.unwrap_or_default())?;
            record.set("subClassFlags", item.sub_class_flags)?;
            record.set("invType", item.inventory_type)?;
            record.set("flags", item.flags)?;
            record.set("sellPrice", item.sell_price)?;
            record.set("quality", item.quality)?;
            record.set("icon", item.icon.filter(|path| !path.is_empty()))?;
            record.set("name", item.name)?;
            record.set("itemLevel", item.item_level)?;
            Ok(Value::Table(record))
        })?,
    )?;
    // `slot(bag, slot)`: nil for an empty slot, else the item's id, whether it is soulbound and
    // its display name (random suffix included; nil while its record is not cached).
    engine.set(
        "slot",
        lua.create_function(|lua, (bag, slot): (i64, i64)| {
            let Ok(slot) = u32::try_from(slot) else {
                return Ok(MultiValue::new());
            };
            let Some(item) = items::bag_slot(lua, bag, slot) else {
                return Ok(MultiValue::new());
            };
            Ok(MultiValue::from_vec(vec![
                Value::Integer(i64::from(item.0)),
                Value::Boolean(item.1),
                match item.2 {
                    Some(name) => Value::String(lua.create_string(name)?),
                    None => Value::Nil,
                },
            ]))
        })?,
    )?;
    // `text()` / `set_text(folded)`: the search's folded text, kept in the engine until logout
    // as ClassicAPI keeps it, so a `/reload` finds it.
    engine.set(
        "text",
        lua.create_function(|lua, ()| {
            Ok(super::session::with(lua, |text: &mut SearchText| {
                text.0.clone()
            }))
        })?,
    )?;
    engine.set(
        "set_text",
        lua.create_function(|lua, folded: String| {
            super::session::with(lua, |text: &mut SearchText| text.0 = folded);
            Ok(())
        })?,
    )?;
    lua.set_named_registry_value(ITEM_SEARCH, engine)
}

/// The bag search's folded text; empty when no search is set.
#[derive(Default)]
struct SearchText(String);

/// Logout: the search ends with no event.
pub fn clear(lua: &Lua) {
    super::session::with(lua, |text: &mut SearchText| text.0.clear());
}

#[cfg(test)]
mod tests {
    use super::fold;

    #[test]
    fn the_fold_follows_434s_case_and_accent_rules() {
        assert_eq!(fold("Linen CLOTH", "enUS"), "linen cloth");
        assert_eq!(fold("ÉPÉE", "frFR"), "epee");
        assert_eq!(fold("Œuvre", "frFR"), "oeuvre");
        assert_eq!(fold("Straße", "deDE"), "strasse");
        assert_eq!(fold("Straße", "enUS"), "straße");
        assert_eq!(fold("Ñandú", "esES"), "nandu");
        assert_eq!(fold("ЁЛКА", "ruRU"), "елка");
    }
}
