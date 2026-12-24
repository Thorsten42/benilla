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
                .and_then(crate::script::pfui_host::guid_events::parse_guid)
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

/// `Item::Use::UseAtCursor`: the item used and a ground-target use placed at `point`, the ground
/// under the cursor; whether it landed there.
pub(in crate::script::pfui_host) fn use_at_cursor(
    lua: &Lua,
    guid: u64,
    point: Option<[f32; 3]>,
) -> mlua::Result<bool> {
    let landed = super::super::placement::submit(
        lua,
        ScriptCall::PfuiClick(ClickAction::ItemAtPoint { guid, point }),
    )?;
    Ok(landed == Some(true))
}

/// `C_Item.UseItemByName` and a frame's `item` action (`UseItemString`): the item used; "cursor"
/// places a ground-target use at the cursor, a unit takes the use with a ground effect at its feet,
/// and a string naming no unit is no target.
pub(in crate::script::pfui_host) fn use_by_name(
    lua: &Lua,
    item: Value,
    unit: Option<String>,
) -> mlua::Result<()> {
    if super::super::placement::is_cursor(unit.as_deref()) {
        if let Some(guid) = instance(lua, item)? {
            use_at_cursor(lua, guid, super::super::macro_verbs::cursor_point(lua))?;
        }
        return Ok(());
    }
    // The target chain resolves as the call applies, after an earlier selection call.
    let chain = unit
        .as_deref()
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
            // No target: `0x5d8d00` with a zero GUID, as the DLL calls it. The host's use keeps the
            // selection as the arm's candidate, never passed as the guid (the stock bag click
            // passes it, `0x4fa163`), so the arm reads the selection where it reaches it
            // (`0x6e539f`), as it does for a zero guid.
            (None, None) => ClickAction::Item { guid, target: None },
        }),
    )
}

pub(super) fn install(lua: &Lua, api: &Table) -> mlua::Result<()> {
    // `C_Item.UseItemByName(item [, unit])`: returns nothing.
    api.set(
        "UseItemByName",
        lua.create_function(|lua, (item, unit): (Value, Value)| {
            use_by_name(
                lua,
                item,
                crate::script::binding_abi::optional_string(lua, &unit),
            )
        })?,
    )
}
