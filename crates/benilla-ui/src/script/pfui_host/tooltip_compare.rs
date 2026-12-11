//! The hyperlink form of the stock compare bindings: the offered item is named by a link, an
//! entry or another tooltip's item, and the worn candidate is chosen by the same walk.
//!
//! Follows ClassicAPI's `tooltip/CompareItem.cpp`.

use super::compare::{equip_slots_for, offered_view, show_worn};
use crate::script::object::frame_handle_of;
use mlua::{Lua, Table, Value};

fn entry(lua: &Lua, value: &Value) -> mlua::Result<Option<u32>> {
    if let Value::String(text) = value {
        let text = text.to_string_lossy();
        if let Some((_, tail)) = text.split_once("item:") {
            return Ok(tail
                .split(|c: char| !c.is_ascii_digit())
                .next()
                .and_then(|n| n.parse().ok())
                .filter(|n| *n != 0));
        }
    }
    Ok(lua
        .coerce_number(value.clone())?
        .filter(|n| n.fract() == 0.0 && *n >= 1.0 && *n <= f64::from(u32::MAX))
        .map(|n| n as u32))
}

const MAIN_HAND: usize = 16;
const OFF_HAND: usize = 17;
const INVTYPE_2HWEAPON: u32 = 17;

/// The worn slot a 0-based `offset` compares against (4.3.4's `SetCompareItem`): a type that fits
/// either hand, or a two-hander, compares against both hands when both are filled (offset 0 the
/// off hand, any other the main hand), else the filled one at offset 0; a one-hand-only type
/// compares against its hand, and an off-hand type falls back to a worn two-hander. Any other
/// type walks its slots counting filled ones only.
fn pick_equipped(lua: &Lua, inventory_type: u32, mut offset: i64) -> Option<usize> {
    let model = lua.app_data_ref::<crate::script::Model>().expect("model");
    let worn = |slot: usize| {
        crate::script::char_stats::own_inv_view(lua, &model, slot)
            .map(|s| s.item_id)
            .filter(|id| *id != 0)
    };
    let slots = equip_slots_for(inventory_type);
    let (main_bit, off_bit) = (
        slots.contains(&(MAIN_HAND as u32)),
        slots.contains(&(OFF_HAND as u32)),
    );
    if main_bit || off_bit {
        let (main, off) = (worn(MAIN_HAND), worn(OFF_HAND));
        if (main_bit && off_bit) || inventory_type == INVTYPE_2HWEAPON {
            if main.is_some() && off.is_some() {
                return Some(if offset != 0 { MAIN_HAND } else { OFF_HAND });
            }
            if offset != 0 {
                return None;
            }
            return main.map(|_| MAIN_HAND).or(off.map(|_| OFF_HAND));
        }
        if offset != 0 {
            return None;
        }
        if main_bit {
            return main.map(|_| MAIN_HAND);
        }
        if off.is_some() {
            return Some(OFF_HAND);
        }
        let two_hander = main.is_some_and(|id| {
            model
                .item_templates
                .get(&id)
                .is_some_and(|t| t.inventory_type == INVTYPE_2HWEAPON)
        });
        return two_hander.then_some(MAIN_HAND);
    }
    for &slot in slots {
        if worn(slot as usize).is_none() {
            continue;
        }
        if offset == 0 {
            return Some(slot as usize);
        }
        offset -= 1;
    }
    None
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    let methods: Table = lua.named_registry_value(crate::script::tooltip::REG_TOOLTIP_METHODS)?;
    // One value: 1 once the worn item is drawn under its header, nil when the offered item is
    // unknown, not equippable or has no worn counterpart at this offset. The stat-change section
    // a comparison tooltip asks for needs `C_Item.GetItemStats`'s accumulator and comes with it
    // (`FINAL.md` D3), so the fifth argument is not read yet; `shift` selects nothing in 1.12.
    methods.set(
        "SetHyperlinkCompareItem",
        lua.create_function(
            |lua, (this, link, offset): (Value, Value, Value)| {
                const USAGE: &str = "Usage: GameTooltip:SetHyperlinkCompareItem(\"itemLink\" [, offset, shiftButton, comparisonTooltip])";
                let Value::Table(this) = this else {
                    return Err(mlua::Error::runtime(USAGE));
                };
                if !matches!(link, Value::String(_) | Value::Integer(_) | Value::Number(_)) {
                    return Err(mlua::Error::runtime(USAGE));
                }
                let handle = frame_handle_of(lua, &this)?;
                let offered = entry(lua, &link)?;
                // 0-based, a number only; offset 3 is the merchant's scaling item, which 1.12
                // has none of.
                let offset = match offset {
                    Value::Integer(n) => n as f64,
                    Value::Number(n) => n,
                    _ => 1.0,
                };
                let offset = offset.trunc() as i64 - 1;
                if offset == 2 {
                    return Ok(Value::Nil);
                }
                let Some(view) = offered.and_then(|id| offered_view(lua, handle, id)) else {
                    return Ok(Value::Nil);
                };
                match pick_equipped(lua, view.inventory_type, offset) {
                    Some(slot) => show_worn(lua, &this, handle, slot),
                    None => Ok(Value::Nil),
                }
            },
        )?,
    )
}
