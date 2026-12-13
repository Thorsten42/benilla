//! The glue screen's character order: `SaveCharacterOrder(translationTable)`, whose entry i is
//! the 1-based roster index of the character shown at position i and which saves nothing unless
//! every roster entry has a valid index (nor an empty roster); and the earlier name-keyed pair,
//! `GetSavedCharacterOrder` (always "", the order now applies before the roster loads) and
//! `SetSavedCharacterOrder(realm, names)` (names joined by "|", the rest in roster order). The
//! host keeps the order per realm and sorts the next character list by it.
//!
//! Follows ClassicAPI's `charlist/Order.cpp`.

use mlua::{Lua, Value};

use crate::script::GlueRequest;

fn save(lua: &Lua, order: &[usize]) {
    let roster = crate::script::glue_select::roster_entries(lua);
    let guids = order
        .iter()
        .filter_map(|&i| roster.get(i).map(|e| e.0))
        .collect();
    crate::script::glue_core::queue(lua, GlueRequest::SaveCharacterOrder(guids));
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    g.set(
        "SaveCharacterOrder",
        lua.create_function(|lua, table: Value| {
            let Value::Table(table) = table else {
                return Err(mlua::Error::runtime("Usage: SaveCharacterOrder(table)"));
            };
            let count = crate::script::glue_select::roster_entries(lua).len();
            if count == 0 {
                return Ok(());
            }
            let mut order = Vec::with_capacity(count);
            for i in 1..=count {
                let index = match table.raw_get::<Value>(i)? {
                    v @ (Value::Integer(_) | Value::Number(_) | Value::String(_)) => {
                        lua.coerce_number(v)?.map_or(-1, |n| n as i64 - 1)
                    }
                    _ => -1,
                };
                match usize::try_from(index) {
                    Ok(index) if index < count => order.push(index),
                    _ => break,
                }
            }
            if order.len() == count {
                save(lua, &order);
            }
            Ok(())
        })?,
    )?;
    g.set(
        "GetSavedCharacterOrder",
        lua.create_function(|_, _: mlua::MultiValue| Ok(""))?,
    )?;
    g.set(
        "SetSavedCharacterOrder",
        lua.create_function(|lua, (_realm, names): (Value, Value)| {
            let names = match names {
                Value::String(s) => s.to_string_lossy(),
                Value::Integer(n) => n.to_string(),
                Value::Number(n) => crate::script::binding_abi::lua_number_text(n),
                _ => return Ok(()),
            };
            let roster = crate::script::glue_select::roster_entries(lua);
            if names.is_empty() || roster.is_empty() {
                return Ok(());
            }
            let mut claimed = vec![false; roster.len()];
            let mut order = Vec::with_capacity(roster.len());
            for name in names.split('|') {
                if let Some(i) = (0..roster.len()).find(|&i| !claimed[i] && roster[i].1 == name) {
                    claimed[i] = true;
                    order.push(i);
                }
            }
            order.extend((0..roster.len()).filter(|&i| !claimed[i]));
            save(lua, &order);
            Ok(())
        })?,
    )?;
    Ok(())
}
