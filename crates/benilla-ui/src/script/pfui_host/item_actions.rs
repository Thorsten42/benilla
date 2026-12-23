//! Item references bind a carried instance at request time, then the engine re-resolves its slot.
//!
//! Follows ClassicAPI's `item/Use.cpp` and `item/Location.cpp`.

use super::{id, Extras, Model};
use crate::script::{pfui_host::attributes::ClickAction, ScriptCall};
use mlua::{Lua, Table, Value};

/// `ResolveItemArgOrLocation`: the item `input` names, as its guid. A table is only a location; a
/// strict GUID string names that item wherever a location reaches it; an item ID, an `item:`
/// string, a link or a name takes the first match in bag order, backpack through bag 4
/// (`FindByArgInBags`). `None` when nothing matches or the item is locked.
pub(in crate::script::pfui_host) fn instance(lua: &Lua, input: Value) -> mlua::Result<Option<u64>> {
    let text = match &input {
        Value::String(text) => Some(text.to_string_lossy().to_string()),
        _ => None,
    };
    let located = match &input {
        Value::Table(_) => Some(super::locations::slot_and_guid(lua, &input)),
        Value::String(_)
            if text
                .as_deref()
                .and_then(super::locations::parse_guid)
                .is_some() =>
        {
            Some(super::locations::slot_and_guid(lua, &input))
        }
        _ => None,
    };
    let found = match located {
        Some(found) => found,
        None => {
            let entry = id(lua, input)?;
            let extras = lua.app_data_ref::<Extras>().expect("items");
            let model = lua.app_data_ref::<Model>().expect("model");
            let matches = |item: &super::Instance| {
                if let Some(entry) = entry {
                    return item.item_id == entry;
                }
                let name = item.name.as_deref().or_else(|| {
                    model
                        .item_templates
                        .get(&item.item_id)
                        .map(|t| t.name.as_str())
                });
                text.as_deref()
                    .filter(|wanted| !wanted.is_empty())
                    .zip(name)
                    .is_some_and(|(wanted, name)| wanted.eq_ignore_ascii_case(name))
            };
            extras
                .instances
                .iter()
                .filter(|((bag, slot), item)| {
                    (0..=4).contains(bag) && *slot > 0 && item.guid != 0 && matches(item)
                })
                .min_by_key(|((bag, slot), _)| (*bag, *slot))
                .map(|(&(bag, slot), item)| (bag, slot, item.guid))
        }
    };
    let Some((bag, slot, guid)) = found else {
        return Ok(None);
    };
    let model = lua.app_data_ref::<Model>().expect("model");
    Ok((!super::equipment::locked(lua, &model, bag, slot)).then_some(guid))
}

/// A frame's `item` action: the item at `unit` (the selection when `None`); a unit naming nobody
/// drops the use.
pub(in crate::script::pfui_host) fn request_use(
    lua: &Lua,
    item: Value,
    unit: Option<String>,
) -> mlua::Result<()> {
    let Some(guid) = instance(lua, item)? else {
        return Ok(());
    };
    let target = if let Some(unit) = unit {
        let Some(guid) = super::super::units::guid(lua, &unit)? else {
            return Ok(());
        };
        Some(guid)
    } else {
        None
    };
    crate::script::calls::submit(
        lua,
        ScriptCall::PfuiClick(ClickAction::Item { guid, target }),
    )?;
    Ok(())
}

/// `Item::Use::UseAtCursor`: the item used and a ground-target use placed at `point`, the ground
/// under the cursor; whether there was ground to place it on.
pub(in crate::script::pfui_host) fn use_at_cursor(
    lua: &Lua,
    guid: u64,
    point: Option<[f32; 3]>,
) -> mlua::Result<bool> {
    crate::script::calls::submit(
        lua,
        ScriptCall::PfuiClick(match point {
            Some(point) => ClickAction::ItemAtPoint { guid, point },
            None => ClickAction::Item { guid, target: None },
        }),
    )?;
    Ok(point.is_some())
}

pub(super) fn install(lua: &Lua, api: &Table) -> mlua::Result<()> {
    // `C_Item.UseItemByName(item [, unit])`: the item used; "cursor" places a ground-target use at
    // the cursor, a unit token takes the use with a ground effect at its feet, and anything else
    // (a string naming no unit, a non-string) is no target. Returns nothing.
    api.set(
        "UseItemByName",
        lua.create_function(|lua, (item, unit): (Value, Value)| {
            // `IsString`: a number reads as its string too.
            let unit = match &unit {
                Value::String(_) | Value::Integer(_) | Value::Number(_) => lua
                    .coerce_string(unit)?
                    .map(|token| token.to_string_lossy().to_string()),
                _ => None,
            };
            if unit
                .as_deref()
                .is_some_and(|unit| unit.eq_ignore_ascii_case("cursor"))
            {
                if let Some(guid) = instance(lua, item)? {
                    use_at_cursor(lua, guid, super::super::macro_verbs::cursor_point(lua))?;
                }
                return Ok(());
            }
            // The target chain resolves as the call applies, after an earlier selection call.
            let chain =
                unit.as_deref()
                    .and_then(|unit| match crate::script::parse_unit_token(unit) {
                        crate::script::UnitTokenParse::Unit {
                            base: crate::script::UnitBase::Target,
                            hops,
                        } => Some(hops),
                        _ => None,
                    });
            // A token naming nobody is no target (`GuidForToken` answers 0; it never raises).
            let target = match (&unit, chain) {
                (Some(unit), None) => super::super::units::guid(lua, unit).ok().flatten(),
                _ => None,
            };
            let Some(guid) = instance(lua, item)? else {
                return Ok(());
            };
            crate::script::calls::submit(
                lua,
                ScriptCall::PfuiClick(match (chain, target) {
                    (Some(hops), _) => ClickAction::TargetItem { guid, hops },
                    (None, Some(unit)) => ClickAction::ItemAtUnit {
                        guid,
                        unit,
                        place_ground: true,
                    },
                    // No target: `0x5d8d00` with a zero GUID, as the DLL calls it. The host's use
                    // keeps the selection as the arm's candidate, never passed as the guid (the
                    // stock bag click passes it, `0x4fa163`), so the arm reads the selection where
                    // it reaches it (`0x6e539f`), as it does for a zero guid.
                    (None, None) => ClickAction::Item { guid, target: None },
                }),
            )?;
            Ok(())
        })?,
    )
}
